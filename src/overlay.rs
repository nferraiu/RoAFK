//! Always-on-top mini status pill (native window on its own thread).
//! Drag it anywhere, right-click it to hide it. F7 toggles it.
use crate::engine::{self, Shared};
use crate::win;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

const W: i32 = 300;
const H: i32 = 40;

static ON: AtomicBool = AtomicBool::new(false);
static HWND: AtomicIsize = AtomicIsize::new(0);
static STATE: OnceLock<Shared> = OnceLock::new();

type WndProc = unsafe extern "system" fn(isize, u32, usize, isize) -> isize;

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: u32,
    style: u32,
    wnd_proc: WndProc,
    cls_extra: i32,
    wnd_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: isize,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: isize,
    erase: i32,
    rc_paint: win::RECT,
    restore: i32,
    inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const u8,
    ) -> isize;
    fn DefWindowProcW(h: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn DispatchMessageW(msg: *const win::MSG) -> isize;
    fn SetTimer(h: isize, id: usize, ms: u32, proc_: usize) -> usize;
    fn InvalidateRect(h: isize, rc: *const win::RECT, erase: i32) -> i32;
    fn BeginPaint(h: isize, ps: *mut PAINTSTRUCT) -> isize;
    fn EndPaint(h: isize, ps: *const PAINTSTRUCT) -> i32;
    fn SetLayeredWindowAttributes(h: isize, key: u32, alpha: u8, flags: u32) -> i32;
    fn SetWindowRgn(h: isize, rgn: isize, redraw: i32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn LoadCursorW(instance: isize, name: usize) -> isize;
    fn FillRect(hdc: isize, rc: *const win::RECT, brush: isize) -> i32;
    fn DrawTextW(hdc: isize, text: *const u16, count: i32, rc: *mut win::RECT, format: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn CreateCompatibleBitmap(hdc: isize, w: i32, h: i32) -> isize;
    fn SelectObject(hdc: isize, obj: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn BitBlt(dst: isize, x: i32, y: i32, w: i32, h: i32, src: isize, sx: i32, sy: i32, rop: u32) -> i32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn Ellipse(hdc: isize, l: i32, t: i32, r: i32, b: i32) -> i32;
    fn GetStockObject(index: i32) -> isize;
    fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> isize;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_family: u32,
        face: *const u16,
    ) -> isize;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// Show or hide the overlay (safe to call from any thread).
pub fn set_visible(on: bool) {
    ON.store(on, Ordering::Relaxed);
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            if on {
                win::ShowWindow(h, 4); // SW_SHOWNOACTIVATE
                win::SetWindowPos(h, -1, 0, 0, 0, 0, 0x0013); // topmost, no move/size/activate
            } else {
                win::ShowWindow(h, win::SW_HIDE);
            }
        }
    }
}

unsafe fn draw_text(hdc: isize, text: &str, left: i32, right: i32, h: i32, color: u32, flags: u32) {
    SetTextColor(hdc, color);
    let w = win::wide(text);
    let mut rc = win::RECT { left, top: 0, right, bottom: h };
    DrawTextW(hdc, w.as_ptr(), -1, &mut rc, flags);
}

unsafe fn paint(hwnd: isize) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = win::RECT::default();
    win::GetClientRect(hwnd, &mut rc);
    let (w, h) = (rc.right, rc.bottom);

    let (clients, afk_on, next) = match STATE.get() {
        Some(sh) => {
            let g = engine::lock(sh);
            (g.clients.len(), g.data.settings.anti_afk, g.afk_next)
        }
        None => (0, false, None),
    };

    // Draw off-screen, then blit (no flicker)
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem, bmp);

    let bg = CreateSolidBrush(rgb(0x11, 0x11, 0x11));
    FillRect(mem, &rc, bg);
    DeleteObject(bg);

    let dot_color = if clients > 0 { rgb(0x4A, 0xDE, 0x80) } else { rgb(0xF8, 0x71, 0x71) };
    let dot = CreateSolidBrush(dot_color);
    let old_brush = SelectObject(mem, dot);
    let old_pen = SelectObject(mem, GetStockObject(8)); // NULL_PEN
    Ellipse(mem, 18, h / 2 - 5, 28, h / 2 + 5);
    SelectObject(mem, old_pen);
    SelectObject(mem, old_brush);
    DeleteObject(dot);

    let face = win::wide("Segoe UI");
    let font = CreateFontW(-16, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
    let old_font = SelectObject(mem, font);
    SetBkMode(mem, 1); // TRANSPARENT

    const LEFT: u32 = 0x0004 | 0x0020 | 0x0100; // DT_VCENTER | DT_SINGLELINE | DT_NOCLIP
    const RIGHT: u32 = 0x0002 | 0x0004 | 0x0020 | 0x0100;
    draw_text(mem, "RoAFK", 38, 100, h, rgb(0x94, 0x94, 0x94), LEFT);

    let plural = if clients == 1 { "" } else { "s" };
    let status = if afk_on {
        match next {
            Some(t) => {
                let s = t.saturating_duration_since(Instant::now()).as_secs();
                format!("{clients} client{plural}  ·  AFK {:02}:{:02}", s / 60, s % 60)
            }
            None => format!("{clients} client{plural}  ·  AFK ..."),
        }
    } else {
        format!("{clients} client{plural}")
    };
    draw_text(mem, &status, 100, w - 22, h, rgb(0xED, 0xED, 0xED), RIGHT);

    SelectObject(mem, old_font);
    DeleteObject(font);

    BitBlt(hdc, 0, 0, w, h, mem, 0, 0, 0x00CC0020); // SRCCOPY
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn overlay_proc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        0x000F => {
            paint(hwnd); // WM_PAINT
            0
        }
        0x0014 => 1, // WM_ERASEBKGND
        0x0113 => {
            // WM_TIMER: repaint and stay above borderless-fullscreen games
            if win::IsWindowVisible(hwnd) != 0 {
                win::SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x0013);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        0x0084 => 2, // WM_NCHITTEST -> HTCAPTION: drag anywhere
        0x0021 => 3, // WM_MOUSEACTIVATE -> MA_NOACTIVATE: never steal focus from the game
        0x00A3 => 0, // WM_NCLBUTTONDBLCLK: ignore
        0x00A5 => {
            // WM_NCRBUTTONUP: right-click hides
            if let Some(sh) = STATE.get() {
                engine::set_overlay(sh, false);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn spawn(sh: Shared) {
    let initial = engine::lock(&sh).data.settings.overlay;
    ON.store(initial, Ordering::Relaxed);
    let _ = STATE.set(sh);
    std::thread::spawn(|| unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let class = win::wide("RoAFKOverlay");
        let wc = WNDCLASSEXW {
            cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            wnd_proc: overlay_proc,
            cls_extra: 0,
            wnd_extra: 0,
            instance: inst,
            icon: 0,
            cursor: LoadCursorW(0, 32512), // IDC_ARROW
            background: 0,
            menu_name: std::ptr::null(),
            class_name: class.as_ptr(),
            icon_sm: 0,
        };
        RegisterClassExW(&wc);

        // TOPMOST | TOOLWINDOW (no taskbar button) | LAYERED | NOACTIVATE
        let ex_style: u32 = 0x0000_0008 | 0x0000_0080 | 0x0008_0000 | 0x0800_0000;
        let title = win::wide("RoAFK Overlay");
        let x = GetSystemMetrics(0) - W - 24;
        let hwnd = CreateWindowExW(
            ex_style,
            class.as_ptr(),
            title.as_ptr(),
            0x8000_0000, // WS_POPUP
            x,
            24,
            W,
            H,
            0,
            0,
            inst,
            std::ptr::null(),
        );
        if hwnd == 0 {
            return;
        }
        let rgn = CreateRoundRectRgn(0, 0, W + 1, H + 1, H, H);
        SetWindowRgn(hwnd, rgn, 1);
        SetLayeredWindowAttributes(hwnd, 0, 220, 0x2); // LWA_ALPHA
        SetTimer(hwnd, 1, 500, 0);

        HWND.store(hwnd, Ordering::Relaxed);
        if ON.load(Ordering::Relaxed) {
            set_visible(true);
        }

        let mut msg: win::MSG = std::mem::zeroed();
        while win::GetMessageW(&mut msg, 0, 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    });
}
