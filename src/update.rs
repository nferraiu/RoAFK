//! Update check + in-app update.
//!
//! `check()` asks GitHub whether a newer release exists. `apply()` then installs it: it downloads
//! RoAFK.exe from that release, verifies it against the SHA-256 in the release's SHA256.txt,
//! renames the running exe out of the way (Windows allows renaming a running program, just not
//! overwriting it), puts the new one in its place, and the UI restarts into it. If anything goes
//! wrong the old exe is put back and the error is shown, so a failed update never breaks RoAFK.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// "owner/repo" of the GitHub repository that publishes RoAFK releases.
pub const REPO: &str = "nferraiu/RoAFK";

/// Largest download we accept (the exe is only a few MB).
const MAX_EXE_BYTES: u64 = 150 * 1024 * 1024;

#[derive(Clone)]
pub struct Update {
    pub version: String,
    pub url: String,
    /// Direct download links, present once the release build has attached its files.
    pub exe_url: Option<String>,
    pub sha_url: Option<String>,
}

impl Update {
    /// True when the release has everything needed for a one-click update.
    pub fn can_install(&self) -> bool {
        self.exe_url.is_some() && self.sha_url.is_some()
    }
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// "v2.1.0", "2.1" or "2.1.0-beta" -> (2, 1, 0). Pre-release suffixes are ignored.
fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim().trim_start_matches(|c| c == 'v' || c == 'V');
    let core = v.split(|c| c == '-' || c == '+').next()?;
    let mut it = core.split('.');
    let major = it.next()?.trim().parse().ok()?;
    let minor = match it.next() {
        Some(x) => x.trim().parse().ok()?,
        None => 0,
    };
    let patch = match it.next() {
        Some(x) => x.trim().parse().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn agent(read_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_secs))
        .timeout_write(Duration::from_secs(30))
        .user_agent(&format!("RoAFK/{}", current()))
        .build()
}

/// Ok(Some(update)) if a newer release is published, Ok(None) if you are up to date.
pub fn check() -> Result<Option<Update>, String> {
    if REPO.starts_with("OWNER/") || !REPO.contains('/') {
        return Err("update repository is not configured".to_string());
    }
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = match agent(15).get(&url).set("Accept", "application/vnd.github+json").call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => return Ok(None), // no release published yet
        Err(ureq::Error::Status(c, _)) => return Err(format!("GitHub answered {c}")),
        Err(_) => return Err("no connection".to_string()),
    };
    let v: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or("");
    if !is_newer(tag, current()) {
        return Ok(None);
    }
    let page = v["html_url"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));

    // Only trust download links that point at this repository's release files.
    let prefix = format!("https://github.com/{REPO}/releases/download/");
    let mut exe_url = None;
    let mut sha_url = None;
    if let Some(assets) = v["assets"].as_array() {
        for a in assets {
            let name = a["name"].as_str().unwrap_or("");
            let link = a["browser_download_url"].as_str().unwrap_or("");
            if !link.starts_with(&prefix) {
                continue;
            }
            if name == "RoAFK.exe" {
                exe_url = Some(link.to_string());
            } else if name == "SHA256.txt" {
                sha_url = Some(link.to_string());
            }
        }
    }
    Ok(Some(Update {
        version: tag.trim_start_matches(|c| c == 'v' || c == 'V').to_string(),
        url: page,
        exe_url,
        sha_url,
    }))
}

// ---------------------------------------------------------------------------
// Installing
// ---------------------------------------------------------------------------
fn download(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let resp = agent.get(url).call().map_err(|e| format!("download failed ({e})"))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("download failed ({e})"))?;
    if buf.len() as u64 > limit {
        return Err("download is unexpectedly large".to_string());
    }
    Ok(buf)
}

/// First 64-character hex token in the file (it may be UTF-8 or UTF-16 depending on how the
/// release script wrote it), lower-cased.
fn parse_sha(bytes: &[u8]) -> Option<String> {
    let text: String = if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_ascii_hexdigit()))
        .find(|t| t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|t| t.to_ascii_lowercase())
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// Download, verify and swap in the new exe. `progress` is told what is happening.
/// On success returns the path to start again (the exe's own path, which now holds the new
/// version). The caller restarts into it.
pub fn apply(up: &Update, progress: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let (Some(exe_url), Some(sha_url)) = (&up.exe_url, &up.sha_url) else {
        return Err("this release has no downloadable files yet".to_string());
    };
    // Remember our own path before touching anything (it can change once we rename ourselves).
    let exe = std::env::current_exe().map_err(|e| format!("can't find RoAFK's own file ({e})"))?;

    let ag = agent(60);
    progress("Downloading...");
    let data = download(&ag, exe_url, MAX_EXE_BYTES)?;
    if data.len() < 500_000 || !data.starts_with(b"MZ") {
        return Err("the downloaded file doesn't look like a program".to_string());
    }

    progress("Verifying...");
    let sha_file = download(&ag, sha_url, 64 * 1024)?;
    let expected = parse_sha(&sha_file).ok_or_else(|| "SHA256.txt has no checksum".to_string())?;
    let actual = to_hex(&sha256(&data));
    if actual != expected {
        return Err("the download failed its checksum, so it was discarded".to_string());
    }

    progress("Installing...");
    let new_path = sibling(&exe, ".new");
    std::fs::write(&new_path, &data).map_err(|e| format!("can't write next to RoAFK ({e}). Use the release page instead"))?;

    // Pick a free backup name (an older backup can still be locked by a running helper).
    let mut backup = None;
    for n in 0..6 {
        let cand = if n == 0 { sibling(&exe, ".old") } else { sibling(&exe, &format!(".old{n}")) };
        if !cand.exists() || std::fs::remove_file(&cand).is_ok() {
            backup = Some(cand);
            break;
        }
    }
    let Some(backup) = backup else {
        let _ = std::fs::remove_file(&new_path);
        return Err("can't free up a backup file name".to_string());
    };

    if let Err(e) = std::fs::rename(&exe, &backup) {
        let _ = std::fs::remove_file(&new_path);
        return Err(format!("can't replace the running file ({e})"));
    }
    if let Err(e) = std::fs::rename(&new_path, &exe) {
        // put the original back so RoAFK is never left without an exe
        let _ = std::fs::rename(&backup, &exe);
        let _ = std::fs::remove_file(&new_path);
        return Err(format!("can't put the new version in place ({e})"));
    }
    Ok(exe)
}

/// Called at startup of the freshly installed copy (`--updated`): wait for the previous
/// RoAFK to finish exiting, otherwise the single-instance check would shut this one down.
pub fn wait_for_previous() {
    use crate::win;
    unsafe {
        let name = win::wide("Local\\RoAFK_single_instance");
        for _ in 0..150 {
            let h = win::OpenMutexW(0x0010_0000, 0, name.as_ptr()); // SYNCHRONIZE
            if h == 0 {
                return;
            }
            win::CloseHandle(h);
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Remove backups left by earlier updates. Done a minute after start, so a broken new version
/// that crashes right away can still be rolled back by hand.
pub fn cleanup_later() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        // The helper copy that older versions left in the data folder (fails harmlessly while an
        // old helper is still running from it).
        let _ = std::fs::remove_file(crate::store::data_dir().join("RoAFK-keeper.exe"));
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::fs::remove_file(sibling(&exe, ".new"));
            for n in 0..6 {
                let cand = if n == 0 { sibling(&exe, ".old") } else { sibling(&exe, &format!(".old{n}")) };
                let _ = std::fs::remove_file(cand); // fails harmlessly while a helper still runs from it
            }
        }
    });
}

// ---------------------------------------------------------------------------
// SHA-256 (so no extra dependency is needed; covered by a unit test below)
// ---------------------------------------------------------------------------
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("v2.1.0", "2.0.0"));
        assert!(is_newer("v2.0.1", "2.0.0"));
        assert!(is_newer("3.0", "2.9.9"));
        assert!(!is_newer("v2.0.0", "2.0.0"));
        assert!(!is_newer("v1.9.0", "2.0.0"));
        assert!(!is_newer("garbage", "2.0.0"));
    }

    #[test]
    fn sha256_known_values() {
        assert_eq!(to_hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(to_hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // 56 bytes: the padding spills into a second block
        assert_eq!(
            to_hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn reads_checksum_files() {
        let h = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert_eq!(parse_sha(format!("{h}\r\n").as_bytes()).as_deref(), Some(&h.to_lowercase()[..]));
        assert_eq!(parse_sha(format!("{h}  RoAFK.exe\n").as_bytes()).as_deref(), Some(&h.to_lowercase()[..]));
        let mut utf16 = vec![0xFF, 0xFE];
        for u in h.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(parse_sha(&utf16).as_deref(), Some(&h.to_lowercase()[..]));
        assert_eq!(parse_sha(b"not a hash"), None);
    }
}
