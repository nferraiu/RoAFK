//! Update check: asks GitHub whether a newer release exists. It only *tells* you (the UI shows a
//! banner with a Download button that opens the release page); it never downloads or replaces
//! anything by itself.
use std::time::Duration;

/// "owner/repo" of the GitHub repository that publishes RoAFK releases.
pub const REPO: &str = "nferraiu/RoAFK";

pub struct Update {
    pub version: String,
    pub url: String,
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

/// Ok(Some(update)) if a newer release is published, Ok(None) if you are up to date.
pub fn check() -> Result<Option<Update>, String> {
    if REPO.starts_with("OWNER/") || !REPO.contains('/') {
        return Err("update repository is not configured".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent(&format!("RoAFK/{}", current()))
        .build();
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = match agent.get(&url).set("Accept", "application/vnd.github+json").call() {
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
    Ok(Some(Update { version: tag.trim_start_matches(|c| c == 'v' || c == 'V').to_string(), url: page }))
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
}
