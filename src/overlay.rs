//! Always-on-top mini status pill (native window on its own thread).
//! Drag it anywhere, right-click it to hide it. F7 toggles it.
//!
//! The pill is a per-pixel-alpha layered window: every frame we draw it into a 32-bit bitmap
//! ourselves (anti-aliased shapes, GDI only for the text) and hand it to Windows with
//! UpdateLayeredWindow. That gives smooth rounded corners and a smooth status dot, which GDI
//! shapes and window regions cannot do. Colours follow the app's accent and light/dark mode.
use crate::engine::{self, Shared};
use crate::ui;
use crate::win;
use eframe::egui::Color32;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// Size at 100% display scaling; multiplied by the system DPI scale.
const BASE_W: f32 = 300.0;
const BASE_H: f32 = 44.0;

static ON: AtomicBool = AtomicBool::new(false);
static HWND: AtomicIsize = AtomicIsize::new(0);
static STATE: OnceLock<Shared> = OnceLock::new();
/// f32 bits of the DPI scale (1.0 = 96 dpi).
static SCALE: AtomicU32 = AtomicU32::new(0x3F80_0000);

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
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32, // negative = top-down rows
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_ppm: i32,
    y_ppm: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct Pt {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Sz {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct Blend {
    op: u8,
    flags: u8,
    alpha: u8,
    format: u8,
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
    fn GetSystemMetrics(index: i32) -> i32;
    fn LoadCursorW(instance: isize, name: usize) -> isize;
    fn DrawTextW(hdc: isize, text: *const u16, count: i32, rc: *mut win::RECT, format: u32) -> i32;
    fn GetDC(h: isize) -> isize;
    fn ReleaseDC(h: isize, hdc: isize) -> i32;
    fn UpdateLayeredWindow(
        h: isize,
        hdc_dst: isize,
        pt_dst: *const Pt,
        size: *const Sz,
        hdc_src: isize,
        pt_src: *const Pt,
        key: u32,
        blend: *const Blend,
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn DeleteObject(obj: isize) -> i32;
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn CreateDIBSection(hdc: isize, bmi: *const BitmapInfoHeader, usage: u32, bits: *mut *mut u8, section: isize, offset: u32) -> isize;
    fn GdiFlush() -> i32;
    fn GetDeviceCaps(hdc: isize, index: i32) -> i32;
    fn SelectObject(hdc: isize, obj: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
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

fn rgb(c: (u8, u8, u8)) -> u32 {
    c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16
}

fn c3(c: Color32) -> (u8, u8, u8) {
    (c.r(), c.g(), c.b())
}

fn scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Relaxed))
}

/// System DPI scale (1.0 at 96 dpi, 1.5 at 144 dpi, ...).
fn dpi_scale() -> f32 {
    unsafe {
        let dc = GetDC(0);
        if dc == 0 {
            return 1.0;
        }
        let dpi = GetDeviceCaps(dc, 88); // LOGPIXELSX
        ReleaseDC(0, dc);
        if dpi >= 96 {
            (dpi as f32 / 96.0).min(3.0)
        } else {
            1.0
        }
    }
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

// ---------------------------------------------------------------------------
// Tiny software rasteriser: anti-aliased circles and rounded rectangles
// ---------------------------------------------------------------------------
struct Canvas<'a> {
    buf: &'a mut [u32],
    w: i32,
    h: i32,
}

/// Signed distance from a point to a rounded rectangle (negative inside).
fn rr_sdf(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) / 2.0;
    let cy = (y0 + y1) / 2.0;
    let hx = (x1 - x0) / 2.0 - r;
    let hy = (y1 - y0) / 2.0 - r;
    let qx = (px - cx).abs() - hx;
    let qy = (py - cy).abs() - hy;
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

fn unpack(v: u32) -> (f32, f32, f32) {
    (((v >> 16) & 255) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32)
}

impl<'a> Canvas<'a> {
    fn blend(&mut self, x: i32, y: i32, c: (u8, u8, u8), a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) as usize;
        let (dr, dg, db) = unpack(self.buf[i]);
        let a = a.min(1.0);
        let m = |d: f32, s: u8| (d + (s as f32 - d) * a).round().clamp(0.0, 255.0) as u32;
        self.buf[i] = m(dr, c.0) << 16 | m(dg, c.1) << 8 | m(db, c.2);
    }

    fn fill(&mut self, c: (u8, u8, u8)) {
        let v = (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32;
        for p in self.buf.iter_mut() {
            *p = v;
        }
    }

    fn bounds(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (i32, i32, i32, i32) {
        (
            (x0.floor() as i32 - 1).max(0),
            (y0.floor() as i32 - 1).max(0),
            (x1.ceil() as i32 + 1).min(self.w - 1),
            (y1.ceil() as i32 + 1).min(self.h - 1),
        )
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, c: (u8, u8, u8), alpha: f32) {
        let (bx0, by0, bx1, by1) = self.bounds(cx - r, cy - r, cx + r, cy + r);
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt() - r;
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    /// Soft glow: fades out smoothly from the centre to `r`.
    fn halo(&mut self, cx: f32, cy: f32, r: f32, c: (u8, u8, u8), alpha: f32) {
        let (bx0, by0, bx1, by1) = self.bounds(cx - r, cy - r, cx + r, cy + r);
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let t = 1.0 - (dx * dx + dy * dy).sqrt() / r;
                if t > 0.0 {
                    self.blend(x, y, c, alpha * t * t);
                }
            }
        }
    }

    fn round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: (u8, u8, u8), alpha: f32) {
        let (bx0, by0, bx1, by1) = self.bounds(x0, y0, x1, y1);
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let d = rr_sdf(x as f32 + 0.5, y as f32 + 0.5, x0, y0, x1, y1, r);
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    /// Final pass: cut the window to a smooth rounded shape, add a 1 px border and convert to
    /// the premultiplied-alpha format Windows expects. Alpha depends only on the shape, so the
    /// text and dot drawn earlier stay fully opaque.
    fn finish(&mut self, radius: f32, border: (u8, u8, u8), border_a: f32, opacity: f32) {
        let (w, h) = (self.w, self.h);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let d = rr_sdf(x as f32 + 0.5, y as f32 + 0.5, 0.0, 0.0, w as f32, h as f32, radius);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                let a = cov * opacity;
                if a <= 0.0 {
                    self.buf[i] = 0;
                    continue;
                }
                let (mut r, mut g, mut b) = unpack(self.buf[i]);
                let bw = (1.5 + d).clamp(0.0, 1.0) * border_a;
                r += (border.0 as f32 - r) * bw;
                g += (border.1 as f32 - g) * bw;
                b += (border.2 as f32 - b) * bw;
                let ai = (a * 255.0).round() as u32;
                let pr = (r * a).round().clamp(0.0, 255.0) as u32;
                let pg = (g * a).round().clamp(0.0, 255.0) as u32;
                let pb = (b * a).round().clamp(0.0, 255.0) as u32;
                self.buf[i] = ai << 24 | pr << 16 | pg << 8 | pb;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Text (GDI, grey-scale anti-aliased) and the frame renderer
// ---------------------------------------------------------------------------
unsafe fn measure(hdc: isize, text: &str) -> i32 {
    let w = win::wide(text);
    let mut rc = win::RECT { left: 0, top: 0, right: 0, bottom: 0 };
    DrawTextW(hdc, w.as_ptr(), -1, &mut rc, 0x0400 | 0x0020 | 0x0100); // CALCRECT | SINGLELINE | NOCLIP
    rc.right - rc.left
}

unsafe fn draw_text(hdc: isize, text: &str, left: i32, right: i32, bottom: i32, color: u32, flags: u32) {
    SetTextColor(hdc, color);
    let w = win::wide(text);
    let mut rc = win::RECT { left, top: 0, right, bottom };
    DrawTextW(hdc, w.as_ptr(), -1, &mut rc, flags);
}

unsafe fn render(hwnd: isize) {
    let sc = scale();
    let w = (BASE_W * sc).round() as i32;
    let h = (BASE_H * sc).round() as i32;
    let p = ui::pal();

    let (clients, afk_on, next, interval) = match STATE.get() {
        Some(sh) => {
            let g = engine::lock(sh);
            (
                g.clients.len(),
                g.data.settings.anti_afk,
                g.afk_next,
                (g.data.settings.afk_interval_min.max(1) * 60) as f32,
            )
        }
        None => (0, false, None, 600.0),
    };

    let screen = GetDC(0);
    if screen == 0 {
        return;
    }
    let mem = CreateCompatibleDC(screen);
    let bi = BitmapInfoHeader {
        size: std::mem::size_of::<BitmapInfoHeader>() as u32,
        width: w,
        height: -h,
        planes: 1,
        bit_count: 32,
        compression: 0,
        size_image: 0,
        x_ppm: 0,
        y_ppm: 0,
        clr_used: 0,
        clr_important: 0,
    };
    let mut bits: *mut u8 = std::ptr::null_mut();
    let bmp = CreateDIBSection(screen, &bi, 0, &mut bits, 0, 0);
    if bmp == 0 || bits.is_null() {
        DeleteDC(mem);
        ReleaseDC(0, screen);
        return;
    }
    let old_bmp = SelectObject(mem, bmp);
    let count = (w * h) as usize;

    // --- layout (everything scaled by the DPI factor) ---
    // None = no timer, Some(None) = due and waiting for a quiet moment, Some(Some(s)) = s seconds left
    let remaining: Option<Option<u64>> = match (afk_on, next) {
        (true, Some(t)) => {
            let now = Instant::now();
            if now >= t {
                Some(None)
            } else {
                Some(Some(t.saturating_duration_since(now).as_secs()))
            }
        }
        _ => None,
    };
    let show_bar = remaining.is_some();
    let cy = if show_bar { (h as f32 - 11.0 * sc) / 2.0 } else { h as f32 / 2.0 };
    let text_bottom = (cy * 2.0).round() as i32;
    let dot_cx = 22.0 * sc;
    let (good, bad) = (c3(p.good), c3(p.bad));
    let dot_col = if clients > 0 { good } else { bad };

    // --- phase 1: background, status dot, progress bar (anti-aliased) ---
    {
        let buf = std::slice::from_raw_parts_mut(bits as *mut u32, count);
        let mut cv = Canvas { buf, w, h };
        cv.fill(c3(p.sidebar));
        cv.halo(dot_cx, cy, 11.0 * sc, dot_col, 0.35);
        cv.circle(dot_cx, cy, 4.5 * sc, dot_col, 1.0);
        if let Some(rem) = remaining {
            let secs = rem.unwrap_or(0); // waiting: empty bar
            let x0 = 16.0 * sc;
            let x1 = w as f32 - 16.0 * sc;
            let y0 = h as f32 - 10.0 * sc;
            let y1 = y0 + 3.0 * sc;
            let r = (y1 - y0) / 2.0;
            cv.round_rect(x0, y0, x1, y1, r, c3(p.hover), 1.0);
            let frac = (secs as f32 / interval).clamp(0.0, 1.0);
            let fx = x0 + (x1 - x0) * frac;
            if fx - x0 > 2.0 * r {
                cv.round_rect(x0, y0, fx, y1, r, c3(p.accent), 1.0);
            } else if frac > 0.0 {
                cv.round_rect(x0, y0, x0 + 2.0 * r, y1, r, c3(p.accent), 1.0);
            }
        }
    }

    // --- phase 2: text through GDI (grey-scale anti-aliasing so it composites cleanly) ---
    let face = win::wide("Segoe UI");
    let font = CreateFontW(-((15.0 * sc).round() as i32), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr());
    let old_font = SelectObject(mem, font);
    SetBkMode(mem, 1); // TRANSPARENT

    const LEFT: u32 = 0x0004 | 0x0020 | 0x0100; // DT_VCENTER | DT_SINGLELINE | DT_NOCLIP
    const RIGHT: u32 = 0x0002 | 0x0004 | 0x0020 | 0x0100;
    draw_text(mem, "RoAFK", (38.0 * sc).round() as i32, (110.0 * sc).round() as i32, text_bottom, rgb(c3(p.muted)), LEFT);

    let plural = if clients == 1 { "" } else { "s" };
    let clients_txt = format!("{clients} client{plural}");
    let mut right = w - (18.0 * sc).round() as i32;
    let mut sep: Option<f32> = None;
    if let Some(rem) = remaining {
        let afk_txt = match rem {
            Some(secs) => format!("AFK {:02}:{:02}", secs / 60, secs % 60),
            None => "AFK waiting".to_string(),
        };
        let aw = measure(mem, &afk_txt);
        draw_text(mem, &afk_txt, right - aw - 4, right, text_bottom, rgb(c3(p.accent)), RIGHT);
        right -= aw;
        let sx = right as f32 - 9.0 * sc;
        sep = Some(sx);
        right = (sx - 9.0 * sc).round() as i32;
    }
    draw_text(mem, &clients_txt, (110.0 * sc).round() as i32, right, text_bottom, rgb(c3(p.txt)), RIGHT);

    SelectObject(mem, old_font);
    DeleteObject(font);
    GdiFlush();

    // --- phase 3: separator dot, rounded cut-out + border, premultiply ---
    {
        let buf = std::slice::from_raw_parts_mut(bits as *mut u32, count);
        let mut cv = Canvas { buf, w, h };
        if let Some(sx) = sep {
            cv.circle(sx, cy, 1.7 * sc, c3(p.faint), 1.0);
        }
        cv.finish(14.0 * sc, c3(p.selected), 0.9, 0.94);
    }

    let src = Pt { x: 0, y: 0 };
    let size = Sz { cx: w, cy: h };
    let blend = Blend { op: 0, flags: 0, alpha: 255, format: 1 }; // AC_SRC_OVER, AC_SRC_ALPHA
    UpdateLayeredWindow(hwnd, screen, std::ptr::null(), &size, mem, &src, 0, &blend, 0x2); // ULW_ALPHA

    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(0, screen);
}

unsafe extern "system" fn overlay_proc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        0x0014 => 1, // WM_ERASEBKGND
        0x0113 => {
            // WM_TIMER: redraw, and stay above borderless-fullscreen games while visible
            if win::IsWindowVisible(hwnd) != 0 {
                win::SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x0013);
            }
            render(hwnd);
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
        let sc = dpi_scale();
        SCALE.store(sc.to_bits(), Ordering::Relaxed);
        let w = (BASE_W * sc).round() as i32;
        let h = (BASE_H * sc).round() as i32;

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
        let x = GetSystemMetrics(0) - w - (24.0 * sc).round() as i32;
        let hwnd = CreateWindowExW(
            ex_style,
            class.as_ptr(),
            title.as_ptr(),
            0x8000_0000, // WS_POPUP
            x,
            (24.0 * sc).round() as i32,
            w,
            h,
            0,
            0,
            inst,
            std::ptr::null(),
        );
        if hwnd == 0 {
            return;
        }
        render(hwnd); // a per-pixel-alpha window shows nothing until its first update
        SetTimer(hwnd, 1, 250, 0);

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
