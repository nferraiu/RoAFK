//! Accounts + settings, saved to %LOCALAPPDATA%\RoAFK\data.json.
//! Cookies are only ever stored DPAPI-encrypted (see vault.rs).
use serde::{Deserialize, Serialize};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use crate::roblox::Target;
use std::path::PathBuf;

pub fn rand_u64() -> u64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    RandomState::new().build_hasher().finish() ^ t.rotate_left(17)
}

#[derive(Clone, Default, PartialEq, Debug)]
pub enum AccStatus {
    #[default]
    Unchecked,
    Checking,
    Valid,
    Invalid(String),
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
    pub alias: String,
    pub note: String,
    pub favourite: bool,
    pub robux: Option<u64>,
    /// DPAPI-encrypted .ROBLOSECURITY cookie, hex encoded.
    pub cookie: String,
    #[serde(skip)]
    pub status: AccStatus,
}

impl Account {
    pub fn title(&self) -> String {
        if !self.alias.is_empty() {
            self.alias.clone()
        } else if !self.display_name.is_empty() {
            self.display_name.clone()
        } else {
            self.username.clone()
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub multi_instance: bool,
    pub cooldown_secs: u64,
    pub auto_rejoin: bool,
    pub anti_afk: bool,
    pub afk_interval_min: u64,
    pub afk_only_idle: bool,
    pub hide_to_tray: bool,
    pub last_target: String,
    pub last_job: String,
    pub same_server: bool,
    pub light_mode: bool,
    /// Accent colour index: 0 Violet, 1 Cyan, 2 Emerald, 3 Amber, 4 Rose. Works with light mode.
    pub theme: u8,
    /// Glow around primary buttons, 0..=100 percent.
    pub glow: u8,
    pub compact_sidebar: bool,
    pub compact_instances: bool,
    /// Live window previews on the Instances page (drawn by Windows, no flashing).
    pub live_previews: bool,
    pub fps_cap_enabled: bool,
    pub fps_cap: u32,
    pub auto_tile: bool,
    pub overlay: bool,
    /// Show RoAFK as your Discord activity (needs the Discord desktop app).
    pub discord_presence: bool,
    /// Ask GitHub every few hours whether a newer RoAFK release exists (it only shows a banner).
    pub check_updates: bool,
    /// Accounts ticked on the Accounts page (kept between sessions).
    pub selected: Vec<String>,
    pub last_page: u8,
    // ---- fine-tune (Roblox FastFlags) ----
    pub lowest_graphics: bool,
    /// 0 = Roblox default, otherwise the MSAA sample count (1 = off, 2, 4, 8).
    pub msaa: u8,
    /// 0 = default, 1 = lowest .. 4 = high.
    pub texture_quality: u8,
    /// 0 = automatic, 1 = Direct3D 11, 2 = Direct3D 10, 3 = Vulkan, 4 = OpenGL.
    pub render_api: u8,
    pub grey_sky: bool,
    pub no_grass: bool,
    pub pause_lighting: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            multi_instance: true,
            cooldown_secs: 8,
            auto_rejoin: false,
            anti_afk: false,
            afk_interval_min: 10,
            afk_only_idle: true,
            hide_to_tray: true,
            last_target: String::new(),
            last_job: String::new(),
            same_server: true,
            light_mode: false,
            theme: 0,
            glow: 60,
            compact_sidebar: false,
            compact_instances: false,
            live_previews: true,
            fps_cap_enabled: false,
            fps_cap: 30,
            auto_tile: false,
            overlay: false,
            discord_presence: true,
            check_updates: true,
            selected: Vec::new(),
            last_page: 0,
            lowest_graphics: false,
            msaa: 0,
            texture_quality: 0,
            render_api: 0,
            grey_sky: false,
            no_grass: false,
            pause_lighting: false,
        }
    }
}

/// A running client we launched, remembered so it can be re-linked after RoAFK restarts.
#[derive(Serialize, Deserialize, Clone)]
pub struct Link {
    pub pid: u32,
    /// Process creation time, so a recycled pid is never mistaken for the old client.
    pub start: u64,
    pub account_id: String,
    pub target: Target,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Data {
    pub accounts: Vec<Account>,
    pub settings: Settings,
    pub links: Vec<Link>,
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("RoAFK")
}

fn data_file() -> PathBuf {
    data_dir().join("data.json")
}

pub fn load() -> Data {
    std::fs::read(data_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<Data>(&b).ok())
        .unwrap_or_default()
}

pub fn save(d: &Data) {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_vec_pretty(d) {
        let tmp = dir.join("data.json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, data_file());
        }
    }
}
