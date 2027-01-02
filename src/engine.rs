//! Background logic: shared state, account actions, launching, monitoring,
//! auto-rejoin, anti-AFK and global hotkeys.
use crate::roblox::{self, Target};
use crate::overlay;
use crate::store::{self, AccStatus, Account, Data, Link, Settings};
use crate::{vault, win};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct Client {
    pub pid: u32,
    pub hwnd: isize,
    pub place: Option<u64>,
    pub account_id: Option<String>,
    pub mem_mb: f64,
    pub cpu: f64,
    pub uptime_s: u64,
}

pub struct Assignment {
    pub account_id: String,
    pub target: Target,
}

/// A launch we triggered whose client window hasn't been matched to it yet.
pub struct Pending {
    pub id: u64,
    pub account_id: String,
    pub target: Target,
    pub since: Instant,
    pub before: HashSet<u32>,
}

pub struct State {
    pub data: Data,
    pub clients: Vec<Client>,
    pub assign: HashMap<u32, Assignment>,
    pub log: VecDeque<String>,
    pub launching: bool,
    pub batch: Vec<(String, String)>, // (account id, status text)
    pub afk_next: Option<Instant>,
    pub afk_run_now: bool,
    pub notice: String,
    pub servers: Vec<roblox::Server>,
    pub server_msg: String,
    pub avatars_new: HashMap<u64, (usize, usize, Vec<u8>)>,
    pub avatar_requested: HashSet<u64>,
    pub place_names: HashMap<u64, String>,
    pub login_active: bool,
    pub login_code: String,
    pub login_status: String,
    pub pending: Vec<Pending>,
}

pub type Shared = Arc<Mutex<State>>;

pub fn new_state(data: Data) -> Shared {
    Arc::new(Mutex::new(State {
        data,
        clients: Vec::new(),
        assign: HashMap::new(),
        log: VecDeque::new(),
        launching: false,
        batch: Vec::new(),
        afk_next: None,
        afk_run_now: false,
        notice: String::new(),
        servers: Vec::new(),
        server_msg: String::new(),
        avatars_new: HashMap::new(),
        avatar_requested: HashSet::new(),
        place_names: HashMap::new(),
        login_active: false,
        login_code: String::new(),
        login_status: String::new(),
        pending: Vec::new(),
    }))
}

pub fn lock(sh: &Shared) -> MutexGuard<'_, State> {
    sh.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bumping this cancels any running launch batch / pending rejoin.
static LAUNCH_GEN: AtomicU64 = AtomicU64::new(0);
static MUTEX_HANDLE: AtomicIsize = AtomicIsize::new(0);
/// True only if WE created Roblox's single-instance lock (nobody else held it first).
static MUTEX_OWNED: AtomicBool = AtomicBool::new(false);
/// Set when we already closed everything once and still couldn't take the lock, so we stop trying.
static LOCK_GAVE_UP: AtomicBool = AtomicBool::new(false);
/// True when the hidden lock keeper (not RoAFK itself) holds Roblox's single-instance lock.
static USING_KEEPER: AtomicBool = AtomicBool::new(false);
/// Set when the keeper couldn't be started, so we stop retrying and hold the lock in RoAFK instead.
static KEEPER_FAILED: AtomicBool = AtomicBool::new(false);
static LOGIN_GEN: AtomicU64 = AtomicU64::new(0);

pub fn log(sh: &Shared, msg: impl AsRef<str>) {
    let (h, m, s) = win::local_time();
    let mut g = lock(sh);
    g.log.push_front(format!("{h:02}:{m:02}:{s:02}   {}", msg.as_ref()));
    while g.log.len() > 60 {
        g.log.pop_back();
    }
}

pub fn set_notice(sh: &Shared, msg: impl Into<String>) {
    lock(sh).notice = msg.into();
}

pub fn save(sh: &Shared) {
    let data = lock(sh).data.clone();
    store::save(&data);
}

// ---------------------------------------------------------------------------
// Multi-instance: Roblox's single-instance lock
//
// The lock (a named mutex) must exist before any client starts. It is held by a small hidden
// helper process (see keeper.rs) so it outlives RoAFK: closing RoAFK then leaves your clients
// untouched. If the helper can't be started, RoAFK holds the lock itself (the older behaviour).
// ---------------------------------------------------------------------------
const SYNCHRONIZE: u32 = 0x0010_0000;
const EVENT_MODIFY_STATE: u32 = 0x0002;

fn keeper_present() -> bool {
    let name = win::wide("Local\\RoAFK_keeper");
    unsafe {
        let h = win::OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
        if h == 0 {
            return false;
        }
        win::CloseHandle(h);
        true
    }
}

/// The keeper sets this event while it holds Roblox's lock.
fn keeper_ready() -> bool {
    let name = win::wide("Local\\RoAFK_keeper_ready");
    unsafe {
        let h = win::OpenEventW(SYNCHRONIZE, 0, name.as_ptr());
        if h == 0 {
            return false;
        }
        let signaled = win::WaitForSingleObject(h, 0) == 0;
        win::CloseHandle(h);
        signaled
    }
}

fn signal_keeper_quit() {
    let name = win::wide("Local\\RoAFK_keeper_quit");
    unsafe {
        let h = win::OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if h != 0 {
            win::SetEvent(h);
            win::CloseHandle(h);
        }
    }
}

fn spawn_keeper() -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    // The helper is RoAFK's own exe started with --lock-keeper. (Older versions ran it from a copy
    // in the data folder; that copy is no longer made, and updates rename the exe out of the way
    // instead, so a running helper never blocks them.)
    let Ok(exe) = std::env::current_exe() else { return false };
    let launch = |flags: u32| {
        Command::new(&exe)
            .arg("--lock-keeper")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP. A child process outlives its parent on Windows
    // anyway, so no detach / job-breakaway flags are used: they are not needed and they look like
    // the process-hiding tricks antivirus behaviour detection watches for.
    launch(0x0800_0000 | 0x0000_0200).is_ok()
}

fn ensure_keeper() -> bool {
    if keeper_present() {
        return true;
    }
    if KEEPER_FAILED.load(Ordering::Relaxed) {
        return false;
    }
    if spawn_keeper() {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            if keeper_present() {
                return true;
            }
            sleep(Duration::from_millis(100));
        }
    }
    KEEPER_FAILED.store(true, Ordering::Relaxed);
    false
}

/// Fallback: hold the lock inside RoAFK itself.
fn hold_lock_in_process() {
    let old = MUTEX_HANDLE.swap(0, Ordering::Relaxed);
    if old != 0 {
        unsafe { win::CloseHandle(old) };
    }
    let name = win::wide("ROBLOX_singletonMutex");
    let h = unsafe { win::CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    let already_existed = unsafe { win::GetLastError() } == win::ERROR_ALREADY_EXISTS;
    MUTEX_HANDLE.store(h, Ordering::Relaxed);
    MUTEX_OWNED.store(h != 0 && !already_existed, Ordering::Relaxed);
}

/// True when Roblox's lock is held cleanly by us (or by our keeper), i.e. nothing else has it.
fn lock_ok() -> bool {
    if USING_KEEPER.load(Ordering::Relaxed) {
        keeper_present() && keeper_ready()
    } else {
        MUTEX_OWNED.load(Ordering::Relaxed)
    }
}

pub fn using_keeper() -> bool {
    USING_KEEPER.load(Ordering::Relaxed)
}

pub fn set_multi_instance(on: bool) {
    if !on {
        LOCK_GAVE_UP.store(false, Ordering::Relaxed);
        KEEPER_FAILED.store(false, Ordering::Relaxed);
        if USING_KEEPER.swap(false, Ordering::Relaxed) || keeper_present() {
            signal_keeper_quit();
        }
        let old = MUTEX_HANDLE.swap(0, Ordering::Relaxed);
        if old != 0 {
            unsafe { win::CloseHandle(old) };
        }
        MUTEX_OWNED.store(false, Ordering::Relaxed);
        return;
    }

    if USING_KEEPER.load(Ordering::Relaxed) && keeper_present() {
        return; // already set up
    }
    if ensure_keeper() {
        USING_KEEPER.store(true, Ordering::Relaxed);
        // Only one holder: drop any lock RoAFK was holding itself.
        let old = MUTEX_HANDLE.swap(0, Ordering::Relaxed);
        if old != 0 {
            unsafe { win::CloseHandle(old) };
        }
        MUTEX_OWNED.store(false, Ordering::Relaxed);
        return;
    }
    USING_KEEPER.store(false, Ordering::Relaxed);
    if MUTEX_HANDLE.load(Ordering::Relaxed) == 0 {
        hold_lock_in_process();
    }
}

/// Multi-instance only works if the lock exists BEFORE any client does.
/// Called only when the user launches accounts: if the lock isn't held cleanly (Roblox was already
/// open before RoAFK first started), close every running Roblox client once, then take the lock.
pub fn prepare_multi_instance(sh: &Shared) {
    if !lock(sh).data.settings.multi_instance || LOCK_GAVE_UP.load(Ordering::Relaxed) {
        return;
    }
    set_multi_instance(true); // makes sure the keeper (or the fallback) is in place
    if lock_ok() {
        return;
    }
    let pids = win::roblox_pids();
    if !pids.is_empty() {
        log(sh, format!("Closing {} Roblox client(s) so multi-instance can take over", pids.len()));
        for pid in &pids {
            win::kill_pid(*pid);
        }
        lock(sh).assign.clear();
        let start = Instant::now();
        while !win::roblox_pids().is_empty() && start.elapsed() < Duration::from_secs(8) {
            sleep(Duration::from_millis(200));
        }
        sync_links(sh);
    }
    if USING_KEEPER.load(Ordering::Relaxed) {
        // The keeper takes the lock itself within half a second once no client is left.
        let start = Instant::now();
        while !keeper_ready() && start.elapsed() < Duration::from_secs(8) {
            sleep(Duration::from_millis(200));
        }
    } else {
        hold_lock_in_process();
    }
    if lock_ok() {
        log(sh, "Multi-instance ready");
    } else {
        // Don't keep closing clients on every launch if something else is holding the lock.
        LOCK_GAVE_UP.store(true, Ordering::Relaxed);
        log(sh, "Couldn't take Roblox's single-instance lock (another program is holding it)");
    }
}

pub fn apply_settings(sh: &Shared, new: Settings) {
    let (tweaks_changed, overlay_changed) = {
        let mut g = lock(sh);
        let o = &g.data.settings;
        let t = tweak_flags(o) != tweak_flags(&new);
        let ov = o.overlay != new.overlay;
        g.data.settings = new.clone();
        (t, ov)
    };
    set_multi_instance(new.multi_instance);
    if tweaks_changed {
        sync_tweaks(sh);
    }
    if overlay_changed {
        overlay::set_visible(new.overlay);
    }
    save(sh);
}

pub fn set_overlay(sh: &Shared, on: bool) {
    lock(sh).data.settings.overlay = on;
    overlay::set_visible(on);
    save(sh);
}

pub fn toggle_overlay(sh: &Shared) {
    let on = !lock(sh).data.settings.overlay;
    set_overlay(sh, on);
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------
/// Validate a cookie, encrypt it into the vault and add (or refresh) the account.
fn finish_add(sh: &Shared, cookie: &str, alias: &str) {
    set_notice(sh, "Checking account...");
    match roblox::validate(cookie) {
        Err(e) => set_notice(sh, format!("Couldn't add account: {e}")),
        Ok((p, robux)) => {
            let Some(enc) = vault::encrypt_str(cookie) else {
                set_notice(sh, "Couldn't encrypt the cookie with Windows DPAPI");
                return;
            };
            {
                let mut g = lock(sh);
                if let Some(a) = g.data.accounts.iter_mut().find(|a| a.user_id == p.id) {
                    a.cookie = enc;
                    a.username = p.name.clone();
                    a.display_name = p.display.clone();
                    a.robux = robux;
                    a.status = AccStatus::Valid;
                    if !alias.is_empty() {
                        a.alias = alias.to_string();
                    }
                } else {
                    g.data.accounts.push(Account {
                        id: format!("{:016x}", store::rand_u64()),
                        user_id: p.id,
                        username: p.name.clone(),
                        display_name: p.display.clone(),
                        alias: alias.to_string(),
                        robux,
                        cookie: enc,
                        status: AccStatus::Valid,
                        ..Default::default()
                    });
                }
                g.notice = format!("Added {}", p.name);
            }
            save(sh);
            ensure_avatars(sh);
            log(sh, format!("Added account {}", p.name));
        }
    }
}

/// Advanced fallback: add an account from a pasted cookie.
pub fn add_account(sh: &Shared, raw: String, alias: String) {
    let sh = sh.clone();
    thread::spawn(move || {
        let cookie = roblox::clean_cookie(&raw);
        if cookie.is_empty() {
            set_notice(&sh, "Paste a cookie first");
            return;
        }
        finish_add(&sh, &cookie, &alias);
    });
}

// ---------------------------------------------------------------------------
// Sign in with Roblox (Quick Login)
// ---------------------------------------------------------------------------
fn login_fail(sh: &Shared, gen: u64, msg: String) {
    if LOGIN_GEN.load(Ordering::Relaxed) == gen {
        let mut g = lock(sh);
        g.login_active = false;
        g.login_code.clear();
        g.notice = msg;
    }
}

pub fn start_login(sh: &Shared) {
    let gen = LOGIN_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut g = lock(sh);
        g.login_active = true;
        g.login_code.clear();
        g.login_status = "Contacting Roblox...".to_string();
        g.notice.clear();
    }
    let sh = sh.clone();
    thread::spawn(move || {
        let q = match roblox::qlogin_create() {
            Ok(q) => q,
            Err(e) => {
                login_fail(&sh, gen, format!("Couldn't start sign-in: {e}"));
                return;
            }
        };
        {
            let mut g = lock(&sh);
            g.login_code = q.code.clone();
            g.login_status = "Waiting for you to enter the code...".to_string();
        }
        let start = Instant::now();
        loop {
            sleep(Duration::from_secs(2));
            if LOGIN_GEN.load(Ordering::Relaxed) != gen {
                return; // cancelled
            }
            if start.elapsed() > Duration::from_secs(300) {
                login_fail(&sh, gen, "The sign-in code expired. Try again.".to_string());
                return;
            }
            let Ok(status) = roblox::qlogin_status(&q) else { continue };
            match status.as_str() {
                "UserLinked" => lock(&sh).login_status = "Code entered. Approve it on roblox.com...".to_string(),
                "Cancelled" => {
                    login_fail(&sh, gen, "Sign-in was cancelled.".to_string());
                    return;
                }
                "Validated" => {
                    lock(&sh).login_status = "Signing in...".to_string();
                    match roblox::qlogin_cookie(&q) {
                        Ok(cookie) => {
                            finish_add(&sh, &cookie, "");
                            if LOGIN_GEN.load(Ordering::Relaxed) == gen {
                                let mut g = lock(&sh);
                                g.login_active = false;
                                g.login_code.clear();
                            }
                        }
                        Err(e) => login_fail(&sh, gen, format!("Sign-in failed: {e}")),
                    }
                    return;
                }
                _ => {}
            }
        }
    });
}

pub fn cancel_login(sh: &Shared) {
    LOGIN_GEN.fetch_add(1, Ordering::Relaxed);
    let mut g = lock(sh);
    g.login_active = false;
    g.login_code.clear();
}

// ---------------------------------------------------------------------------
// Avatars
// ---------------------------------------------------------------------------
pub fn ensure_avatars(sh: &Shared) {
    let ids: Vec<u64> = {
        let mut g = lock(sh);
        let want: Vec<u64> = g
            .data
            .accounts
            .iter()
            .map(|a| a.user_id)
            .filter(|u| *u != 0 && !g.avatar_requested.contains(u))
            .collect();
        for u in &want {
            g.avatar_requested.insert(*u);
        }
        want
    };
    if ids.is_empty() {
        return;
    }
    let sh = sh.clone();
    thread::spawn(move || {
        for uid in ids {
            match roblox::avatar_png(uid) {
                Ok(bytes) => {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.into_rgba8();
                        let (w, h) = rgba.dimensions();
                        lock(&sh).avatars_new.insert(uid, (w as usize, h as usize, rgba.into_raw()));
                    }
                }
                Err(_) => {
                    lock(&sh).avatar_requested.remove(&uid); // retry on a later call
                }
            }
            sleep(Duration::from_millis(300));
        }
    });
}

fn ensure_place_name(sh: &Shared, place: u64, cookie: &str) {
    if lock(sh).place_names.contains_key(&place) {
        return;
    }
    let (sh, cookie) = (sh.clone(), cookie.to_string());
    thread::spawn(move || {
        if let Some(n) = roblox::place_name(place, &cookie) {
            lock(&sh).place_names.insert(place, n);
        }
    });
}

pub fn validate_many(sh: &Shared, ids: Vec<String>) {
    {
        let mut g = lock(sh);
        for a in g.data.accounts.iter_mut().filter(|a| ids.contains(&a.id)) {
            a.status = AccStatus::Checking;
        }
    }
    let sh = sh.clone();
    thread::spawn(move || {
        for id in ids {
            let hex = lock(&sh).data.accounts.iter().find(|a| a.id == id).map(|a| a.cookie.clone());
            let Some(hex) = hex else { continue };
            let result = match vault::decrypt_str(&hex) {
                Some(cookie) => roblox::validate(&cookie),
                None => Err("couldn't decrypt (saved by another Windows user?)".to_string()),
            };
            {
                let mut g = lock(&sh);
                if let Some(a) = g.data.accounts.iter_mut().find(|a| a.id == id) {
                    match result {
                        Ok((p, robux)) => {
                            a.username = p.name;
                            a.display_name = p.display;
                            a.robux = robux;
                            a.status = AccStatus::Valid;
                        }
                        Err(e) => a.status = AccStatus::Invalid(e),
                    }
                }
            }
            sleep(Duration::from_millis(400)); // be gentle with Roblox rate limits
        }
        save(&sh);
        ensure_avatars(&sh);
    });
}

pub fn remove_account(sh: &Shared, id: &str) {
    lock(sh).data.accounts.retain(|a| a.id != id);
    save(sh);
}

// ---------------------------------------------------------------------------
// Launching
// ---------------------------------------------------------------------------
fn launch_one(sh: &Shared, id: &str, target: &Target, gen: u64) -> Result<u32, String> {
    sync_tweaks(sh);
    let (hex, name) = {
        let g = lock(sh);
        let a = g.data.accounts.iter().find(|a| a.id == id).ok_or_else(|| "account not found".to_string())?;
        (a.cookie.clone(), a.username.clone())
    };
    let cookie = vault::decrypt_str(&hex)
        .ok_or_else(|| "couldn't decrypt the saved cookie (saved by another Windows user?)".to_string())?;

    let before: HashSet<u32> = win::roblox_windows().iter().map(|c| c.1).collect();
    let ticket = roblox::auth_ticket(&cookie)?;
    let key = store::rand_u64();
    lock(sh).pending.push(Pending {
        id: key,
        account_id: id.to_string(),
        target: target.clone(),
        since: Instant::now(),
        before: before.clone(),
    });
    win::shell_open(&roblox::launch_uri(&ticket, target))?;
    log(sh, format!("Launching {name} into {}", target.describe()));

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60) {
        sleep(Duration::from_millis(500));
        if LAUNCH_GEN.load(Ordering::Relaxed) != gen {
            lock(sh).pending.retain(|p| p.id != key);
            return Err("cancelled".to_string());
        }
        let assigned: HashSet<u32> = lock(sh).assign.keys().copied().collect();
        let fresh = win::roblox_windows().into_iter().find(|(_, p)| !before.contains(p) && !assigned.contains(p));
        if let Some((_, pid)) = fresh {
            {
                let mut g = lock(sh);
                g.pending.retain(|p| p.id != key);
                g.assign.insert(pid, Assignment { account_id: id.to_string(), target: target.clone() });
            }
            sync_links(sh);
            ensure_place_name(sh, target.place(), &cookie);
            return Ok(pid);
        }
    }
    Err("Roblox didn't open a window within 60 seconds".to_string())
}

fn set_batch(sh: &Shared, idx: usize, text: impl Into<String>) {
    if let Some(item) = lock(sh).batch.get_mut(idx) {
        item.1 = text.into();
    }
}

/// A server a running client of ours is already in (for this place), if any.
fn existing_job(sh: &Shared, place: u64) -> Option<String> {
    lock(sh).assign.values().find_map(|a| match &a.target {
        Target::Job(p, j) if *p == place => Some(j.clone()),
        _ => None,
    })
}

/// Pick a public server with room for everyone (preferring ones that already have players).
fn pick_server(place: u64, need: usize) -> Option<String> {
    let list = roblox::servers(place, true).ok()?;
    let need = need as u64;
    let room = |s: &roblox::Server| s.max_players > s.playing && s.max_players - s.playing >= need;
    list.iter()
        .find(|s| room(*s) && s.playing > 0)
        .or_else(|| list.iter().find(|s| room(*s)))
        .map(|s| s.id.clone())
}

pub fn launch_batch(sh: &Shared, ids: Vec<String>, target: Target) {
    if ids.is_empty() {
        set_notice(sh, "Select at least one account");
        return;
    }
    save(sh); // remembers the last target
    let gen = LAUNCH_GEN.load(Ordering::Relaxed);
    {
        let mut g = lock(sh);
        g.launching = true;
        g.batch = ids.iter().map(|i| (i.clone(), "Queued".to_string())).collect();
    }
    let sh = sh.clone();
    thread::spawn(move || {
        prepare_multi_instance(&sh);
        let mut target = target;
        let (same, cooldown, auto_tile) = {
            let g = lock(&sh);
            let s = &g.data.settings;
            (s.same_server, s.cooldown_secs, s.auto_tile)
        };

        // Same-server: join the server our running clients are in, or pick one for the whole batch.
        if same {
            if let Target::Place(p) = target.clone() {
                if let Some(job) = existing_job(&sh, p) {
                    log(&sh, "Joining the server your running clients are in");
                    target = Target::Job(p, job);
                } else if ids.len() > 1 {
                    match pick_server(p, ids.len()) {
                        Some(job) => {
                            log(&sh, "All accounts will join the same server");
                            target = Target::Job(p, job);
                        }
                        None => log(&sh, "Couldn't pick a shared server, launching normally"),
                    }
                }
            }
        }

        for (idx, id) in ids.iter().enumerate() {
            if LAUNCH_GEN.load(Ordering::Relaxed) != gen {
                break;
            }
            set_batch(&sh, idx, "Launching...");
            match launch_one(&sh, id, &target, gen) {
                Ok(pid) => set_batch(&sh, idx, format!("Running (pid {pid})")),
                Err(e) => {
                    log(&sh, format!("Launch failed: {e}"));
                    set_batch(&sh, idx, format!("Failed: {e}"));
                }
            }
            if idx + 1 < ids.len() {
                let until = Instant::now() + Duration::from_secs(cooldown);
                while Instant::now() < until && LAUNCH_GEN.load(Ordering::Relaxed) == gen {
                    sleep(Duration::from_millis(250));
                }
            }
        }

        if auto_tile && LAUNCH_GEN.load(Ordering::Relaxed) == gen {
            sleep(Duration::from_secs(4));
            arrange(&sh, Arrange::Tile);
        }
        if LAUNCH_GEN.load(Ordering::Relaxed) == gen {
            lock(&sh).launching = false;
        }
    });
}

pub fn stop_launches(sh: &Shared) {
    LAUNCH_GEN.fetch_add(1, Ordering::Relaxed);
    lock(sh).launching = false;
    log(sh, "Stopped pending launches");
}

pub fn kill_pid(sh: &Shared, pid: u32) {
    lock(sh).assign.remove(&pid); // intentional: don't auto-rejoin
    win::kill_pid(pid);
    sync_links(sh);
    log(sh, format!("Closed client {pid}"));
}

pub fn kill_all(sh: &Shared) {
    LAUNCH_GEN.fetch_add(1, Ordering::Relaxed);
    {
        let mut g = lock(sh);
        g.assign.clear();
        g.launching = false;
    }
    let mut n = 0;
    for pid in win::roblox_pids() {
        if win::kill_pid(pid) {
            n += 1;
        }
    }
    sync_links(sh);
    log(sh, format!("Kill all: ended {n} client(s), stopped pending launches"));
}

pub fn fetch_servers(sh: &Shared, place: u64) {
    lock(sh).server_msg = "Loading servers...".to_string();
    let sh = sh.clone();
    thread::spawn(move || match roblox::servers(place, true) {
        Ok(list) => {
            let mut g = lock(&sh);
            g.server_msg = format!("{} servers", list.len());
            g.servers = list;
        }
        Err(e) => {
            let mut g = lock(&sh);
            g.servers.clear();
            g.server_msg = format!("Couldn't load servers: {e}");
        }
    });
}

// ---------------------------------------------------------------------------
// Monitor + auto-rejoin
// ---------------------------------------------------------------------------
fn rejoin(sh: Shared, id: String, target: Target) {
    thread::spawn(move || {
        sleep(Duration::from_secs(5));
        let gen = LAUNCH_GEN.load(Ordering::Relaxed);
        if let Err(e) = launch_one(&sh, &id, &target, gen) {
            log(&sh, format!("Rejoin failed: {e}"));
            // The old server may be gone: fall back to any public server.
            if let Target::Job(p, _) = &target {
                log(&sh, "Trying any public server instead");
                if let Err(e2) = launch_one(&sh, &id, &Target::Place(*p), gen) {
                    log(&sh, format!("Rejoin failed again: {e2}"));
                }
            }
        }
    });
}

pub fn spawn_monitor(sh: Shared) {
    thread::spawn(move || {
        let ncpu = thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
        let mut prev: HashMap<u32, (u64, Instant)> = HashMap::new();
        let mut missing: HashMap<u32, u32> = HashMap::new();
        let mut crashes: HashMap<String, Vec<Instant>> = HashMap::new();

        loop {
            sleep(Duration::from_secs(1));
            let wins = win::roblox_windows();
            let seen: HashSet<u32> = wins.iter().map(|w| w.1).collect();
            let assign_map: HashMap<u32, (String, u64)> = lock(&sh)
                .assign
                .iter()
                .map(|(p, a)| (*p, (a.account_id.clone(), a.target.place())))
                .collect();

            let mut clients = Vec::new();
            for (hwnd, pid) in &wins {
                let (mem, cpu_t, uptime) = win::proc_metrics(*pid).unwrap_or((0.0, 0, 0));
                let now = Instant::now();
                let cpu = match prev.get(pid) {
                    Some((t0, i0)) => {
                        let wall = now.duration_since(*i0).as_secs_f64();
                        if wall > 0.0 {
                            (cpu_t.saturating_sub(*t0) as f64 / 1e7) / wall / ncpu * 100.0
                        } else {
                            0.0
                        }
                    }
                    None => 0.0,
                };
                prev.insert(*pid, (cpu_t, now));
                clients.push(Client {
                    pid: *pid,
                    hwnd: *hwnd,
                    place: assign_map.get(pid).map(|a| a.1),
                    account_id: assign_map.get(pid).map(|a| a.0.clone()),
                    mem_mb: mem,
                    cpu,
                    uptime_s: uptime,
                });
            }
            prev.retain(|p, _| seen.contains(p));

            // Late binding: a client that opened after its launch gave up waiting still gets linked.
            let mut linked_late = false;
            {
                let mut g = lock(&sh);
                g.pending.retain(|p| p.since.elapsed() < Duration::from_secs(180));
                let unassigned: Vec<u32> = seen.iter().copied().filter(|p| !g.assign.contains_key(p)).collect();
                for pid in unassigned {
                    let idx = g
                        .pending
                        .iter()
                        .position(|p| p.since.elapsed() > Duration::from_secs(65) && !p.before.contains(&pid));
                    if let Some(i) = idx {
                        let p = g.pending.remove(i);
                        g.assign.insert(pid, Assignment { account_id: p.account_id, target: p.target });
                        linked_late = true;
                    }
                }
            }
            if linked_late {
                log(&sh, "Linked a late-starting client to its account");
                sync_links(&sh);
            }

            // A client counts as ended only after it has been gone for 5 polls.
            let mut ended: Vec<Assignment> = Vec::new();
            {
                let mut g = lock(&sh);
                g.clients = clients;
                let assigned: Vec<u32> = g.assign.keys().copied().collect();
                for pid in assigned {
                    if seen.contains(&pid) {
                        missing.remove(&pid);
                    } else {
                        let c = missing.entry(pid).or_insert(0);
                        *c += 1;
                        if *c >= 5 {
                            missing.remove(&pid);
                            if let Some(a) = g.assign.remove(&pid) {
                                ended.push(a);
                            }
                        }
                    }
                }
            }

            if !ended.is_empty() {
                sync_links(&sh);
            }
            for a in ended {
                let (auto, name) = {
                    let g = lock(&sh);
                    let name = g
                        .data
                        .accounts
                        .iter()
                        .find(|x| x.id == a.account_id)
                        .map(|x| x.username.clone())
                        .unwrap_or_else(|| "account".to_string());
                    (g.data.settings.auto_rejoin, name)
                };
                log(&sh, format!("Client for {name} ended"));
                if !auto || a.target.place() == 0 {
                    continue;
                }
                let list = crashes.entry(a.account_id.clone()).or_default();
                list.retain(|t| t.elapsed() < Duration::from_secs(600));
                list.push(Instant::now());
                if list.len() > 3 {
                    log(&sh, format!("Gave up rejoining {name}: 3+ crashes in 10 minutes"));
                    continue;
                }
                log(&sh, format!("Auto-rejoin: {name}"));
                rejoin(sh.clone(), a.account_id, a.target);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Anti-AFK
// ---------------------------------------------------------------------------
/// Roblox disconnects a client after 20 idle minutes. We never let one get past this.
const AFK_LIMIT: Duration = Duration::from_secs(18 * 60 + 30);
/// How long a brand-new, untracked client may wait for a polite moment before we insist.
const AFK_FIRST_GRACE: Duration = Duration::from_secs(4 * 60);

/// Remembers, per client, when its idle timer was last reset: by one of our nudges, or by you
/// playing it. That lets a pass skip clients you have just been using.
struct AfkTracker {
    touched: HashMap<u32, Instant>,
    armed_at: Instant,
}

impl AfkTracker {
    fn new() -> Self {
        AfkTracker { touched: HashMap::new(), armed_at: Instant::now() }
    }

    /// How long this client has probably been idle. A client we have no record of is assumed to
    /// have been idle since it started (at most the limit), so it gets nudged on the first pass.
    fn age(&self, pid: u32) -> Duration {
        if let Some(t) = self.touched.get(&pid) {
            return t.elapsed();
        }
        let uptime = win::proc_metrics(pid).map(|m| m.2).unwrap_or(u64::MAX / 4);
        Duration::from_secs(uptime).min(AFK_LIMIT)
    }

    fn track_at(&mut self, pid: u32, age: Duration) {
        let when = Instant::now().checked_sub(age).unwrap_or_else(Instant::now);
        self.touched.insert(pid, when);
    }

    /// Called every second. While you are actively using a Roblox client, that client's idle
    /// timer is being reset by you, so it needs no nudge.
    fn observe_user(&mut self) {
        if win::idle_seconds() >= 2 {
            return;
        }
        if let Some(pid) = win::foreground_roblox_pid() {
            self.touched.insert(pid, Instant::now());
        }
    }

    /// True when a client is close enough to the idle kick that waiting for a quiet moment is no
    /// longer an option.
    fn must_nudge_now(&self) -> bool {
        win::roblox_windows().into_iter().any(|(_, pid)| {
            let known = self.touched.contains_key(&pid);
            (known || self.armed_at.elapsed() >= AFK_FIRST_GRACE) && self.age(pid) >= AFK_LIMIT
        })
    }
}

/// How long to hold each key and pause between them. The defaults are short; with a low FPS cap
/// (Fine-tune page) they are stretched so Roblox still gets at least ~2 frames to see the key.
fn key_timing(sh: &Shared) -> (u64, u64, Duration) {
    let (cap_on, cap) = {
        let g = lock(sh);
        (g.data.settings.fps_cap_enabled, g.data.settings.fps_cap.max(1))
    };
    let frame_ms: u64 = if cap_on { 1000 / (cap as u64) } else { 0 };
    let floor = frame_ms * 5 / 2;
    let f13 = 80u64.max(floor).min(400);
    let space = 100u64.max(floor).min(400);
    let gap = 40u64.max(frame_ms).min(200);
    (f13, space, Duration::from_millis(gap))
}

/// One pass over the Roblox clients. With `all` set (the Run now button) every client is
/// nudged; otherwise clients you used recently are skipped.
fn nudge(sh: &Shared, tracker: &mut AfkTracker, interval: Duration, all: bool) {
    let started = Instant::now();
    let previous = unsafe { win::GetForegroundWindow() };
    let wins = win::roblox_windows();
    // forget clients that have closed
    tracker.touched.retain(|pid, _| wins.iter().any(|(_, p)| p == pid));
    let (f13_ms, space_ms, gap) = key_timing(sh);
    let mut nudged = 0usize;
    let mut skipped = 0usize;
    for (hwnd, pid) in wins {
        let age = tracker.age(pid);
        // If it would still be safe at the next pass, leave this client alone.
        if !all && age + interval < AFK_LIMIT {
            tracker.track_at(pid, age);
            skipped += 1;
            continue;
        }
        if unsafe { win::IsWindow(hwnd) } == 0 || !win::activate(hwnd) {
            continue;
        }
        win::tap_key(win::VK_F13, f13_ms);
        sleep(gap);
        win::tap_key(win::VK_SPACE, space_ms);
        tracker.touched.insert(pid, Instant::now());
        nudged += 1;
    }
    if nudged > 0 && previous != 0 && unsafe { win::IsWindow(previous) } != 0 {
        win::activate(previous);
    }
    if nudged > 0 || skipped > 0 {
        let took = started.elapsed().as_secs_f32();
        if skipped > 0 {
            log(sh, format!("Anti-AFK: nudged {nudged} client(s) in {took:.1} s, skipped {skipped} you used recently"));
        } else {
            log(sh, format!("Anti-AFK: nudged {nudged} client(s) in {took:.1} s"));
        }
    }
}

pub fn toggle_afk(sh: &Shared) {
    let on = {
        let mut g = lock(sh);
        g.data.settings.anti_afk = !g.data.settings.anti_afk;
        g.afk_next = None;
        g.data.settings.anti_afk
    };
    log(sh, if on { "Anti-AFK on" } else { "Anti-AFK off" });
    save(sh);
}

pub fn spawn_afk(sh: Shared) {
    thread::spawn(move || {
        let mut tracker = AfkTracker::new();
        // When the next check for a quiet moment is due. Kept here, not in `afk_next`, so the ring
        // and the overlay see "due, waiting" instead of a countdown that keeps restarting.
        let mut recheck_at: Option<Instant> = None;
        loop {
            sleep(Duration::from_secs(1));
            let (on, interval_min, only_idle, run_now, next) = {
                let g = lock(&sh);
                let s = &g.data.settings;
                (s.anti_afk, s.afk_interval_min.max(1), s.afk_only_idle, g.afk_run_now, g.afk_next)
            };
            if !on && !run_now {
                lock(&sh).afk_next = None;
                tracker.armed_at = Instant::now();
                recheck_at = None;
                continue;
            }
            tracker.observe_user();
            let interval = Duration::from_secs(interval_min * 60);
            let due = run_now || next.map_or(true, |t| Instant::now() >= t);
            if !due {
                continue;
            }
            let mut forced = false;
            if !run_now {
                if recheck_at.map_or(false, |r| Instant::now() < r) {
                    continue;
                }
                // Pick a polite moment: not while a fullscreen app or presentation is in front,
                // and only after a lull in your input (a full minute in "only when I'm away"
                // mode). Unless a client is about to hit Roblox's idle kick: then go now.
                forced = tracker.must_nudge_now();
                if !forced {
                    let need_idle = if only_idle { 60 } else { 5 };
                    if win::fullscreen_busy() || win::idle_seconds() < need_idle {
                        if next.is_none() {
                            // Mark it as due (now) so the displays can say "waiting".
                            lock(&sh).afk_next = Some(Instant::now());
                        }
                        recheck_at = Some(Instant::now() + Duration::from_secs(3));
                        continue;
                    }
                }
            }
            if forced {
                log(&sh, "Anti-AFK: a client is close to the idle kick, nudging now");
            }
            nudge(&sh, &mut tracker, interval, run_now);
            recheck_at = None;
            let mut g = lock(&sh);
            g.afk_run_now = false;
            g.afk_next = Some(Instant::now() + interval);
        }
    });
}

// ---------------------------------------------------------------------------
// Global hotkeys: F8 = toggle anti-AFK, F9 = exit
// ---------------------------------------------------------------------------
pub fn spawn_hotkeys(sh: Shared) {
    thread::spawn(move || unsafe {
        let ok8 = win::RegisterHotKey(0, 1, 0, win::VK_F8);
        let ok9 = win::RegisterHotKey(0, 2, 0, win::VK_F9);
        let ok7 = win::RegisterHotKey(0, 3, 0, 0x76); // F7
        if ok8 == 0 || ok9 == 0 || ok7 == 0 {
            log(&sh, "Couldn't register F7/F8/F9 (already in use?)");
        }
        let mut msg: win::MSG = std::mem::zeroed();
        while win::GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if msg.message == win::WM_HOTKEY {
                match msg.wparam {
                    1 => toggle_afk(&sh),
                    2 => std::process::exit(0),
                    3 => toggle_overlay(&sh),
                    _ => {}
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Window arrangement
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
pub enum Arrange {
    Tile,
    Stack,
    MinimizeAll,
    RestoreAll,
}

pub fn arrange(sh: &Shared, mode: Arrange) {
    let mut wins = win::roblox_windows();
    wins.sort_by_key(|w| w.1); // stable order: oldest process first
    let hw: Vec<isize> = wins.iter().map(|w| w.0).collect();
    if hw.is_empty() {
        log(sh, "No Roblox windows to arrange");
        return;
    }
    match mode {
        Arrange::Tile => win::tile(&hw),
        Arrange::Stack => win::stack(&hw),
        Arrange::MinimizeAll => hw.iter().for_each(|h| win::minimize(*h)),
        Arrange::RestoreAll => {
            // Taking the foreground window by window can take a moment, so keep the UI responsive.
            let sh2 = sh.clone();
            thread::spawn(move || {
                let (_ok, failed) = win::bring_all_to_front(&hw);
                if failed == 0 {
                    log(&sh2, format!("Restored and raised {} window(s)", hw.len()));
                } else {
                    log(&sh2, format!("Raised {} window(s); {failed} would not come forward", hw.len() - failed));
                }
            });
            return;
        }
    }
    let what = match mode {
        Arrange::Tile => "Tiled",
        Arrange::Stack => "Stacked",
        Arrange::MinimizeAll => "Minimized",
        Arrange::RestoreAll => "Restored and raised",
    };
    log(sh, format!("{what} {} window(s)", hw.len()));
}

pub fn show_client(hwnd: isize) {
    win::restore_and_activate(hwnd);
}

pub fn minimize_client(hwnd: isize) {
    win::minimize(hwnd);
}

// ---------------------------------------------------------------------------
// Session memory: remember which running client belongs to which account
// ---------------------------------------------------------------------------
pub fn sync_links(sh: &Shared) {
    {
        let mut g = lock(sh);
        let links: Vec<Link> = g
            .assign
            .iter()
            .filter_map(|(pid, a)| {
                win::proc_start(*pid).map(|start| Link {
                    pid: *pid,
                    start,
                    account_id: a.account_id.clone(),
                    target: a.target.clone(),
                })
            })
            .collect();
        g.data.links = links;
    }
    save(sh);
}

/// On startup: re-attach to clients from the previous session that are still running.
pub fn restore_links(sh: &Shared) {
    let links = lock(sh).data.links.clone();
    let mut restored = 0;
    for l in links {
        let same_process = win::proc_start(l.pid) == Some(l.start);
        let is_roblox = win::process_name_of_pid(l.pid).map_or(false, |n| n.eq_ignore_ascii_case(win::ROBLOX_EXE));
        if same_process && is_roblox {
            lock(sh).assign.insert(l.pid, Assignment { account_id: l.account_id, target: l.target });
            restored += 1;
        }
    }
    if restored > 0 {
        log(sh, format!("Reconnected to {restored} client(s) from your last session"));
    }
    sync_links(sh);

    let linked: HashSet<u32> = lock(sh).assign.keys().copied().collect();
    let strays = win::roblox_windows().iter().filter(|(_, p)| !linked.contains(p)).count();
    if strays > 0 {
        log(
            sh,
            format!("{strays} Roblox client(s) were already open outside RoAFK. Link them on the Instances page, or close them so every account gets its own client."),
        );
    }
}

/// Manually attach a running client to an account (for clients not started by RoAFK).
pub fn link_client(sh: &Shared, pid: u32, account_id: String) {
    let target = {
        let g = lock(sh);
        roblox::parse_target(&g.data.settings.last_target, &g.data.settings.last_job).unwrap_or(Target::Place(0))
    };
    lock(sh).assign.insert(pid, Assignment { account_id, target });
    sync_links(sh);
    log(sh, format!("Linked client {pid} to an account"));
}

// ---------------------------------------------------------------------------
// Fine-tune: Roblox FastFlags (fps cap, lighter rendering). Retained between sessions.
// ---------------------------------------------------------------------------
const TWEAK_KEYS: &[&str] = &[
    "DFIntTaskSchedulerTargetFps",
    "DFIntDebugFRMQualityLevelOverride",
    "FIntDebugForceMSAASamples",
    "DFFlagTextureQualityOverrideEnabled",
    "DFIntTextureQualityOverride",
    "FFlagDebugGraphicsPreferD3D11",
    "FFlagDebugGraphicsPreferD3D11FL10",
    "FFlagDebugGraphicsPreferVulkan",
    "FFlagDebugGraphicsPreferOpenGL",
    "FFlagDebugSkyGray",
    "FIntFRMMinGrassDistance",
    "FIntFRMMaxGrassDistance",
    "FIntRenderGrassDetailStrands",
    "DFFlagDebugPauseVoxelizer",
];

/// The flags our settings ask for. Anything in TWEAK_KEYS that isn't listed here gets removed.
pub fn tweak_flags(s: &Settings) -> Vec<(&'static str, Value)> {
    let mut v: Vec<(&'static str, Value)> = Vec::new();
    if s.fps_cap_enabled {
        v.push(("DFIntTaskSchedulerTargetFps", json!(s.fps_cap)));
    }
    if s.lowest_graphics {
        v.push(("DFIntDebugFRMQualityLevelOverride", json!(1)));
    }
    if s.msaa > 0 {
        v.push(("FIntDebugForceMSAASamples", json!(s.msaa)));
    }
    if s.texture_quality > 0 {
        v.push(("DFFlagTextureQualityOverrideEnabled", json!(true)));
        v.push(("DFIntTextureQualityOverride", json!(s.texture_quality - 1)));
    }
    match s.render_api {
        1 => v.push(("FFlagDebugGraphicsPreferD3D11", json!(true))),
        2 => v.push(("FFlagDebugGraphicsPreferD3D11FL10", json!(true))),
        3 => v.push(("FFlagDebugGraphicsPreferVulkan", json!(true))),
        4 => v.push(("FFlagDebugGraphicsPreferOpenGL", json!(true))),
        _ => {}
    }
    if s.grey_sky {
        v.push(("FFlagDebugSkyGray", json!(true)));
    }
    if s.no_grass {
        v.push(("FIntFRMMinGrassDistance", json!(0)));
        v.push(("FIntFRMMaxGrassDistance", json!(0)));
        v.push(("FIntRenderGrassDetailStrands", json!(0)));
    }
    if s.pause_lighting {
        v.push(("DFFlagDebugPauseVoxelizer", json!(true)));
    }
    v
}

fn roblox_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox"))
}

fn latest_roblox_version_dir() -> Option<PathBuf> {
    let base = roblox_dir()?.join("Versions");
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(&base).ok()?.flatten() {
        let p = e.path();
        if p.join("RobloxPlayerBeta.exe").exists() {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            if best.as_ref().map_or(true, |(bt, _)| t > *bt) {
                best = Some((t, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Writes only our own keys into ClientSettings\ClientAppSettings.json; other keys are left alone.
pub fn apply_tweaks(s: &Settings) -> Result<(), String> {
    let dir = latest_roblox_version_dir().ok_or_else(|| "Roblox install not found".to_string())?;
    let settings_dir = dir.join("ClientSettings");
    let file = settings_dir.join("ClientAppSettings.json");

    let mut obj: serde_json::Map<String, Value> = match std::fs::read(&file) {
        Ok(bytes) if !bytes.is_empty() => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(m)) => m,
            _ => return Err("ClientAppSettings.json isn't valid JSON, left untouched".to_string()),
        },
        _ => serde_json::Map::new(),
    };

    for k in TWEAK_KEYS {
        obj.remove(*k);
    }
    for (k, v) in tweak_flags(s) {
        obj.insert(k.to_string(), v);
    }

    if obj.is_empty() {
        if file.exists() {
            let _ = std::fs::remove_file(&file);
        }
        return Ok(());
    }
    std::fs::create_dir_all(&settings_dir).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(&Value::Object(obj)).map_err(|e| e.to_string())?;
    std::fs::write(&file, bytes).map_err(|e| e.to_string())
}

pub fn sync_tweaks(sh: &Shared) {
    let s = lock(sh).data.settings.clone();
    let wants_any = !tweak_flags(&s).is_empty();
    if let Err(e) = apply_tweaks(&s) {
        if wants_any {
            log(sh, format!("Fine-tune: {e}"));
        }
    }
}
