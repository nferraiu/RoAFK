//! Thin hand-written Win32 bindings (only what RoAFK needs) plus safe helpers.
#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub type HWND = isize;
pub type BOOL = i32;

pub const ROBLOX_EXE: &str = "RobloxPlayerBeta.exe";

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt_x: i32,
    pub pt_y: i32,
    pub private: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SYSTEMTIME {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct FILETIME {
    pub low: u32,
    pub high: u32,
}
impl FILETIME {
    pub fn as_u64(&self) -> u64 {
        ((self.high as u64) << 32) | self.low as u64
    }
}

#[repr(C)]
pub struct MemCounters {
    pub cb: u32,
    pub page_fault_count: u32,
    pub peak_working_set: usize,
    pub working_set: usize,
    pub q_peak_paged: usize,
    pub q_paged: usize,
    pub q_peak_nonpaged: usize,
    pub q_nonpaged: usize,
    pub pagefile: usize,
    pub peak_pagefile: usize,
}

#[repr(C)]
pub struct LASTINPUTINFO {
    pub cb: u32,
    pub time: u32,
}

#[repr(C)]
pub struct DATA_BLOB {
    pub cb: u32,
    pub pb: *mut u8,
}

pub const WM_HOTKEY: u32 = 0x0312;
pub const VK_F8: u32 = 0x77;
pub const VK_F9: u32 = 0x78;
pub const VK_F13: u8 = 0x7C;
pub const VK_SPACE: u8 = 0x20;
pub const VK_MENU: u8 = 0x12;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_RESTORE: i32 = 9;
pub const ERROR_ALREADY_EXISTS: u32 = 183;

pub type EnumProc = unsafe extern "system" fn(HWND, isize) -> BOOL;

#[link(name = "user32")]
extern "system" {
    pub fn EnumWindows(f: EnumProc, lparam: isize) -> BOOL;
    pub fn IsWindowVisible(h: HWND) -> BOOL;
    pub fn IsWindow(h: HWND) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn BringWindowToTop(h: HWND) -> BOOL;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    pub fn GetWindowTextW(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn AttachThreadInput(from: u32, to: u32, attach: BOOL) -> BOOL;
    pub fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
    pub fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
    pub fn RegisterHotKey(h: HWND, id: i32, modifiers: u32, vk: u32) -> BOOL;
    pub fn GetMessageW(msg: *mut MSG, h: HWND, min: u32, max: u32) -> BOOL;
    pub fn GetLastInputInfo(info: *mut LASTINPUTINFO) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    pub fn ShellExecuteW(
        h: HWND,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
    /// QUERY_USER_NOTIFICATION_STATE of the current user (S_OK = 0 on success).
    pub fn SHQueryUserNotificationState(state: *mut i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> isize;
    pub fn CloseHandle(h: isize) -> BOOL;
    pub fn TerminateProcess(h: isize, code: u32) -> BOOL;
    pub fn QueryFullProcessImageNameW(process: isize, flags: u32, name: *mut u16, size: *mut u32) -> BOOL;
    pub fn GetProcessTimes(
        process: isize,
        creation: *mut FILETIME,
        exit: *mut FILETIME,
        kernel: *mut FILETIME,
        user: *mut FILETIME,
    ) -> BOOL;
    pub fn K32GetProcessMemoryInfo(process: isize, counters: *mut MemCounters, cb: u32) -> BOOL;
    pub fn GetSystemTimeAsFileTime(ft: *mut FILETIME);
    pub fn GetCurrentThreadId() -> u32;
    pub fn GetLastError() -> u32;
    pub fn GetTickCount() -> u32;
    pub fn CreateMutexW(attrs: *const u8, initial_owner: BOOL, name: *const u16) -> isize;
    pub fn GetLocalTime(t: *mut SYSTEMTIME);
    pub fn LocalFree(h: *mut c_void) -> *mut c_void;
}

#[link(name = "crypt32")]
extern "system" {
    pub fn CryptProtectData(
        data_in: *const DATA_BLOB,
        descr: *const u16,
        entropy: *const DATA_BLOB,
        reserved: *const u8,
        prompt: *const u8,
        flags: u32,
        data_out: *mut DATA_BLOB,
    ) -> BOOL;
    pub fn CryptUnprotectData(
        data_in: *const DATA_BLOB,
        descr: *mut *mut u16,
        entropy: *const DATA_BLOB,
        reserved: *const u8,
        prompt: *const u8,
        flags: u32,
        data_out: *mut DATA_BLOB,
    ) -> BOOL;
}

// ---------------------------------------------------------------------------
// Safe helpers
// ---------------------------------------------------------------------------
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

pub fn process_name_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(path.rsplit('\\').next().unwrap_or("").to_string())
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: isize) -> BOOL {
    let out = &mut *(lparam as *mut Vec<(HWND, u32)>);
    if IsWindowVisible(hwnd) != 0 {
        let pid = pid_of(hwnd);
        if pid != 0 && !out.iter().any(|(_, p)| *p == pid) {
            if let Some(name) = process_name_of_pid(pid) {
                if name.eq_ignore_ascii_case(ROBLOX_EXE) {
                    out.push((hwnd, pid));
                }
            }
        }
    }
    1
}

/// One (window, pid) pair per running Roblox client that has a visible window.
pub fn roblox_windows() -> Vec<(HWND, u32)> {
    let mut out: Vec<(HWND, u32)> = Vec::new();
    unsafe {
        EnumWindows(enum_proc, &mut out as *mut Vec<(HWND, u32)> as isize);
    }
    out
}

/// (working set MB, cpu time in 100ns units, uptime seconds)
pub fn proc_metrics(pid: u32) -> Option<(f64, u64, u64)> {
    unsafe {
        let h = OpenProcess(0x0410, 0, pid); // QUERY_INFORMATION | VM_READ
        if h == 0 {
            return None;
        }
        let mut mc: MemCounters = std::mem::zeroed();
        mc.cb = std::mem::size_of::<MemCounters>() as u32;
        let mem_ok = K32GetProcessMemoryInfo(h, &mut mc, mc.cb) != 0;
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let t_ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
        CloseHandle(h);
        if !mem_ok || !t_ok {
            return None;
        }
        let mut now = FILETIME::default();
        GetSystemTimeAsFileTime(&mut now);
        let uptime = now.as_u64().saturating_sub(c.as_u64()) / 10_000_000;
        Some((mc.working_set as f64 / 1_048_576.0, k.as_u64() + u.as_u64(), uptime))
    }
}

pub fn kill_pid(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(0x0001, 0, pid); // PROCESS_TERMINATE
        if h == 0 {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ok
    }
}

pub fn shell_open(target: &str) -> Result<(), String> {
    let op = wide("open");
    let file = wide(target);
    let r = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    if r > 32 {
        Ok(())
    } else {
        Err(format!("Windows couldn't open it (code {r}). Is Roblox installed?"))
    }
}

/// True while a fullscreen app (game, video), a Direct3D fullscreen game or presentation mode is
/// in front: Windows' own "don't disturb me now" signal. Locked screens and Focus Assist are
/// deliberately not counted.
pub fn fullscreen_busy() -> bool {
    let mut state: i32 = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    // 2 = QUNS_BUSY, 3 = QUNS_RUNNING_D3D_FULL_SCREEN, 4 = QUNS_PRESENTATION_MODE
    hr >= 0 && matches!(state, 2 | 3 | 4)
}

/// Process id of the Roblox client in front right now, if the foreground window is one.
pub fn foreground_roblox_pid() -> Option<u32> {
    let h = unsafe { GetForegroundWindow() };
    if h == 0 {
        return None;
    }
    let pid = pid_of(h);
    if pid != 0 && process_name_of_pid(pid).map_or(false, |n| n.eq_ignore_ascii_case(ROBLOX_EXE)) {
        Some(pid)
    } else {
        None
    }
}

pub fn idle_seconds() -> u64 {
    unsafe {
        let mut li = LASTINPUTINFO { cb: std::mem::size_of::<LASTINPUTINFO>() as u32, time: 0 };
        if GetLastInputInfo(&mut li) == 0 {
            return 0;
        }
        (GetTickCount().wrapping_sub(li.time) / 1000) as u64
    }
}

pub fn local_time() -> (u16, u16, u16) {
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    (t.hour, t.minute, t.second)
}

pub fn own_window(title: &str) -> HWND {
    let t = wide(title);
    unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) }
}

pub fn show_window(title: &str) {
    let h = own_window(title);
    if h != 0 {
        unsafe {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
    }
}

pub fn hide_window(title: &str) {
    let h = own_window(title);
    if h != 0 {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

pub fn is_foreground(h: HWND) -> bool {
    unsafe { GetForegroundWindow() == h }
}

/// Bring a window to the foreground and wait (up to 3 s) until it is active.
pub fn activate(hwnd: HWND) -> bool {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        if is_foreground(hwnd) {
            return true;
        }
        let fg = GetForegroundWindow();
        let cur = GetCurrentThreadId();
        let fg_thread = if fg != 0 { GetWindowThreadProcessId(fg, null_mut()) } else { 0 };
        let attached = fg_thread != 0 && fg_thread != cur && AttachThreadInput(cur, fg_thread, 1) != 0;
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        if attached {
            AttachThreadInput(cur, fg_thread, 0);
        }
        let start = Instant::now();
        let mut alt_tried = false;
        while start.elapsed() < Duration::from_secs(3) {
            if is_foreground(hwnd) {
                return true;
            }
            if !alt_tried && start.elapsed() > Duration::from_millis(800) {
                alt_tried = true;
                keybd_event(VK_MENU, 0, 0, 0);
                keybd_event(VK_MENU, 0, KEYEVENTF_KEYUP, 0);
                SetForegroundWindow(hwnd);
            }
            sleep(Duration::from_millis(10));
        }
        is_foreground(hwnd)
    }
}

pub fn tap_key(vk: u8, hold_ms: u64) {
    unsafe {
        let scan = MapVirtualKeyW(vk as u32, 0) as u8;
        keybd_event(vk, scan, 0, 0);
        sleep(Duration::from_millis(hold_ms));
        keybd_event(vk, scan, KEYEVENTF_KEYUP, 0);
    }
}

// ---------------------------------------------------------------------------
// Window arrangement (tile / stack)
// ---------------------------------------------------------------------------
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    pub fn GetClientRect(h: HWND, rc: *mut RECT) -> BOOL;
    pub fn SetWindowPos(h: HWND, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
    pub fn IsZoomed(h: HWND) -> BOOL;
    pub fn SystemParametersInfoW(action: u32, param: u32, pv: *mut RECT, winini: u32) -> BOOL;
}

pub fn work_area() -> RECT {
    let mut rc = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
    unsafe {
        SystemParametersInfoW(0x0030, 0, &mut rc, 0); // SPI_GETWORKAREA
    }
    rc
}

fn place(h: HWND, x: i32, y: i32, w: i32, hh: i32, z_top: bool) {
    unsafe {
        if IsIconic(h) != 0 || IsZoomed(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        // SWP_NOACTIVATE | SWP_SHOWWINDOW (+ SWP_NOZORDER when we don't care about order)
        let flags = if z_top { 0x0010 | 0x0040 } else { 0x0004 | 0x0010 | 0x0040 };
        SetWindowPos(h, 0, x, y, w, hh, flags);
    }
}

/// Arrange windows in an even grid across the primary monitor's work area.
pub fn tile(hwnds: &[HWND]) {
    let n = hwnds.len() as i32;
    if n == 0 {
        return;
    }
    let wa = work_area();
    let (ww, wh) = (wa.right - wa.left, wa.bottom - wa.top);
    let cols = (n as f64).sqrt().ceil() as i32;
    let rows = (n + cols - 1) / cols;
    let (cw, ch) = (ww / cols, wh / rows);
    for (i, h) in hwnds.iter().enumerate() {
        let i = i as i32;
        place(*h, wa.left + (i % cols) * cw, wa.top + (i / cols) * ch, cw, ch, false);
    }
}

/// Cascade windows on top of each other, each offset a little from the last.
pub fn stack(hwnds: &[HWND]) {
    let n = hwnds.len() as i32;
    if n == 0 {
        return;
    }
    let wa = work_area();
    let (ww, wh) = (wa.right - wa.left, wa.bottom - wa.top);
    let (sw, sh) = (ww * 7 / 10, wh * 7 / 10);
    let step = if n > 1 { ((ww - sw) / (n - 1)).min((wh - sh) / (n - 1)).min(56) } else { 0 };
    for (i, h) in hwnds.iter().enumerate() {
        let off = i as i32 * step;
        place(*h, wa.left + off, wa.top + off, sw, sh, true);
    }
}

pub fn minimize(h: HWND) {
    unsafe {
        ShowWindow(h, 6); // SW_MINIMIZE
    }
}

pub fn restore(h: HWND) {
    unsafe {
        ShowWindow(h, SW_RESTORE);
    }
}

/// Bring every window to the front, keeping each one's position and size. Each window is
/// properly activated in turn (restoring it first if minimized): Windows only lets another
/// process's window rise above whatever is in front, such as a fullscreen browser, once that
/// window has taken the foreground. They go in the given order, so the last one ends frontmost.
/// Returns (brought forward, could not be).
pub fn bring_all_to_front(hwnds: &[HWND]) -> (usize, usize) {
    let mut ok = 0;
    let mut failed = 0;
    for h in hwnds {
        if activate(*h) {
            ok += 1;
        } else {
            // last resort: restore it and raise it without activating
            unsafe {
                ShowWindow(*h, SW_RESTORE);
                // SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW
                SetWindowPos(*h, 0, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010 | 0x0040);
            }
            failed += 1;
        }
    }
    (ok, failed)
}

pub fn restore_and_activate(h: HWND) {
    restore(h);
    activate(h);
}

// ---------------------------------------------------------------------------
// DWM live thumbnails (flicker-free previews: Windows composes them for us)
// ---------------------------------------------------------------------------
#[repr(C)]
pub struct DwmThumbProps {
    pub flags: u32,
    pub dest: RECT,
    pub src: RECT,
    pub opacity: u8,
    pub visible: BOOL,
    pub client_only: BOOL,
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmRegisterThumbnail(dest: HWND, src: HWND, out: *mut isize) -> i32;
    pub fn DwmUnregisterThumbnail(thumb: isize) -> i32;
    pub fn DwmUpdateThumbnailProperties(thumb: isize, props: *const DwmThumbProps) -> i32;
    pub fn DwmSetWindowAttribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
}

/// Windows 11: ask DWM for rounded corners on our frameless window.
pub fn set_round_corners(h: HWND) {
    let pref: i32 = 2; // DWMWCP_ROUND
    unsafe {
        DwmSetWindowAttribute(h, 33, &pref as *const i32 as *const c_void, 4);
    }
}

/// Process creation time (FILETIME as u64): identifies a process even if its pid is reused.
pub fn proc_start(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(0x1000, 0, pid);
        if h == 0 {
            return None;
        }
        let (mut c, mut e, mut k, mut u) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
        CloseHandle(h);
        if ok {
            Some(c.as_u64())
        } else {
            None
        }
    }
}

pub fn thumb_register(dest: HWND, src: HWND) -> Option<isize> {
    let mut h = 0isize;
    let hr = unsafe { DwmRegisterThumbnail(dest, src, &mut h) };
    if hr == 0 && h != 0 {
        Some(h)
    } else {
        None
    }
}

pub fn thumb_unregister(h: isize) {
    unsafe {
        DwmUnregisterThumbnail(h);
    }
}

/// Show the thumbnail in `dest` (client pixels of our window), or hide it with `None`.
/// `src` (pixels of the source window's client area) crops what is shown, so a preview that is
/// only partly scrolled into view can still be drawn: `dest` is the visible slice and `src` the
/// matching slice of the game window. `None` shows the whole window.
pub fn thumb_update(h: isize, dest: Option<RECT>, src: Option<RECT>) {
    let props = match dest {
        // DWM_TNP_RECTDESTINATION | OPACITY | VISIBLE | SOURCECLIENTAREAONLY (+ RECTSOURCE)
        Some(d) => {
            let mut flags = 0x1 | 0x4 | 0x8 | 0x10;
            let mut s = RECT::default();
            if let Some(r) = src {
                flags |= 0x2;
                s = r;
            }
            DwmThumbProps { flags, dest: d, src: s, opacity: 255, visible: 1, client_only: 1 }
        }
        None => DwmThumbProps { flags: 0x8, dest: RECT::default(), src: RECT::default(), opacity: 255, visible: 0, client_only: 1 },
    };
    unsafe {
        DwmUpdateThumbnailProperties(h, &props);
    }
}

pub fn client_size(hwnd: HWND) -> Option<(i32, i32)> {
    let mut rc = RECT::default();
    let ok = unsafe { GetClientRect(hwnd, &mut rc) } != 0;
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if ok && w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Frameless window: start the native resize loop from one of our own edge handles
// ---------------------------------------------------------------------------
#[link(name = "user32")]
extern "system" {
    pub fn ReleaseCapture() -> BOOL;
    pub fn SendMessageW(h: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
}

/// `ht` is a hit-test code: 10 left, 11 right, 12 top, 13 top-left, 14 top-right,
/// 15 bottom, 16 bottom-left, 17 bottom-right.
pub fn start_native_resize(h: HWND, ht: usize) {
    if h != 0 {
        unsafe {
            ReleaseCapture();
            SendMessageW(h, 0x00A1, ht, 0); // WM_NCLBUTTONDOWN
        }
    }
}

// ---------------------------------------------------------------------------
// Every running RobloxPlayerBeta.exe, whether or not it has a visible window yet
// ---------------------------------------------------------------------------
#[repr(C)]
pub struct PROCESSENTRY32W {
    pub size: u32,
    pub usage: u32,
    pub pid: u32,
    pub heap: usize,
    pub module: u32,
    pub threads: u32,
    pub parent: u32,
    pub pri: i32,
    pub flags: u32,
    pub exe: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    pub fn Process32FirstW(snapshot: isize, entry: *mut PROCESSENTRY32W) -> BOOL;
    pub fn Process32NextW(snapshot: isize, entry: *mut PROCESSENTRY32W) -> BOOL;
}

pub fn roblox_pids() -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(0x2, 0); // TH32CS_SNAPPROCESS
        if snap == -1 || snap == 0 {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.size = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.exe.iter().position(|c| *c == 0).unwrap_or(e.exe.len());
            let name = String::from_utf16_lossy(&e.exe[..len]);
            if name.eq_ignore_ascii_case(ROBLOX_EXE) {
                out.push(e.pid);
            }
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

// ---------------------------------------------------------------------------
// Named events / mutexes, used to talk to the lock keeper helper
// ---------------------------------------------------------------------------
#[link(name = "kernel32")]
extern "system" {
    pub fn CreateEventW(attrs: *const u8, manual_reset: BOOL, initial: BOOL, name: *const u16) -> isize;
    pub fn OpenEventW(access: u32, inherit: BOOL, name: *const u16) -> isize;
    pub fn SetEvent(h: isize) -> BOOL;
    pub fn ResetEvent(h: isize) -> BOOL;
    pub fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    pub fn OpenMutexW(access: u32, inherit: BOOL, name: *const u16) -> isize;
}
