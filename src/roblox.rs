//! Roblox web API + launch-link helpers. Only talks to *.roblox.com.
use crate::store::rand_u64;
use std::io::Read;
use std::time::Duration;
use serde_json::json;

pub struct Profile {
    pub id: u64,
    pub name: String,
    pub display: String,
}

#[derive(Clone)]
pub struct Server {
    pub id: String,
    pub playing: u64,
    pub max_players: u64,
    pub ping: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Target {
    Place(u64),
    Job(u64, String),
    Private(u64, String),
}

impl Target {
    pub fn place(&self) -> u64 {
        match self {
            Target::Place(p) | Target::Job(p, _) | Target::Private(p, _) => *p,
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Target::Place(p) => format!("Place {p} (any public server)"),
            Target::Job(p, j) => format!("Place {p}, server {}", short(j)),
            Target::Private(p, _) => format!("Place {p} (private server)"),
        }
    }
}

fn short(s: &str) -> String {
    s.chars().take(8).collect()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .user_agent("RoAFK/2.0")
        .build()
}

/// Accepts the raw cookie, `.ROBLOSECURITY=...`, or a copied `name=value;` string.
pub fn clean_cookie(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').trim().to_string();
    if let Some(i) = s.find(".ROBLOSECURITY=") {
        s = s[i + ".ROBLOSECURITY=".len()..].to_string();
    }
    s.trim_end_matches(';').trim().trim_matches('"').to_string()
}

fn cookie_header(cookie: &str) -> String {
    format!(".ROBLOSECURITY={cookie}")
}

pub fn validate(cookie: &str) -> Result<(Profile, Option<u64>), String> {
    let a = agent();
    let resp = a
        .get("https://users.roblox.com/v1/users/authenticated")
        .set("Cookie", &cookie_header(cookie))
        .call();
    let v: serde_json::Value = match resp {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => {
            return Err("cookie is invalid or expired".to_string())
        }
        Err(e) => return Err(format!("network error: {e}")),
    };
    let id = v["id"].as_u64().ok_or("unexpected response from Roblox")?;
    let profile = Profile {
        id,
        name: v["name"].as_str().unwrap_or("").to_string(),
        display: v["displayName"].as_str().unwrap_or("").to_string(),
    };

    // Best effort: Robux balance
    let robux = a
        .get("https://economy.roblox.com/v1/user/currency")
        .set("Cookie", &cookie_header(cookie))
        .call()
        .ok()
        .and_then(|r| r.into_json::<serde_json::Value>().ok())
        .and_then(|j| j["robux"].as_u64());

    Ok((profile, robux))
}

/// One-time authentication ticket used to start a client for this account.
pub fn auth_ticket(cookie: &str) -> Result<String, String> {
    fn post(a: &ureq::Agent, cookie: &str, csrf: Option<&str>) -> Result<ureq::Response, ureq::Error> {
        let mut req = a
            .post("https://auth.roblox.com/v1/authentication-ticket")
            .set("Cookie", &cookie_header(cookie))
            .set("Referer", "https://www.roblox.com/")
            .set("Content-Type", "application/json");
        if let Some(t) = csrf {
            req = req.set("x-csrf-token", t);
        }
        req.send_string("{}")
    }

    let a = agent();
    let resp = match post(&a, cookie, None) {
        Ok(r) => r,
        Err(ureq::Error::Status(403, r)) => {
            let token = r.header("x-csrf-token").ok_or("Roblox didn't return a CSRF token")?.to_string();
            match post(&a, cookie, Some(&token)) {
                Ok(r) => r,
                Err(ureq::Error::Status(401, _)) => return Err("cookie expired, re-add the account".to_string()),
                Err(ureq::Error::Status(c, _)) => return Err(format!("Roblox refused the ticket request ({c})")),
                Err(e) => return Err(format!("network error: {e}")),
            }
        }
        Err(ureq::Error::Status(401, _)) => return Err("cookie expired, re-add the account".to_string()),
        Err(ureq::Error::Status(c, _)) => return Err(format!("Roblox refused the ticket request ({c})")),
        Err(e) => return Err(format!("network error: {e}")),
    };
    resp.header("rbx-authentication-ticket")
        .map(|s| s.to_string())
        .ok_or_else(|| "Roblox didn't return a ticket".to_string())
}

fn urlencode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn launch_uri(ticket: &str, t: &Target) -> String {
    let tracker = 10_000_000_000u64 + rand_u64() % 90_000_000_000u64;
    let place = t.place();
    let base = "https://assetgame.roblox.com/game/PlaceLauncher.ashx";
    let url = match t {
        Target::Place(_) => format!(
            "{base}?request=RequestGame&browserTrackerId={tracker}&placeId={place}&isPlayTogetherGame=false"
        ),
        Target::Job(_, job) => format!(
            "{base}?request=RequestGameJob&browserTrackerId={tracker}&placeId={place}&gameId={job}&isPlayTogetherGame=false"
        ),
        Target::Private(_, code) => format!(
            "{base}?request=RequestPrivateGame&browserTrackerId={tracker}&placeId={place}&linkCode={code}&isPlayTogetherGame=false"
        ),
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!(
        "roblox-player:1+launchmode:play+gameinfo:{ticket}+launchtime:{now_ms}+placelauncherurl:{}+browsertrackerid:{tracker}+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp",
        urlencode(&url)
    )
}

fn number_after(s: &str, marker: &str) -> Option<u64> {
    let i = s.find(marker)?;
    let digits: String = s[i + marker.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn param(s: &str, key: &str) -> Option<String> {
    let q = s.split_once('?')?.1;
    for part in q.split('&') {
        if let Some((k, v)) = part.split_once('=') {
            if k.eq_ignore_ascii_case(key) {
                let v = v.split('#').next().unwrap_or("");
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Works out what the user pasted: place ID, game link, private-server link, or a job ID.
pub fn parse_target(input: &str, job: &str) -> Result<Target, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Enter a game link or place ID".to_string());
    }
    if s.contains("roblox.com/share") {
        return Err("Share links aren't supported yet. Open it in a browser and paste the game link.".to_string());
    }
    let place = if s.chars().all(|c| c.is_ascii_digit()) {
        s.parse::<u64>().ok()
    } else {
        number_after(s, "/games/").or_else(|| param(s, "placeId").and_then(|v| v.parse().ok()))
    };
    let place = place.ok_or_else(|| "Couldn't find a place ID in that".to_string())?;

    if let Some(code) = param(s, "privateServerLinkCode") {
        return Ok(Target::Private(place, code));
    }
    if let Some(j) = param(s, "gameInstanceId") {
        return Ok(Target::Job(place, j));
    }
    let job = job.trim();
    if !job.is_empty() {
        return Ok(Target::Job(place, job.to_string()));
    }
    Ok(Target::Place(place))
}

pub fn servers(place: u64, most_players_first: bool) -> Result<Vec<Server>, String> {
    let order = if most_players_first { "Desc" } else { "Asc" };
    let url = format!("https://games.roblox.com/v1/games/{place}/servers/Public?sortOrder={order}&limit=25");
    let v: serde_json::Value = match agent().get(&url).call() {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(429, _)) => return Err("rate limited by Roblox, wait a moment".to_string()),
        Err(ureq::Error::Status(c, _)) => return Err(format!("Roblox returned {c}")),
        Err(e) => return Err(format!("network error: {e}")),
    };
    let list = v["data"].as_array().ok_or_else(|| "unexpected response".to_string())?;
    Ok(list
        .iter()
        .map(|s| Server {
            id: s["id"].as_str().unwrap_or("").to_string(),
            playing: s["playing"].as_u64().unwrap_or(0),
            max_players: s["maxPlayers"].as_u64().unwrap_or(0),
            ping: s["ping"].as_u64(),
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Quick Login: sign in without typing a password into RoAFK.
// RoAFK shows a short code; you enter it on roblox.com while signed in and approve.
// ---------------------------------------------------------------------------
pub struct QuickLogin {
    pub code: String,
    pub private_key: String,
}

fn err_text(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(c, r) => {
            let body: String = r.into_string().unwrap_or_default().chars().take(120).collect();
            format!("HTTP {c} {body}")
        }
        other => format!("network error: {other}"),
    }
}

/// POST JSON, retrying once with the CSRF token Roblox hands back on the first 403.
fn post_json(url: &str, body: &str) -> Result<ureq::Response, String> {
    fn send(a: &ureq::Agent, url: &str, body: &str, csrf: Option<&str>) -> Result<ureq::Response, ureq::Error> {
        let mut req = a
            .post(url)
            .set("Content-Type", "application/json")
            .set("Referer", "https://www.roblox.com/");
        if let Some(t) = csrf {
            req = req.set("x-csrf-token", t);
        }
        req.send_string(body)
    }
    let a = agent();
    match send(&a, url, body, None) {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(403, r)) if r.header("x-csrf-token").is_some() => {
            let token = r.header("x-csrf-token").unwrap_or("").to_string();
            send(&a, url, body, Some(&token)).map_err(err_text)
        }
        Err(e) => Err(err_text(e)),
    }
}

pub fn qlogin_create() -> Result<QuickLogin, String> {
    let r = post_json("https://apis.roblox.com/auth-token-service/v1/login/create", "{}")?;
    let v: serde_json::Value = r.into_json().map_err(|e| e.to_string())?;
    Ok(QuickLogin {
        code: v["code"].as_str().ok_or_else(|| "no code in response".to_string())?.to_string(),
        private_key: v["privateKey"].as_str().ok_or_else(|| "no key in response".to_string())?.to_string(),
    })
}

pub fn qlogin_status(q: &QuickLogin) -> Result<String, String> {
    let body = json!({ "code": q.code, "privateKey": q.private_key }).to_string();
    let r = post_json("https://apis.roblox.com/auth-token-service/v1/login/status", &body)?;
    let v: serde_json::Value = r.into_json().map_err(|e| e.to_string())?;
    Ok(v["status"].as_str().unwrap_or("").to_string())
}

/// Exchange an approved code for the session cookie.
pub fn qlogin_cookie(q: &QuickLogin) -> Result<String, String> {
    let body = json!({ "ctype": "AuthToken", "cvalue": q.code, "password": q.private_key }).to_string();
    let r = post_json("https://auth.roblox.com/v2/login", &body)?;
    for c in r.all("set-cookie") {
        if let Some(rest) = c.strip_prefix(".ROBLOSECURITY=") {
            let v = rest.split(';').next().unwrap_or("").to_string();
            if !v.is_empty() {
                return Ok(v);
            }
        }
    }
    Err("Roblox didn't return a session cookie".to_string())
}

// ---------------------------------------------------------------------------
// Avatars and place names
// ---------------------------------------------------------------------------
pub fn avatar_png(user_id: u64) -> Result<Vec<u8>, String> {
    let url = format!(
        "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={user_id}&size=150x150&format=Png&isCircular=true"
    );
    let v: serde_json::Value = agent().get(&url).call().map_err(err_text)?.into_json().map_err(|e| e.to_string())?;
    let img = v["data"][0]["imageUrl"].as_str().ok_or_else(|| "avatar not ready".to_string())?.to_string();
    let mut buf = Vec::new();
    agent()
        .get(&img)
        .call()
        .map_err(err_text)?
        .into_reader()
        .take(4_000_000)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

pub fn place_name(place: u64, cookie: &str) -> Option<String> {
    let url = format!("https://games.roblox.com/v1/games/multiget-place-details?placeIds={place}");
    let v: serde_json::Value = agent()
        .get(&url)
        .set("Cookie", &cookie_header(cookie))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    v[0]["name"].as_str().map(|s| s.to_string())
}
