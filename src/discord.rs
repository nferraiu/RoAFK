//! Discord Rich Presence. Talks to the Discord desktop app over its local named pipe,
//! so there is no extra library and nothing is sent anywhere except to your own Discord client.
use crate::engine::{self, Shared};
use serde_json::json;
use std::io::{Read, Write};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Application ID from the Discord developer portal (public; safe to ship).
const CLIENT_ID: &str = "1574185901733584988";

struct Ipc {
    pipe: std::fs::File,
    nonce: u64,
}

impl Ipc {
    fn connect() -> Option<Ipc> {
        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&path) {
                let mut ipc = Ipc { pipe: f, nonce: 0 };
                let hello = json!({ "v": 1, "client_id": CLIENT_ID });
                if ipc.send(0, &hello).is_ok() && matches!(ipc.recv(), Ok((1, _))) {
                    return Some(ipc);
                }
            }
        }
        None
    }

    fn send(&mut self, op: u32, v: &serde_json::Value) -> std::io::Result<()> {
        let body = v.to_string();
        let mut buf = Vec::with_capacity(8 + body.len());
        buf.extend_from_slice(&op.to_le_bytes());
        buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        buf.extend_from_slice(body.as_bytes());
        self.pipe.write_all(&buf)
    }

    fn recv(&mut self) -> std::io::Result<(u32, String)> {
        let mut head = [0u8; 8];
        self.pipe.read_exact(&mut head)?;
        let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if len > 1 << 20 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
        }
        let mut body = vec![0u8; len];
        self.pipe.read_exact(&mut body)?;
        Ok((op, String::from_utf8_lossy(&body).into_owned()))
    }

    /// Set (Some) or clear (None) the activity.
    fn set_activity(&mut self, activity: Option<serde_json::Value>) -> std::io::Result<()> {
        self.nonce += 1;
        let mut args = json!({ "pid": std::process::id() });
        if let Some(a) = activity {
            args["activity"] = a;
        }
        let msg = json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": self.nonce.to_string() });
        self.send(1, &msg)?;
        self.recv()?;
        Ok(())
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What shows on your profile. Only counts and the anti-AFK state: no account names, no games.
fn activity(clients: usize, afk_on: bool, since: Option<u64>) -> serde_json::Value {
    let (details, state) = if clients > 0 {
        let plural = if clients == 1 { "" } else { "s" };
        let details = if afk_on { "Keeping Roblox alive" } else { "Running Roblox accounts" };
        let extra = if afk_on { "  ·  Anti-AFK on" } else { "" };
        (details.to_string(), format!("{clients} client{plural}{extra}"))
    } else {
        ("Idle".to_string(), "No clients running".to_string())
    };
    let mut a = json!({
        "details": details,
        "state": state,
        "assets": { "large_image": "roafk", "large_text": "RoAFK" }
    });
    if let Some(t) = since {
        a["timestamps"] = json!({ "start": t });
    }
    a
}

pub fn spawn(sh: Shared) {
    std::thread::spawn(move || {
        let mut ipc: Option<Ipc> = None;
        let mut last_sent: Option<(bool, usize, bool, Option<u64>)> = None;
        let mut last_send_time: Option<Instant> = None;
        let mut last_connect_try: Option<Instant> = None;
        let mut active_since: Option<u64> = None;

        loop {
            sleep(Duration::from_secs(2));

            let (enabled, clients, afk_on) = {
                let g = engine::lock(&sh);
                (g.data.settings.discord_presence, g.clients.len(), g.data.settings.anti_afk)
            };

            // The elapsed timer starts when the first client appears and resets when none are left.
            if clients > 0 {
                if active_since.is_none() {
                    active_since = Some(unix_now());
                }
            } else {
                active_since = None;
            }
            let key = (enabled, clients, afk_on, active_since);

            if ipc.is_none() {
                if !enabled {
                    continue;
                }
                if last_connect_try.map_or(false, |t| t.elapsed() < Duration::from_secs(10)) {
                    continue;
                }
                last_connect_try = Some(Instant::now());
                ipc = Ipc::connect();
                last_sent = None;
                if ipc.is_none() {
                    continue;
                }
            }

            if last_sent == Some(key) {
                continue;
            }
            // Discord rate-limits presence updates; stay well under it.
            if last_send_time.map_or(false, |t| t.elapsed() < Duration::from_secs(15)) {
                continue;
            }

            let payload = if enabled { Some(activity(clients, afk_on, active_since)) } else { None };
            match ipc.as_mut().map(|i| i.set_activity(payload)) {
                Some(Ok(())) => {
                    last_sent = Some(key);
                    last_send_time = Some(Instant::now());
                }
                _ => {
                    ipc = None; // Discord closed or restarted: reconnect later
                    last_sent = None;
                }
            }
        }
    });
}
