//! The egui interface: a top tab bar with Accounts / Launch / Instances / Anti-AFK / Fine-tune / Settings.
//!
//! Look: deep ink surfaces, one accent colour (pick it in Settings), toggle switches,
//! tinted status badges, a countdown ring on the Anti-AFK page.
use crate::engine::{self, Arrange, Client, Shared};
use crate::roblox::{self, Server};
use crate::store::{data_dir, AccStatus, Account, Settings};
use crate::update;
use crate::win;
use eframe::egui::{
    self, load::SizedTexture, Align, Align2, Color32, CursorIcon, FontId, Layout, Margin, Pos2, Rect, RichText,
    Rounding, Sense, Shape, Stroke, TextureHandle, TextureOptions, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};
use tray_icon::TrayIcon;

// ---------------------------------------------------------------------------
// Theme: dark + light surfaces, plus a user-selectable accent colour
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,       // window background
    pub sidebar: Color32,  // title bar and status bar
    pub card: Color32,     // cards
    pub card2: Color32,    // fields, idle buttons, tracks
    pub hover: Color32,
    pub selected: Color32,
    pub hairline: Color32, // borders and dividers
    pub txt: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub good: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub accent: Color32,     // filled in by pal() from the chosen accent
    pub accent_txt: Color32, // text drawn on top of the accent colour
}

static DARK: Pal = Pal {
    bg: Color32::from_rgb(0x0B, 0x0D, 0x13),
    sidebar: Color32::from_rgb(0x0F, 0x12, 0x19),
    card: Color32::from_rgb(0x13, 0x17, 0x22),
    card2: Color32::from_rgb(0x1A, 0x1F, 0x2C),
    hover: Color32::from_rgb(0x22, 0x28, 0x38),
    selected: Color32::from_rgb(0x2B, 0x32, 0x45),
    hairline: Color32::from_rgb(0x23, 0x29, 0x38),
    txt: Color32::from_rgb(0xEE, 0xF0, 0xF6),
    muted: Color32::from_rgb(0xA3, 0xAA, 0xBB),
    faint: Color32::from_rgb(0x7D, 0x85, 0x99),
    good: Color32::from_rgb(0x34, 0xD3, 0x99),
    bad: Color32::from_rgb(0xFB, 0x71, 0x85),
    warn: Color32::from_rgb(0xFB, 0xBF, 0x24),
    accent: Color32::from_rgb(0x8B, 0x7C, 0xFF),
    accent_txt: Color32::from_rgb(0x0B, 0x0D, 0x13),
};

static LIGHT_PAL: Pal = Pal {
    bg: Color32::from_rgb(0xF3, 0xF4, 0xF8),
    sidebar: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    card2: Color32::from_rgb(0xEE, 0xF0, 0xF5),
    hover: Color32::from_rgb(0xE4, 0xE7, 0xEE),
    selected: Color32::from_rgb(0xD8, 0xDC, 0xE6),
    hairline: Color32::from_rgb(0xE2, 0xE5, 0xEC),
    txt: Color32::from_rgb(0x12, 0x14, 0x1A),
    muted: Color32::from_rgb(0x50, 0x58, 0x69),
    faint: Color32::from_rgb(0x7A, 0x82, 0x94),
    good: Color32::from_rgb(0x05, 0x96, 0x69),
    bad: Color32::from_rgb(0xE1, 0x1D, 0x48),
    warn: Color32::from_rgb(0xD9, 0x77, 0x06),
    accent: Color32::from_rgb(0x5B, 0x47, 0xE0),
    accent_txt: Color32::WHITE,
};

/// (name, dark-mode rgb, light-mode rgb). Settings.theme stores the index.
const ACCENTS: [(&str, [u8; 3], [u8; 3]); 5] = [
    ("Violet", [139, 124, 255], [91, 71, 224]),
    ("Cyan", [45, 212, 232], [8, 145, 178]),
    ("Emerald", [52, 211, 153], [5, 150, 105]),
    ("Amber", [251, 191, 36], [217, 119, 6]),
    ("Rose", [251, 113, 133], [225, 29, 72]),
];

static LIGHT: AtomicBool = AtomicBool::new(false);
static ACCENT: AtomicU8 = AtomicU8::new(0);
/// Glow strength around primary buttons in percent (from Settings).
static GLOW: AtomicU8 = AtomicU8::new(60);

fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub fn pal() -> Pal {
    let light = is_light();
    let mut p = if light { LIGHT_PAL } else { DARK };
    let idx = ACCENT.load(Ordering::Relaxed) as usize % ACCENTS.len();
    let c = if light { ACCENTS[idx].2 } else { ACCENTS[idx].1 };
    p.accent = Color32::from_rgb(c[0], c[1], c[2]);
    p.accent_txt = if light { Color32::WHITE } else { Color32::from_rgb(0x0B, 0x0D, 0x13) };
    p
}

pub fn visuals(light: bool, accent: u8) -> egui::Visuals {
    LIGHT.store(light, Ordering::Relaxed);
    ACCENT.store(accent, Ordering::Relaxed);
    let p = pal();
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_rounding = Rounding::same(14.0);
    v.window_stroke = Stroke::new(1.0_f32, p.hairline);
    v.override_text_color = Some(p.txt);
    v.extreme_bg_color = p.card2;
    v.faint_bg_color = p.card2;
    v.hyperlink_color = p.accent;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.hairline);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.rounding = Rounding::same(9.0);
    }
    v.widgets.inactive.bg_fill = p.card2;
    v.widgets.inactive.weak_bg_fill = p.card2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.hairline);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, mix(p.hairline, p.accent, 0.5));
    v.widgets.active.bg_fill = p.selected;
    v.widgets.active.weak_bg_fill = p.selected;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.selection.bg_fill = alpha(p.accent, 80);
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v
}

/// Recolour the logo: the green square takes the accent colour (keeping its shading and
/// anti-aliased edges), while the dark glyph, which has no saturation, is left untouched.
fn tint_logo(src: &[u8], accent: Color32) -> Vec<u8> {
    const SRC_V: f32 = 220.0; // brightest channel of the original green (61, 220, 132)
    let (ar, ag, ab) = (accent.r() as f32, accent.g() as f32, accent.b() as f32);
    let mut out = src.to_vec();
    for px in out.chunks_exact_mut(4) {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let t = ((sat - 0.1) / 0.3).clamp(0.0, 1.0);
        let k = mx / SRC_V;
        px[0] = (r + (ar * k - r) * t).clamp(0.0, 255.0) as u8;
        px[1] = (g + (ag * k - g) * t).clamp(0.0, 255.0) as u8;
        px[2] = (b + (ab * k - b) * t).clamp(0.0, 255.0) as u8;
    }
    out
}

fn alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Soft coloured glow behind a button: a real blurred shadow, so it is smooth (no banding).
/// `strength` is the base amount; the Settings slider scales it.
fn glow(painter: &egui::Painter, rect: Rect, radius: f32, color: Color32, strength: f32) {
    let soften = if is_light() { 0.55 } else { 1.0 };
    let k = (strength * soften * GLOW.load(Ordering::Relaxed) as f32 / 100.0).clamp(0.0, 1.5);
    if k < 0.02 {
        return;
    }
    let [r, g, b, _] = color.to_array();
    let shadow = egui::epaint::Shadow {
        offset: Vec2::ZERO,
        blur: 6.0 + 6.0 * k,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(r, g, b, (k * 80.0).clamp(0.0, 255.0) as u8),
    };
    painter.add(shadow.as_shape(rect, Rounding::same(radius)));
}

// ---------------------------------------------------------------------------
// Pages, snapshot, app state
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Accounts,
    Launch,
    Instances,
    AntiAfk,
    Tune,
    Settings,
}

impl Page {
    const ALL: [Page; 6] = [Page::Accounts, Page::Launch, Page::Instances, Page::AntiAfk, Page::Tune, Page::Settings];
    fn label(self) -> &'static str {
        match self {
            Page::Accounts => "Accounts",
            Page::Launch => "Launch",
            Page::Instances => "Instances",
            Page::AntiAfk => "Anti-AFK",
            Page::Tune => "Fine-tune",
            Page::Settings => "Settings",
        }
    }
    fn index(self) -> u8 {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0) as u8
    }
    fn from_index(i: u8) -> Page {
        Page::ALL.get(i as usize).copied().unwrap_or(Page::Accounts)
    }
}

/// A copy of the shared state, taken once per frame so we never hold the lock while drawing.
struct Snap {
    accounts: Vec<Account>,
    clients: Vec<Client>,
    settings: Settings,
    batch: Vec<(String, String)>,
    launching: bool,
    log: Vec<String>,
    notice: String,
    afk_next: Option<Instant>,
    servers: Vec<Server>,
    server_msg: String,
    place_names: HashMap<u64, String>,
    login_active: bool,
    login_code: String,
    login_status: String,
}

/// Result of the background update check.
#[derive(Default)]
struct UpdateState {
    info: Option<update::Update>,
    status: String,
    busy: bool,
    /// An install (download, verify, swap) is running.
    applying: bool,
    progress: String,
    error: String,
    /// Set once the new exe is in place: the UI thread starts it and quits.
    restart: Option<std::path::PathBuf>,
}

fn lock_update(m: &Mutex<UpdateState>) -> MutexGuard<'_, UpdateState> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A registered DWM live thumbnail for one client window.
struct Thumb {
    handle: isize,
    aspect: f32,
}

pub struct App {
    sh: Shared,
    page: Page,
    add_open: bool,
    cookie_input: String,
    alias_input: String,
    search: String,
    selected: HashSet<String>,
    target_input: String,
    job_input: String,
    confirm_remove: Option<String>,
    kill_hold: Option<Instant>,
    kill_fired: bool,
    /// (light mode, accent index) the egui visuals were last built for.
    last_look: Option<(bool, u8)>,
    page_since: Instant,
    update: Arc<Mutex<UpdateState>>,
    last_update_check: Option<Instant>,
    force_update_check: bool,
    update_dismissed: bool,
    link_open: Option<u32>,
    logo: TextureHandle,
    /// Original logo pixels (straight RGBA) so it can be re-tinted when the accent changes.
    logo_src: Vec<u8>,
    logo_dim: [usize; 2],
    avatars: HashMap<u64, TextureHandle>,
    thumbs: HashMap<u32, Thumb>,
    /// (pid, window, preview rect, visible clip rect) collected while drawing this frame.
    thumb_rects: Vec<(u32, isize, Rect, Rect)>,
    _tray: TrayIcon,
}

impl App {
    pub fn new(sh: Shared, tray: TrayIcon, logo: TextureHandle) -> App {
        // Restore the previous session: last page, ticked accounts and the server you picked.
        let (target, job, page, selected) = {
            let g = engine::lock(&sh);
            let known: HashSet<&String> = g.data.accounts.iter().map(|a| &a.id).collect();
            let sel: HashSet<String> =
                g.data.settings.selected.iter().filter(|id| known.contains(id)).cloned().collect();
            (
                g.data.settings.last_target.clone(),
                g.data.settings.last_job.clone(),
                Page::from_index(g.data.settings.last_page),
                sel,
            )
        };
        let (logo_src, logo_dim) = match image::load_from_memory(include_bytes!("../assets/icon.png")) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let dim = [rgba.width() as usize, rgba.height() as usize];
                (rgba.into_raw(), dim)
            }
            Err(_) => (Vec::new(), [0, 0]),
        };
        App {
            sh,
            page,
            add_open: false,
            cookie_input: String::new(),
            alias_input: String::new(),
            search: String::new(),
            selected,
            target_input: target,
            job_input: job,
            confirm_remove: None,
            kill_hold: None,
            kill_fired: false,
            last_look: None,
            page_since: Instant::now() - Duration::from_secs(5), // no animation on first draw
            update: Arc::new(Mutex::new(UpdateState::default())),
            last_update_check: None,
            force_update_check: false,
            update_dismissed: false,
            link_open: None,
            logo,
            logo_src,
            logo_dim,
            avatars: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_rects: Vec::new(),
            _tray: tray,
        }
    }
}

// ---------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------
fn card_ex(ui: &mut egui::Ui, fill: Color32, stroke: Stroke, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::same(18.0))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.set_width(w);
            add(ui);
        });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let p = pal();
    card_ex(ui, p.card, Stroke::new(1.0_f32, p.hairline), add);
}

fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.fonts(|f| f.layout_no_wrap(text.to_string(), FontId::proportional(size), Color32::WHITE).size().x)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

fn draw_button(ui: &mut egui::Ui, text: &str, size: Vec2, kind: Kind, font: f32, radius: f32) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let down = resp.is_pointer_button_down_on();
    let hov = resp.hovered();
    let (fill, border, txt) = match kind {
        Kind::Primary => {
            let f = if down {
                mix(p.accent, Color32::BLACK, 0.18)
            } else if hov {
                mix(p.accent, Color32::WHITE, 0.16)
            } else {
                p.accent
            };
            (f, None, p.accent_txt)
        }
        Kind::Secondary => {
            let f = if down {
                p.selected
            } else if hov {
                p.hover
            } else {
                p.card2
            };
            let b = if hov { mix(p.hairline, p.accent, 0.5) } else { p.hairline };
            (f, Some(b), p.txt)
        }
        Kind::Danger => {
            let f = if hov { alpha(p.bad, 48) } else { alpha(p.bad, 26) };
            (f, Some(alpha(p.bad, 100)), p.bad)
        }
        Kind::Ghost => {
            let f = if down {
                p.selected
            } else if hov {
                p.hover
            } else {
                Color32::TRANSPARENT
            };
            (f, None, if hov { p.txt } else { p.muted })
        }
    };
    if kind == Kind::Primary {
        glow(ui.painter(), rect, radius, p.accent, if hov { 1.1 } else { 0.65 });
    }
    let rounding = Rounding::same(radius);
    ui.painter().rect_filled(rect, rounding, fill);
    if let Some(b) = border {
        ui.painter().rect_stroke(rect, rounding, Stroke::new(1.0_f32, b));
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(font), txt);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Button sized to its label (18 px padding each side) so text never wraps or touches the edge.
fn button_kind(ui: &mut egui::Ui, text: &str, kind: Kind) -> egui::Response {
    let w = text_width(ui, text, 13.0) + 36.0;
    draw_button(ui, text, Vec2::new(w, 34.0), kind, 13.0, 10.0)
}

fn button(ui: &mut egui::Ui, text: &str, primary: bool) -> egui::Response {
    button_kind(ui, text, if primary { Kind::Primary } else { Kind::Secondary })
}

fn small_button(ui: &mut egui::Ui, w: f32, text: &str) -> egui::Response {
    draw_button(ui, text, Vec2::new(w, 28.0), Kind::Secondary, 12.5, 8.0)
}

/// Page title: a small accent eyebrow, a big title and an optional subtitle.
fn header(ui: &mut egui::Ui, eyebrow: &str, title: &str, sub: &str) {
    let p = pal();
    ui.label(RichText::new(eyebrow.to_uppercase()).size(11.0).color(p.accent).strong());
    ui.label(RichText::new(title).size(30.0).color(p.txt).strong());
    if !sub.is_empty() {
        ui.label(RichText::new(sub).size(13.5).color(p.muted));
    }
    ui.add_space(16.0);
}

/// Card heading with a small accent tick in front.
fn heading(ui: &mut egui::Ui, text: &str) {
    let p = pal();
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(4.0, 16.0), Sense::hover());
        ui.painter().rect_filled(rect, Rounding::same(2.0), p.accent);
        ui.label(RichText::new(text).size(15.0).color(p.txt).strong());
    });
    ui.add_space(2.0);
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(pal().muted));
}

fn section_gap(ui: &mut egui::Ui) {
    ui.add_space(14.0);
}

fn divider(ui: &mut egui::Ui) {
    ui.add_space(10.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(0.0), pal().hairline);
    ui.add_space(10.0);
}

/// Custom checkbox (accent fill + tick) used for account selection.
fn check(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *value, 0.12);
    let b = rect.shrink(1.0);
    let edge = mix(if resp.hovered() { p.faint } else { p.selected }, p.accent, t);
    ui.painter().rect_filled(b, Rounding::same(6.0), mix(p.card2, p.accent, t));
    ui.painter().rect_stroke(b, Rounding::same(6.0), Stroke::new(1.2_f32, edge));
    if t > 0.05 {
        let c = b.center();
        let col = alpha(p.accent_txt, (t * 255.0) as u8);
        ui.painter().add(Shape::line(
            vec![
                Pos2::new(c.x - 4.2, c.y + 0.3),
                Pos2::new(c.x - 1.3, c.y + 3.3),
                Pos2::new(c.x + 4.4, c.y - 3.4),
            ],
            Stroke::new(2.0_f32, col),
        ));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// iOS-style toggle switch.
fn switch(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *value, 0.14);
    let track = mix(p.selected, p.accent, t);
    ui.painter().rect_filled(rect, Rounding::same(11.0), track);
    let off_knob = if is_light() { Color32::WHITE } else { p.muted };
    let knob = mix(off_knob, p.accent_txt, t);
    let x0 = rect.left() + 11.0;
    let x1 = rect.right() - 11.0;
    ui.painter().circle_filled(Pos2::new(x0 + (x1 - x0) * t, rect.center().y), 8.0, knob);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A settings row: title and description on the left, a switch on the right.
fn toggle_row(ui: &mut egui::Ui, value: &mut bool, title: &str, desc: &str) {
    let p = pal();
    let total = ui.available_width();
    let left_w = (total - 40.0 - 16.0).max(120.0);
    let inner = ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.set_width(left_w);
        ui.label(RichText::new(title).size(13.5).color(p.txt));
        if !desc.is_empty() {
            ui.label(RichText::new(desc).size(12.0).color(p.muted));
        }
    });
    let r = inner.response.rect;
    let sw = Rect::from_center_size(Pos2::new(r.left() + total - 20.0, r.center().y), Vec2::new(40.0, 22.0));
    ui.put(sw, |ui: &mut egui::Ui| switch(ui, value));
}

/// A settings row with any control (drag value, slider...) on the right.
fn row_ctl(
    ui: &mut egui::Ui,
    title: &str,
    desc: &str,
    ctl_w: f32,
    ctl: impl FnOnce(&mut egui::Ui) -> egui::Response,
) {
    let p = pal();
    let total = ui.available_width();
    let left_w = (total - ctl_w - 16.0).max(120.0);
    let inner = ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
        ui.set_width(left_w);
        ui.label(RichText::new(title).size(13.5).color(p.txt));
        if !desc.is_empty() {
            ui.label(RichText::new(desc).size(12.0).color(p.muted));
        }
    });
    let r = inner.response.rect;
    let area = Rect::from_center_size(Pos2::new(r.left() + total - ctl_w / 2.0, r.center().y), Vec2::new(ctl_w, 30.0));
    ui.put(area, ctl);
}

/// Pill-style option picker.
fn segmented<T: Copy + PartialEq>(ui: &mut egui::Ui, value: &mut T, opts: &[(&str, T)]) {
    let p = pal();
    egui::Frame::none()
        .fill(p.card2)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .rounding(Rounding::same(11.0))
        .inner_margin(Margin::same(3.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for (label, v) in opts {
                    let sel = *value == *v;
                    let bw = text_width(ui, label, 12.5) + 30.0;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(bw, 28.0), Sense::click());
                    let t = ui.ctx().animate_bool_with_time(resp.id, sel, 0.12);
                    let base = if resp.hovered() { p.hover } else { Color32::TRANSPARENT };
                    let fill = if t > 0.01 { mix(p.card2, p.accent, t) } else { base };
                    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
                    let col = mix(if resp.hovered() { p.txt } else { p.muted }, p.accent_txt, t);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, *label, FontId::proportional(12.5), col);
                    if resp.clicked() {
                        *value = *v;
                    }
                    let _ = resp.on_hover_cursor(CursorIcon::PointingHand);
                }
            });
        });
}

/// Circular avatar. `ring` draws a coloured status ring around it.
fn avatar(ui: &mut egui::Ui, tex: Option<&TextureHandle>, name: &str, size: f32, ring: Option<Color32>) {
    let p = pal();
    let rect = if let Some(t) = tex {
        ui.add(egui::Image::from_texture(SizedTexture::new(t.id(), Vec2::splat(size))).rounding(Rounding::same(size / 2.0)))
            .rect
    } else {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        ui.painter().circle_filled(rect.center(), size / 2.0, p.card2);
        let ch = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string());
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, ch, FontId::proportional(size * 0.45), p.txt);
        rect
    };
    if let Some(c) = ring {
        ui.painter().circle_stroke(rect.center(), size / 2.0 + 3.0, Stroke::new(2.0_f32, c));
    }
}

/// Tinted status badge: coloured dot + text on a soft background of the same colour.
fn badge(ui: &mut egui::Ui, col: Color32, text: &str) {
    egui::Frame::none()
        .fill(alpha(col, 30))
        .rounding(Rounding::same(20.0))
        .inner_margin(Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.0, col);
                ui.label(RichText::new(text).size(12.0).color(col));
            });
        });
}

/// Outlined status chip used in the bottom bar.
fn chip(ui: &mut egui::Ui, dot: Color32, text: &str) {
    let p = pal();
    egui::Frame::none()
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .rounding(Rounding::same(14.0))
        .inner_margin(Margin::symmetric(10.0, 3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.5, dot);
                ui.label(RichText::new(text).size(12.0).color(p.muted));
            });
        });
}

/// A small summary tile (label above, big value below).
fn stat_tile(ui: &mut egui::Ui, w: f32, label: &str, value: &str, highlight: bool) {
    let p = pal();
    egui::Frame::none()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.hairline))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::symmetric(14.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(w - 30.0); // 14 px margin + 1 px outline on each side
            ui.label(RichText::new(label.to_uppercase()).size(10.5).color(p.faint).strong());
            ui.label(RichText::new(value).size(20.0).color(if highlight { p.accent } else { p.txt }).strong());
        });
}

/// Countdown ring for the Anti-AFK page.
fn ring(ui: &mut egui::Ui, rect: Rect, frac: f32, on: bool, big: &str, small: &str) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let p = pal();
    let c = rect.center();
    let r = rect.width() / 2.0 - 8.0;
    let painter = ui.painter();
    painter.circle_stroke(c, r, Stroke::new(9.0_f32, p.hover));
    if on && frac > 0.002 {
        let n = ((frac * 90.0) as usize).max(2);
        let sweep = frac * TAU;
        let mut pts: Vec<Pos2> = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let a = -FRAC_PI_2 + sweep * i as f32 / n as f32;
            pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
        }
        let first = pts[0];
        let last = pts[pts.len() - 1];
        painter.add(Shape::line(pts, Stroke::new(9.0_f32, p.accent)));
        painter.circle_filled(first, 4.5, p.accent);
        painter.circle_filled(last, 4.5, p.accent);
    }
    painter.text(
        Pos2::new(c.x, c.y - 6.0),
        Align2::CENTER_CENTER,
        big,
        FontId::proportional(28.0),
        if on { p.txt } else { p.muted },
    );
    painter.text(Pos2::new(c.x, c.y + 18.0), Align2::CENTER_CENTER, small, FontId::proportional(11.5), p.faint);
}

/// Accent colour swatches.
fn accent_picker(ui: &mut egui::Ui, theme: &mut u8) {
    let p = pal();
    let light = is_light();
    let cur = *theme as usize % ACCENTS.len();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for (i, (name, d, l)) in ACCENTS.iter().enumerate() {
            let c = if light { *l } else { *d };
            let col = Color32::from_rgb(c[0], c[1], c[2]);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
            let radius = if resp.hovered() { 11.5 } else { 10.5 };
            ui.painter().circle_filled(rect.center(), radius, col);
            if i == cur {
                ui.painter().circle_stroke(rect.center(), 14.0, Stroke::new(2.0_f32, p.txt));
            }
            if resp.clicked() {
                *theme = i as u8;
            }
            let _ = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(*name);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum WinBtn {
    Min,
    Max,
    Restore,
    Close,
}

fn window_button(ui: &mut egui::Ui, kind: WinBtn) -> egui::Response {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(46.0, 52.0), Sense::click());
    let close = kind == WinBtn::Close;
    if resp.hovered() {
        let fill = if close { Color32::from_rgb(0xC4, 0x2B, 0x1C) } else { p.hover };
        ui.painter().rect_filled(rect, Rounding::same(0.0), fill);
    }
    let col = if close && resp.hovered() { Color32::WHITE } else { p.txt };
    let st = Stroke::new(1.2_f32, col);
    let c = rect.center();
    let painter = ui.painter();
    match kind {
        WinBtn::Min => {
            painter.line_segment([c + Vec2::new(-5.0, 0.0), c + Vec2::new(5.0, 0.0)], st);
        }
        WinBtn::Max => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(10.0)), Rounding::same(0.0), st);
        }
        WinBtn::Restore => {
            painter.rect_stroke(Rect::from_center_size(c + Vec2::new(-1.0, 1.0), Vec2::splat(8.0)), Rounding::same(0.0), st);
            painter.line_segment([c + Vec2::new(-1.0, -4.0), c + Vec2::new(5.0, -4.0)], st);
            painter.line_segment([c + Vec2::new(5.0, -4.0), c + Vec2::new(5.0, 3.0)], st);
        }
        WinBtn::Close => {
            painter.line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], st);
            painter.line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(5.0, -5.0)], st);
        }
    }
    resp
}

fn fmt_uptime(s: u64) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn fmt_mem(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.0} MB", mb)
    }
}

/// One stats line: label on the left, a thin bar, the value on the right.
fn stat_row(ui: &mut egui::Ui, w: f32, label: &str, value: &str, frac: f32) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
    let painter = ui.painter();
    painter.text(Pos2::new(rect.left(), rect.center().y), Align2::LEFT_CENTER, label, FontId::proportional(12.0), p.muted);
    painter.text(Pos2::new(rect.right(), rect.center().y), Align2::RIGHT_CENTER, value, FontId::proportional(12.0), p.txt);
    let bar = Rect::from_min_max(
        Pos2::new(rect.left() + 54.0, rect.center().y - 2.0),
        Pos2::new(rect.right() - 56.0, rect.center().y + 2.0),
    );
    if bar.width() > 10.0 {
        painter.rect_filled(bar, Rounding::same(2.0), p.hover);
        let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac.clamp(0.0, 1.0), 4.0));
        painter.rect_filled(fill, Rounding::same(2.0), p.accent);
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let mut t: String = s.chars().take(max.saturating_sub(3)).collect();
        t.push_str("...");
        t
    } else {
        s.to_string()
    }
}

// ---------------------------------------------------------------------------
// Tab icons (drawn with shapes so we don't depend on any icon font)
// ---------------------------------------------------------------------------
fn draw_icon(painter: &egui::Painter, page: Page, rect: Rect, col: Color32) {
    let c = rect.center();
    let r = rect.width() / 2.0;
    let st = Stroke::new(1.7_f32, col);
    match page {
        Page::Accounts => {
            painter.circle_stroke(Pos2::new(c.x, c.y - r * 0.35), r * 0.38, st);
            let body = Rect::from_min_max(Pos2::new(c.x - r * 0.85, c.y + r * 0.2), Pos2::new(c.x + r * 0.85, c.y + r * 0.95));
            painter.rect_stroke(body, Rounding::same(r * 0.45), st);
        }
        Page::Launch => {
            painter.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - r * 0.5, c.y - r * 0.8),
                    Pos2::new(c.x - r * 0.5, c.y + r * 0.8),
                    Pos2::new(c.x + r * 0.8, c.y),
                ],
                col,
                Stroke::NONE,
            ));
        }
        Page::Instances => {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let cc = Pos2::new(c.x + dx * r * 0.5, c.y + dy * r * 0.5);
                painter.rect_stroke(Rect::from_center_size(cc, Vec2::splat(r * 0.8)), Rounding::same(2.0), st);
            }
        }
        Page::AntiAfk => {
            painter.circle_stroke(c, r * 0.9, st);
            painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.55)], st);
            painter.line_segment([c, Pos2::new(c.x + r * 0.42, c.y + r * 0.2)], st);
        }
        Page::Tune => {
            // gauge: a half ring with a needle
            let mut pts = Vec::new();
            for i in 0..=14 {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 14.0); // 180..360 deg (upper half)
                pts.push(Pos2::new(c.x + a.cos() * r * 0.95, c.y + r * 0.45 + a.sin() * r * 0.95));
            }
            painter.add(Shape::line(pts, st));
            painter.line_segment([Pos2::new(c.x, c.y + r * 0.45), Pos2::new(c.x + r * 0.5, c.y - r * 0.25)], st);
            painter.circle_filled(Pos2::new(c.x, c.y + r * 0.45), r * 0.16, col);
        }
        Page::Settings => {
            let knobs = [-0.3f32, 0.4, -0.1];
            for (i, k) in knobs.iter().enumerate() {
                let y = c.y + (i as f32 - 1.0) * r * 0.7;
                painter.line_segment([Pos2::new(c.x - r * 0.9, y), Pos2::new(c.x + r * 0.9, y)], st);
                painter.circle_filled(Pos2::new(c.x + k * r, y), r * 0.24, col);
            }
        }
    }
}

/// One tab in the title bar: icon + label, a soft accent pill when selected and an underline
/// that sits on the bar's bottom edge.
fn tab_item(ui: &mut egui::Ui, page: Page, selected: bool, compact: bool) -> egui::Response {
    let p = pal();
    let label_w = if compact { 0.0 } else { text_width(ui, page.label(), 13.5) };
    let w = if compact { 42.0 } else { 12.0 + 16.0 + 7.0 + label_w + 12.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let t = ui.ctx().animate_bool_with_time(egui::Id::new(("tab_sel", page.index())), selected, 0.16);
    let hov = resp.hovered();

    let bg = if t > 0.02 {
        alpha(p.accent, (t * 34.0) as u8)
    } else if hov {
        alpha(p.hover, 255)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, Rounding::same(10.0), bg);

    let base = if hov { p.txt } else { p.muted };
    let col = mix(base, p.accent, t);
    let ix = if compact { rect.center().x } else { rect.left() + 12.0 + 8.0 };
    draw_icon(ui.painter(), page, Rect::from_center_size(Pos2::new(ix, rect.center().y), Vec2::splat(16.0)), col);
    if !compact {
        ui.painter().text(
            Pos2::new(rect.left() + 12.0 + 16.0 + 7.0, rect.center().y),
            Align2::LEFT_CENTER,
            page.label(),
            FontId::proportional(13.5),
            col,
        );
    }
    if t > 0.02 {
        let half = (rect.width() - 20.0) / 2.0 * t;
        let y = rect.bottom() + 8.0;
        ui.painter().rect_filled(
            Rect::from_min_max(Pos2::new(rect.center().x - half, y - 1.0), Pos2::new(rect.center().x + half, y + 1.0)),
            Rounding::same(1.0),
            p.accent,
        );
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if compact {
        resp.on_hover_text(page.label())
    } else {
        resp
    }
}

// ---------------------------------------------------------------------------
// Frame loop
// ---------------------------------------------------------------------------
impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // ---- snapshot shared state + collect fresh avatars ----
        self.thumb_rects.clear();
        let (snap, new_avatars) = {
            let mut g = engine::lock(&self.sh);
            let avatars: Vec<(u64, (usize, usize, Vec<u8>))> = g.avatars_new.drain().collect();
            let snap = Snap {
                accounts: g.data.accounts.clone(),
                clients: g.clients.clone(),
                settings: g.data.settings.clone(),
                batch: g.batch.clone(),
                launching: g.launching,
                log: g.log.iter().take(3).cloned().collect(),
                notice: g.notice.clone(),
                afk_next: g.afk_next,
                servers: g.servers.clone(),
                server_msg: g.server_msg.clone(),
                place_names: g.place_names.clone(),
                login_active: g.login_active,
                login_code: g.login_code.clone(),
                login_status: g.login_status.clone(),
            };
            (snap, avatars)
        };

        // ---- theme (light/dark + accent colour) ----
        let light = snap.settings.light_mode;
        let accent = (snap.settings.theme as usize % ACCENTS.len()) as u8;
        if self.last_look != Some((light, accent)) {
            ctx.set_visuals(visuals(light, accent));
            self.last_look = Some((light, accent));
            if !self.logo_src.is_empty() {
                let px = tint_logo(&self.logo_src, pal().accent);
                let img = egui::ColorImage::from_rgba_unmultiplied(self.logo_dim, &px);
                self.logo = ctx.load_texture("logo_tint", img, TextureOptions::LINEAR);
            }
        }
        GLOW.store(snap.settings.glow.min(100), Ordering::Relaxed);
        let p = pal();
        self.restart_if_updated();
        self.poll_updates(ctx, snap.settings.check_updates);

        // ---- textures ----
        for (uid, (w, h, rgba)) in new_avatars {
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            self.avatars.insert(uid, ctx.load_texture(format!("av{uid}"), img, TextureOptions::LINEAR));
        }
        if ctx.input(|i| i.viewport().close_requested()) && snap.settings.hide_to_tray {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            win::hide_window(crate::WINDOW_TITLE);
            engine::log(&self.sh, "Hidden to tray (anti-AFK and auto-rejoin keep running)");
        }

        let mut st = snap.settings.clone();

        // ---- title bar with the tabs (RoAFK draws its own, so window and title bar are one surface) ----
        self.title_bar(ctx, &snap);

        // ---- status bar: recent activity on the left, state chips on the right ----
        egui::TopBottomPanel::bottom("log")
            .frame(
                egui::Frame::none()
                    .fill(p.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(22.0, 9.0)),
            )
            .show(ctx, |ui| {
                // hairline on the top edge
                let top = ui.max_rect().top() - 9.0 + 0.5;
                let (l, r) = (ui.max_rect().left() - 22.0, ui.max_rect().right() + 22.0);
                ui.painter().line_segment([Pos2::new(l, top), Pos2::new(r, top)], Stroke::new(1.0_f32, p.hairline));

                let total = ui.available_width();
                let chips_w = 372.0_f32.min(total * 0.5);
                let left_w = (total - chips_w - 12.0).max(120.0);
                let inner = ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.set_width(left_w);
                    if snap.log.is_empty() {
                        ui.label(RichText::new("Ready.").size(12.0).color(p.faint));
                    }
                    for l in &snap.log {
                        ui.label(RichText::new(clip(l, 90)).size(12.0).color(p.faint));
                    }
                });
                let rr = inner.response.rect;
                let area = Rect::from_min_max(
                    Pos2::new(rr.left() + total - chips_w, rr.top()),
                    Pos2::new(rr.left() + total, rr.top() + rr.height().max(24.0)),
                );
                ui.put(area, |ui: &mut egui::Ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let o = snap.settings.overlay;
                        chip(ui, if o { p.good } else { p.faint }, if o { "Overlay on" } else { "Overlay off" });
                        let a = snap.settings.anti_afk;
                        chip(ui, if a { p.good } else { p.faint }, if a { "Anti-AFK on" } else { "Anti-AFK off" });
                        let n = snap.clients.len();
                        chip(ui, if n > 0 { p.good } else { p.faint }, &format!("{n} running"));
                    })
                    .response
                });
            });

        // ---- page (short fade + slide-in when switching tabs) ----
        let t = (self.page_since.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
        let fade = 1.0 - (1.0 - t).powi(3); // ease-out
        if t < 1.0 {
            ctx.request_repaint();
        }
        // Content is centred with a maximum width on big windows; the scroll bar stays at the window edge.
        let side = ((ctx.screen_rect().width() - 1120.0) / 2.0).max(28.0);
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg).inner_margin(Margin::symmetric(0.0, 0.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_opacity(fade);
                    ui.add_space(22.0 + (1.0 - fade) * 14.0);
                    egui::Frame::none().inner_margin(Margin::symmetric(side, 0.0)).show(ui, |ui| {
                        let max_w = (ui.available_width() - 14.0).max(300.0);
                        ui.set_max_width(max_w);
                        self.update_banner(ui);
                        match self.page {
                            Page::Accounts => self.page_accounts(ui, &snap),
                            Page::Launch => self.page_launch(ui, &snap, &mut st),
                            Page::Instances => self.page_instances(ui, &snap, &mut st),
                            Page::AntiAfk => page_afk(ui, &snap, &mut st, &self.sh),
                            Page::Tune => page_tune(ui, &snap, &mut st),
                            Page::Settings => self.page_settings(ui, &snap, &mut st),
                        }
                        ui.add_space(24.0);
                    });
                });
            });

        // Live thumbnails float above the UI, so keep them hidden until the slide-in has finished.
        self.sync_thumbs(ctx, t >= 1.0);
        self.resize_handles(ctx);

        // ---- remember the session: ticked accounts and the current page ----
        {
            let known: HashSet<&String> = snap.accounts.iter().map(|a| &a.id).collect();
            let mut sel: Vec<String> = self.selected.iter().filter(|id| known.contains(id)).cloned().collect();
            sel.sort();
            if sel != st.selected {
                st.selected = sel;
            }
            if st.last_page != self.page.index() {
                st.last_page = self.page.index();
            }
        }

        if st != snap.settings {
            engine::apply_settings(&self.sh, st.clone());
        }

        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

// ---------------------------------------------------------------------------
// Update check (GitHub releases): background thread + banner
// ---------------------------------------------------------------------------
impl App {
    /// Starts a background check on launch, then every 6 hours, or when "Check now" was pressed.
    fn poll_updates(&mut self, ctx: &egui::Context, enabled: bool) {
        if !enabled && !self.force_update_check {
            return;
        }
        let due = self.last_update_check.map_or(true, |t| t.elapsed() > Duration::from_secs(6 * 3600));
        if !due && !self.force_update_check {
            return;
        }
        {
            let mut u = lock_update(&self.update);
            if u.busy {
                return;
            }
            u.busy = true;
            u.status = "Checking...".to_string();
        }
        self.force_update_check = false;
        self.last_update_check = Some(Instant::now());
        let shared = self.update.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = update::check();
            {
                let mut u = lock_update(&shared);
                u.busy = false;
                match result {
                    Ok(Some(up)) => {
                        u.status = format!("Version {} is available", up.version);
                        u.info = Some(up);
                    }
                    Ok(None) => {
                        u.info = None;
                        u.status = "You're up to date".to_string();
                    }
                    Err(e) => u.status = format!("Couldn't check for updates ({e})"),
                }
            }
            ctx.request_repaint();
        });
    }

    /// Download, verify and install the new version on a background thread.
    fn start_update(&mut self, ctx: &egui::Context, up: update::Update) {
        {
            let mut u = lock_update(&self.update);
            if u.applying {
                return;
            }
            u.applying = true;
            u.error.clear();
            u.progress = "Starting...".to_string();
        }
        let shared = self.update.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (s2, c2) = (shared.clone(), ctx.clone());
            let report = move |text: &str| {
                lock_update(&s2).progress = text.to_string();
                c2.request_repaint();
            };
            let result = update::apply(&up, &report);
            {
                let mut u = lock_update(&shared);
                u.applying = false;
                match result {
                    Ok(path) => {
                        u.progress = "Restarting...".to_string();
                        u.restart = Some(path);
                    }
                    Err(e) => {
                        u.progress.clear();
                        u.error = e;
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    /// Once an update is installed, start the new copy and quit this one.
    fn restart_if_updated(&mut self) {
        let path = lock_update(&self.update).restart.take();
        if let Some(path) = path {
            match std::process::Command::new(&path).arg("--updated").spawn() {
                Ok(_) => std::process::exit(0),
                Err(e) => {
                    lock_update(&self.update).error =
                        format!("Updated, but couldn't restart ({e}). Please reopen RoAFK.");
                }
            }
        }
    }

    /// Slim banner at the top of every page when a newer release exists.
    fn update_banner(&mut self, ui: &mut egui::Ui) {
        let (info, applying, progress, error) = {
            let u = lock_update(&self.update);
            (u.info.clone(), u.applying, u.progress.clone(), u.error.clone())
        };
        let Some(info) = info else { return };
        if self.update_dismissed && !applying {
            return;
        }
        let p = pal();
        let can_install = info.can_install();
        let ctx = ui.ctx().clone();
        let mut start = false;
        card_ex(ui, mix(p.card, p.accent, 0.08), Stroke::new(1.0_f32, alpha(p.accent, 140)), |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("Update available: v{}", info.version)).size(14.5).color(p.txt).strong());
                    if !error.is_empty() {
                        ui.label(RichText::new(format!("Couldn't update automatically: {error}")).size(12.0).color(p.bad));
                    } else if applying || !progress.is_empty() {
                        ui.label(RichText::new(progress.clone()).size(12.0).color(p.accent));
                    } else if can_install {
                        ui.label(
                            RichText::new(format!(
                                "You're on v{}. Update now downloads it, checks it and restarts RoAFK. Your accounts and settings are kept.",
                                update::current()
                            ))
                            .size(12.0)
                            .color(p.muted),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "You're on v{}. Download the new version from GitHub.",
                                update::current()
                            ))
                            .size(12.0)
                            .color(p.muted),
                        );
                    }
                });
                if applying {
                    return;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if can_install && button(ui, "Update now", true).clicked() {
                        start = true;
                    }
                    if button(ui, "Release page", !can_install).clicked() {
                        let _ = win::shell_open(&info.url);
                    }
                    if button_kind(ui, "Dismiss", Kind::Ghost).clicked() {
                        self.update_dismissed = true;
                    }
                });
            });
        });
        ui.add_space(14.0);
        if start {
            self.start_update(&ctx, info);
        }
    }
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------
impl App {
    fn page_accounts(&mut self, ui: &mut egui::Ui, s: &Snap) {
        let p = pal();
        header(ui, "Manage", "Accounts", "Your Roblox accounts, stored encrypted on this PC.");

        ui.horizontal(|ui| {
            if button(ui, "Add account", true).clicked() {
                self.add_open = !self.add_open;
            }
            if button(ui, "Validate all", false).clicked() {
                engine::validate_many(&self.sh, s.accounts.iter().map(|a| a.id.clone()).collect());
            }
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search accounts").desired_width(220.0));
            let n = self.selected.len();
            if n > 0 {
                badge(ui, p.accent, &format!("{n} selected"));
            } else {
                muted(ui, "none selected");
            }
        });
        if !s.notice.is_empty() {
            ui.add_space(6.0);
            muted(ui, &s.notice);
        }
        ui.add_space(14.0);

        if self.add_open {
            self.add_account_card(ui, s);
            section_gap(ui);
        }

        if s.accounts.is_empty() {
            card(ui, |ui| {
                heading(ui, "Nothing here yet");
                muted(ui, "No accounts yet. Click Add account, then Sign in with Roblox.");
            });
            return;
        }

        let q = self.search.to_lowercase();
        for acc in s.accounts.iter().filter(|a| {
            q.is_empty() || a.title().to_lowercase().contains(&q) || a.username.to_lowercase().contains(&q)
        }) {
            self.account_row(ui, s, acc);
            ui.add_space(8.0);
        }
    }

    fn add_account_card(&mut self, ui: &mut egui::Ui, s: &Snap) {
        let p = pal();
        card(ui, |ui| {
            heading(ui, "Sign in with Roblox");
            if s.login_active {
                muted(ui, "On a device where this Roblox account is signed in, open the page below and enter this code:");
                ui.add_space(8.0);
                let code = if s.login_code.is_empty() { "......".to_string() } else { s.login_code.clone() };
                let spaced: String = code.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
                egui::Frame::none()
                    .fill(p.card2)
                    .stroke(Stroke::new(1.0_f32, alpha(p.accent, 120)))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(Margin::symmetric(20.0, 10.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(spaced).size(34.0).monospace().color(p.accent).strong());
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Open sign-in page", true).clicked() {
                        let _ = win::shell_open("https://www.roblox.com/crossdevicelogin/ConfirmCode");
                    }
                    if button(ui, "Copy code", false).clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                    if button_kind(ui, "Cancel", Kind::Ghost).clicked() {
                        engine::cancel_login(&self.sh);
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(&s.login_status).size(12.5).color(p.good));
            } else {
                muted(ui, "RoAFK shows a short code. You enter it on roblox.com and approve the sign-in there, so no password is ever typed into RoAFK.");
                ui.add_space(8.0);
                if button(ui, "Sign in with Roblox", true).clicked() {
                    engine::start_login(&self.sh);
                }
                ui.add_space(8.0);
                egui::CollapsingHeader::new(RichText::new("Advanced: add with a cookie instead").size(13.0).color(p.muted))
                    .show(ui, |ui| {
                        muted(ui, "Paste the .ROBLOSECURITY cookie of an account you own. Never share it with anyone.");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.cookie_input)
                                .password(true)
                                .hint_text("Cookie")
                                .desired_width(f32::INFINITY),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.alias_input)
                                .hint_text("Alias (optional)")
                                .desired_width(260.0),
                        );
                        if button(ui, "Add with cookie", false).clicked() {
                            engine::add_account(
                                &self.sh,
                                std::mem::take(&mut self.cookie_input),
                                std::mem::take(&mut self.alias_input),
                            );
                        }
                    });
            }
        });
    }

    fn account_row(&mut self, ui: &mut egui::Ui, s: &Snap, acc: &Account) {
        let p = pal();
        let tex = self.avatars.get(&acc.user_id).cloned();
        let is_sel = self.selected.contains(&acc.id);
        let (fill, stroke) = if is_sel {
            (mix(p.card, p.accent, 0.06), Stroke::new(1.0_f32, alpha(p.accent, 130)))
        } else {
            (p.card, Stroke::new(1.0_f32, p.hairline))
        };
        let (status_txt, status_col) = match &acc.status {
            AccStatus::Valid => ("Valid".to_string(), p.good),
            AccStatus::Checking => ("Checking...".to_string(), p.warn),
            AccStatus::Unchecked => ("Not checked".to_string(), p.faint),
            AccStatus::Invalid(e) => (format!("Invalid: {}", clip(e, 28)), p.bad),
        };
        card_ex(ui, fill, stroke, |ui| {
            ui.horizontal(|ui| {
                let mut sel = is_sel;
                if check(ui, &mut sel).changed() {
                    if sel {
                        self.selected.insert(acc.id.clone());
                    } else {
                        self.selected.remove(&acc.id);
                    }
                }
                ui.add_space(4.0);
                avatar(ui, tex.as_ref(), &acc.title(), 40.0, Some(alpha(status_col, 200)));
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(acc.title()).size(15.0).color(p.txt).strong());
                    let mut sub = format!("@{}", acc.username);
                    if let Some(r) = acc.robux {
                        sub.push_str(&format!("   ·   {r} R$"));
                    }
                    ui.label(RichText::new(sub).size(12.0).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let confirming = self.confirm_remove.as_deref() == Some(acc.id.as_str());
                    let rm_kind = if confirming { Kind::Danger } else { Kind::Ghost };
                    if button_kind(ui, if confirming { "Sure?" } else { "Remove" }, rm_kind).clicked() {
                        if confirming {
                            engine::remove_account(&self.sh, &acc.id);
                            self.selected.remove(&acc.id);
                            self.confirm_remove = None;
                        } else {
                            self.confirm_remove = Some(acc.id.clone());
                        }
                    }
                    if button(ui, "Check", false).clicked() {
                        engine::validate_many(&self.sh, vec![acc.id.clone()]);
                    }
                    if button(ui, "Launch", true).clicked() {
                        match roblox::parse_target(&s.settings.last_target, &s.settings.last_job) {
                            Ok(t) => engine::launch_batch(&self.sh, vec![acc.id.clone()], t),
                            Err(e) => engine::set_notice(&self.sh, format!("Set a game on the Launch page first ({e})")),
                        }
                    }
                    ui.add_space(6.0);
                    badge(ui, status_col, &status_txt);
                });
            });
        });
    }
}

// ---------------------------------------------------------------------------
// Launch
// ---------------------------------------------------------------------------
impl App {
    fn page_launch(&mut self, ui: &mut egui::Ui, s: &Snap, st: &mut Settings) {
        let p = pal();
        header(ui, "Start", "Launch", "Start one or many accounts in a game.");

        card(ui, |ui| {
            heading(ui, "Game");
            ui.add_space(4.0);
            let r1 = ui.add(
                egui::TextEdit::singleline(&mut self.target_input)
                    .hint_text("Game link, place ID or private server link")
                    .desired_width(f32::INFINITY),
            );
            let r2 = ui.add(
                egui::TextEdit::singleline(&mut self.job_input)
                    .hint_text("Job ID (optional): a specific server")
                    .desired_width(f32::INFINITY),
            );
            if r1.changed() || r2.changed() {
                st.last_target = self.target_input.clone();
                st.last_job = self.job_input.clone();
            }
            match roblox::parse_target(&self.target_input, &self.job_input) {
                Ok(t) => {
                    ui.label(RichText::new(t.describe()).size(12.5).color(p.good));
                }
                Err(e) => {
                    if !self.target_input.trim().is_empty() {
                        ui.label(RichText::new(e).size(12.5).color(p.bad));
                    }
                }
            }
            divider(ui);
            toggle_row(
                ui,
                &mut st.same_server,
                "Put all accounts in the same server",
                "Picks one public server with room for everyone. Skipped if you enter a job ID or a private server link.",
            );
        });
        section_gap(ui);

        let target = roblox::parse_target(&self.target_input, &self.job_input);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let n = self.selected.len();
                if button(ui, &format!("Launch selected ({n})"), true).clicked() {
                    match &target {
                        Ok(t) => {
                            let ids: Vec<String> =
                                s.accounts.iter().filter(|a| self.selected.contains(&a.id)).map(|a| a.id.clone()).collect();
                            engine::launch_batch(&self.sh, ids, t.clone());
                        }
                        Err(e) => engine::set_notice(&self.sh, e.clone()),
                    }
                }
                if button(ui, "Launch all", false).clicked() {
                    match &target {
                        Ok(t) => {
                            let ids: Vec<String> = s.accounts.iter().map(|a| a.id.clone()).collect();
                            engine::launch_batch(&self.sh, ids, t.clone());
                        }
                        Err(e) => engine::set_notice(&self.sh, e.clone()),
                    }
                }
                if s.launching && button_kind(ui, "Stop", Kind::Danger).clicked() {
                    engine::stop_launches(&self.sh);
                }
            });
            ui.add_space(4.0);
            if !s.notice.is_empty() {
                muted(ui, &s.notice);
            }
            muted(
                ui,
                &format!(
                    "Accounts launch one after another, {} s apart (see Settings). Select accounts on the Accounts page.",
                    s.settings.cooldown_secs
                ),
            );
            if !s.batch.is_empty() {
                ui.add_space(6.0);
            }
            for (id, status) in &s.batch {
                let name = s.accounts.iter().find(|a| &a.id == id).map(|a| a.title()).unwrap_or_else(|| "?".to_string());
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 3.5, p.accent);
                    ui.label(RichText::new(name).size(13.0).color(p.txt).strong());
                    ui.label(RichText::new(status).size(13.0).color(p.muted));
                });
            }
        });
        section_gap(ui);

        card(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, "Server browser");
                if button(ui, "Refresh", false).clicked() {
                    match &target {
                        Ok(t) => engine::fetch_servers(&self.sh, t.place()),
                        Err(e) => engine::set_notice(&self.sh, e.clone()),
                    }
                }
                muted(ui, &s.server_msg);
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for sv in &s.servers {
                    ui.horizontal(|ui| {
                        // fullness bar
                        let (bar, _) = ui.allocate_exact_size(Vec2::new(54.0, 6.0), Sense::hover());
                        ui.painter().rect_filled(bar, Rounding::same(3.0), p.hover);
                        let frac = if sv.max_players > 0 { sv.playing as f32 / sv.max_players as f32 } else { 0.0 };
                        let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac.clamp(0.0, 1.0), 6.0));
                        ui.painter().rect_filled(fill, Rounding::same(3.0), p.accent);
                        ui.label(RichText::new(format!("{}/{} players", sv.playing, sv.max_players)).size(13.0).color(p.txt));
                        if let Some(ping) = sv.ping {
                            let col = if ping < 90 { p.good } else if ping < 180 { p.warn } else { p.bad };
                            ui.label(RichText::new(format!("{ping} ms")).size(12.5).color(col));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if small_button(ui, 56.0, "Use").clicked() {
                                self.job_input = sv.id.clone();
                                st.last_job = sv.id.clone();
                            }
                        });
                    });
                    ui.add_space(2.0);
                }
            });
        });
    }
}

// ---------------------------------------------------------------------------
// Instances (live previews) + title bar
// ---------------------------------------------------------------------------
impl App {
    /// "Close all" has to be held down: the button charges up from left to right and fires when full.
    fn hold_to_kill(&mut self, ui: &mut egui::Ui) {
        const HOLD_SECS: f32 = 1.2;
        let p = pal();
        let w = text_width(ui, "Close all", 13.0) + 40.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click_and_drag());

        let down = resp.is_pointer_button_down_on();
        if down && !self.kill_fired {
            let start = *self.kill_hold.get_or_insert_with(Instant::now);
            if start.elapsed().as_secs_f32() >= HOLD_SECS {
                engine::kill_all(&self.sh);
                self.kill_hold = None;
                self.kill_fired = true; // must release before it can fire again
            }
            ui.ctx().request_repaint();
        } else if !down {
            self.kill_hold = None;
            self.kill_fired = false;
        }

        let progress = self.kill_hold.map(|t| (t.elapsed().as_secs_f32() / HOLD_SECS).clamp(0.0, 1.0)).unwrap_or(0.0);
        let rounding = Rounding::same(10.0);
        glow(ui.painter(), rect, 10.0, p.bad, 0.15 + progress * 1.0);
        let base = if resp.hovered() { alpha(p.bad, 48) } else { alpha(p.bad, 26) };
        ui.painter().rect_filled(rect, rounding, base);
        if progress > 0.0 {
            // the red "charge" grows left to right, clipped to the button shape
            let clip = Rect::from_min_max(rect.min, Pos2::new(rect.min.x + rect.width() * progress, rect.max.y));
            ui.painter().with_clip_rect(clip).rect_filled(rect, rounding, p.bad);
        }
        ui.painter().rect_stroke(rect, rounding, Stroke::new(1.0_f32, alpha(p.bad, 100)));
        let col = if progress > 0.5 { Color32::WHITE } else { p.bad };
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Close all", FontId::proportional(13.0), col);
        let _ = resp
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Hold to close every Roblox client");
    }

    /// Frameless window: invisible handles on the edges and corners so the window can be resized freely.
    fn resize_handles(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let r = ctx.screen_rect();
        let b = 6.0;
        let (l, rt, t, bt) = (pos.x <= r.left() + b, pos.x >= r.right() - b, pos.y <= r.top() + b, pos.y >= r.bottom() - b);
        let (ht, cursor) = match (l, rt, t, bt) {
            (true, _, true, _) => (13, CursorIcon::ResizeNwSe),
            (_, true, true, _) => (14, CursorIcon::ResizeNeSw),
            (true, _, _, true) => (16, CursorIcon::ResizeNeSw),
            (_, true, _, true) => (17, CursorIcon::ResizeNwSe),
            (true, _, _, _) => (10, CursorIcon::ResizeHorizontal),
            (_, true, _, _) => (11, CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (12, CursorIcon::ResizeVertical),
            (_, _, _, true) => (15, CursorIcon::ResizeVertical),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            win::start_native_resize(win::own_window(crate::WINDOW_TITLE), ht);
        }
    }
    /// The title bar doubles as the tab bar: logo, tabs, window buttons.
    fn title_bar(&mut self, ctx: &egui::Context, snap: &Snap) {
        let p = pal();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        // Icons-only tabs when asked for, or when the window is too narrow for the labels.
        let compact = snap.settings.compact_sidebar || ctx.screen_rect().width() < 1010.0;
        egui::TopBottomPanel::top("titlebar")
            .exact_height(52.0)
            .frame(egui::Frame::none().fill(p.sidebar))
            .show(ctx, |ui| {
                // hairline on the bottom edge
                let r = ui.max_rect();
                ui.painter().line_segment(
                    [Pos2::new(r.left(), r.bottom() - 0.5), Pos2::new(r.right(), r.bottom() - 0.5)],
                    Stroke::new(1.0_f32, p.hairline),
                );

                // Dragging the bar moves the window; double-click maximizes (added first so the
                // buttons on top of it win the pointer).
                let drag = ui.interact(r, egui::Id::new("titlebar_drag"), Sense::click_and_drag());
                if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }

                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(18.0);
                    ui.add(egui::Image::from_texture(SizedTexture::new(self.logo.id(), Vec2::splat(26.0))));
                    ui.add_space(4.0);
                    ui.label(RichText::new("RoAFK").size(17.0).color(p.txt).strong());
                    ui.add_space(22.0);

                    ui.spacing_mut().item_spacing.x = 4.0;
                    for pg in Page::ALL {
                        if tab_item(ui, pg, self.page == pg, compact).clicked() && self.page != pg {
                            self.page = pg;
                            self.page_since = Instant::now();
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if window_button(ui, WinBtn::Close).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let kind = if maximized { WinBtn::Restore } else { WinBtn::Max };
                        if window_button(ui, kind).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                        if window_button(ui, WinBtn::Min).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });
    }

    /// Position (or hide) the DWM live thumbnails over the preview areas drawn this frame.
    fn sync_thumbs(&mut self, ctx: &egui::Context, settled: bool) {
        let ppp = ctx.pixels_per_point();
        let wanted: HashSet<u32> = self.thumb_rects.iter().map(|r| r.0).collect();
        self.thumbs.retain(|pid, t| {
            if wanted.contains(pid) {
                true
            } else {
                win::thumb_unregister(t.handle);
                false
            }
        });
        if self.thumb_rects.is_empty() {
            return;
        }
        let dest = win::own_window(crate::WINDOW_TITLE);
        if dest == 0 {
            return;
        }
        let rects: Vec<(u32, isize, Rect, Rect)> = self.thumb_rects.drain(..).collect();
        for (pid, hwnd, rect, clip) in rects {
            if !self.thumbs.contains_key(&pid) {
                if let Some(h) = win::thumb_register(dest, hwnd) {
                    self.thumbs.insert(pid, Thumb { handle: h, aspect: 16.0 / 9.0 });
                }
            }
            if let Some(t) = self.thumbs.get_mut(&pid) {
                if let Some((cw, ch)) = win::client_size(hwnd) {
                    t.aspect = (cw as f32 / ch as f32).clamp(0.5, 3.0);
                }
                // The thumbnail floats above the UI, so egui can't clip it. Instead show only the
                // part of the preview that is inside the visible area, and crop the source window
                // to match. A preview that is half scrolled into view is therefore shown half.
                let full = win::RECT {
                    left: (rect.min.x * ppp).round() as i32,
                    top: (rect.min.y * ppp).round() as i32,
                    right: (rect.max.x * ppp).round() as i32,
                    bottom: (rect.max.y * ppp).round() as i32,
                };
                let vis = rect.intersect(clip);
                let (fw, fh) = ((full.right - full.left).max(1), (full.bottom - full.top).max(1));
                let part = win::RECT {
                    left: ((vis.min.x * ppp).round() as i32).clamp(full.left, full.right),
                    top: ((vis.min.y * ppp).round() as i32).clamp(full.top, full.bottom),
                    right: ((vis.max.x * ppp).round() as i32).clamp(full.left, full.right),
                    bottom: ((vis.max.y * ppp).round() as i32).clamp(full.top, full.bottom),
                };
                let visible = settled && vis.width() > 2.0 && vis.height() > 2.0 && part.right > part.left && part.bottom > part.top;
                if !visible {
                    win::thumb_update(t.handle, None, None);
                } else if part.left == full.left && part.top == full.top && part.right == full.right && part.bottom == full.bottom {
                    // fully visible: show the whole window
                    match win::client_size(hwnd) {
                        Some((cw, ch)) => win::thumb_update(
                            t.handle,
                            Some(full),
                            Some(win::RECT { left: 0, top: 0, right: cw, bottom: ch }),
                        ),
                        None => win::thumb_update(t.handle, Some(full), None),
                    }
                } else if let Some((cw, ch)) = win::client_size(hwnd) {
                    // partly visible: crop the source by the same fractions
                    let sx = |x: i32| (((x - full.left) as f32 / fw as f32) * cw as f32).round() as i32;
                    let sy = |y: i32| (((y - full.top) as f32 / fh as f32) * ch as f32).round() as i32;
                    let src = win::RECT { left: sx(part.left), top: sy(part.top), right: sx(part.right), bottom: sy(part.bottom) };
                    win::thumb_update(t.handle, Some(part), Some(src));
                } else {
                    win::thumb_update(t.handle, None, None);
                }
            }
        }
    }

    fn client_name(&self, s: &Snap, c: &Client) -> (String, Option<TextureHandle>) {
        match c.account_id.as_ref().and_then(|id| s.accounts.iter().find(|a| &a.id == id)) {
            Some(a) => (a.title(), self.avatars.get(&a.user_id).cloned()),
            None => ("Unlinked client".to_string(), None),
        }
    }

    fn client_sub(&self, s: &Snap, c: &Client) -> String {
        let place = c
            .place
            .and_then(|p| s.place_names.get(&p).cloned())
            .unwrap_or_else(|| "Roblox".to_string());
        format!("{place}  ·  {}", fmt_uptime(c.uptime_s))
    }

    fn page_instances(&mut self, ui: &mut egui::Ui, s: &Snap, st: &mut Settings) {
        let n = s.clients.len();
        let title = if n == 0 {
            "No clients running".to_string()
        } else {
            format!("{n} account{} playing", if n == 1 { "" } else { "s" })
        };
        let cpu: f64 = s.clients.iter().map(|c| c.cpu).sum();
        let mem: f64 = s.clients.iter().map(|c| c.mem_mb).sum();
        header(ui, "Monitor", &title, "");

        // summary tiles
        {
            let gap = 10.0;
            let tw = ((ui.available_width() - gap * 3.0) / 4.0).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                stat_tile(ui, tw, "Clients", &format!("{n}"), n > 0);
                stat_tile(ui, tw, "CPU", &format!("{cpu:.0}%"), false);
                stat_tile(ui, tw, "Memory", &fmt_mem(mem), false);
                stat_tile(ui, tw, "Auto-rejoin", if s.settings.auto_rejoin { "On" } else { "Off" }, s.settings.auto_rejoin);
            });
        }
        ui.add_space(14.0);

        // toolbar (every button has a fixed width so nothing gets squished)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            muted(ui, "Preview");
            segmented(ui, &mut st.live_previews, &[("Off", false), ("Live", true)]);
            ui.add_space(8.0);
            let mut detailed = !st.compact_instances;
            segmented(ui, &mut detailed, &[("Detailed", true), ("Compact", false)]);
            st.compact_instances = !detailed;
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if button(ui, "Tile", false).clicked() {
                engine::arrange(&self.sh, Arrange::Tile);
            }
            if button(ui, "Stack", false).clicked() {
                engine::arrange(&self.sh, Arrange::Stack);
            }
            if button(ui, "Minimize all", false).clicked() {
                engine::arrange(&self.sh, Arrange::MinimizeAll);
            }
            if button(ui, "Restore all", false).clicked() {
                engine::arrange(&self.sh, Arrange::RestoreAll);
            }
            self.hold_to_kill(ui);
        });
        ui.add_space(14.0);

        if s.clients.is_empty() {
            card(ui, |ui| {
                heading(ui, "Nothing running");
                muted(ui, "Launch accounts from the Launch page and they will show up here with a live preview.");
            });
            return;
        }

        if st.compact_instances {
            for c in &s.clients {
                self.compact_row(ui, s, c);
                ui.add_space(6.0);
            }
            return;
        }

        // detailed grid of preview cards
        let avail = ui.available_width();
        let gap = 14.0;
        // 3 tiles per row (fewer only if the window is too narrow for readable tiles)
        let cols = (((avail + gap) / (200.0 + gap)).floor() as usize).clamp(1, 3);
        let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        for chunk in s.clients.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in chunk {
                    self.client_card(ui, s, c, card_w, st.live_previews);
                }
            });
            ui.add_space(gap);
        }
    }

    fn client_card(&mut self, ui: &mut egui::Ui, s: &Snap, c: &Client, w: f32, live: bool) {
        let p = pal();
        let inner = w - 26.0; // 12 px margin + 1 px outline on each side
        let aspect = self.thumbs.get(&c.pid).map(|t| t.aspect).unwrap_or(16.0 / 9.0);
        let (name, av) = self.client_name(s, c);
        let name = clip(&name, 20);
        let sub = clip(&self.client_sub(s, c), 30);
        egui::Frame::none()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.hairline))
            .rounding(Rounding::same(14.0))
            .inner_margin(Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(inner);
                ui.vertical(|ui| {
                    // Fixed 16:9 preview box (same size for every client). A squarer window is
                    // centred inside it with black bars on the sides.
                    let box_h = (inner * 9.0 / 16.0).round();
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(inner, box_h), Sense::hover());
                    ui.painter().rect_filled(rect, Rounding::same(8.0), Color32::BLACK);
                    if live {
                        let area = rect.shrink(2.0);
                        let box_aspect = area.width() / area.height();
                        let fit = if aspect < box_aspect {
                            Rect::from_center_size(area.center(), Vec2::new(area.height() * aspect, area.height()))
                        } else {
                            Rect::from_center_size(area.center(), Vec2::new(area.width(), area.width() / aspect))
                        };
                        self.thumb_rects.push((c.pid, c.hwnd, fit, ui.clip_rect()));
                    } else {
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Previews are off", FontId::proportional(12.0), p.faint);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        avatar(ui, av.as_ref(), &name, 32.0, Some(alpha(p.good, 200)));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name.clone()).size(13.5).color(p.txt).strong());
                            ui.label(RichText::new(sub.clone()).size(11.5).color(p.muted));
                        });
                    });
                    ui.add_space(6.0);
                    stat_row(ui, inner, "CPU", &format!("{:.1}%", c.cpu), (c.cpu / 100.0) as f32);
                    stat_row(ui, inner, "Memory", &fmt_mem(c.mem_mb), (c.mem_mb / 4096.0) as f32);
                    if c.account_id.is_none() {
                        ui.add_space(6.0);
                        if self.link_open == Some(c.pid) {
                            muted(ui, "Which account is this?");
                            for a in &s.accounts {
                                if small_button(ui, inner, &clip(&a.title(), 24)).clicked() {
                                    engine::link_client(&self.sh, c.pid, a.id.clone());
                                    self.link_open = None;
                                }
                            }
                            if small_button(ui, inner, "Cancel").clicked() {
                                self.link_open = None;
                            }
                        } else if small_button(ui, inner, "Link to account").clicked() {
                            self.link_open = Some(c.pid);
                        }
                    }
                    ui.add_space(8.0);
                    let bw = ((inner - 8.0) / 3.0).floor();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if small_button(ui, bw, "Show").clicked() {
                            engine::show_client(c.hwnd);
                        }
                        if small_button(ui, bw, "Minimize").clicked() {
                            engine::minimize_client(c.hwnd);
                        }
                        if draw_button(ui, "Close", Vec2::new(bw, 28.0), Kind::Danger, 12.5, 8.0).clicked() {
                            engine::kill_pid(&self.sh, c.pid);
                        }
                    });
                });
            });
    }

    fn compact_row(&mut self, ui: &mut egui::Ui, s: &Snap, c: &Client) {
        let p = pal();
        let (name, av) = self.client_name(s, c);
        let sub = self.client_sub(s, c);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                avatar(ui, av.as_ref(), &name, 32.0, Some(alpha(p.good, 200)));
                ui.vertical(|ui| {
                    ui.label(RichText::new(name.clone()).size(14.0).color(p.txt).strong());
                    ui.label(RichText::new(sub.clone()).size(12.0).color(p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if draw_button(ui, "Close", Vec2::new(70.0, 28.0), Kind::Danger, 12.5, 8.0).clicked() {
                        engine::kill_pid(&self.sh, c.pid);
                    }
                    if c.account_id.is_none() && small_button(ui, 60.0, "Link").clicked() {
                        self.link_open = if self.link_open == Some(c.pid) { None } else { Some(c.pid) };
                    }
                    if small_button(ui, 80.0, "Minimize").clicked() {
                        engine::minimize_client(c.hwnd);
                    }
                    if small_button(ui, 64.0, "Show").clicked() {
                        engine::show_client(c.hwnd);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(fmt_mem(c.mem_mb)).size(13.0).color(p.txt));
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("{:.1}% CPU", c.cpu)).size(13.0).color(p.txt));
                });
            });
            if c.account_id.is_none() && self.link_open == Some(c.pid) {
                ui.add_space(6.0);
                muted(ui, "Which account is this client?");
                ui.horizontal_wrapped(|ui| {
                    for a in &s.accounts {
                        if small_button(ui, 130.0, &clip(&a.title(), 16)).clicked() {
                            engine::link_client(&self.sh, c.pid, a.id.clone());
                            self.link_open = None;
                        }
                    }
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Settings + Anti-AFK + Fine-tune
// ---------------------------------------------------------------------------
impl App {
    fn page_settings(&mut self, ui: &mut egui::Ui, _s: &Snap, st: &mut Settings) {
        let p = pal();
        header(ui, "Configure", "Settings", "");

        card(ui, |ui| {
            heading(ui, "Appearance");
            ui.add_space(6.0);
            ui.label(RichText::new("Accent colour").size(13.5).color(p.txt));
            muted(ui, "Tints buttons, tabs, switches and progress bars.");
            ui.add_space(6.0);
            accent_picker(ui, &mut st.theme);
            divider(ui);
            row_ctl(ui, "Button glow", "How strongly primary buttons glow.", 230.0, |ui| {
                ui.add(egui::Slider::new(&mut st.glow, 0..=100).suffix("%"))
            });
            divider(ui);
            toggle_row(ui, &mut st.light_mode, "Light mode", "");
            divider(ui);
            toggle_row(ui, &mut st.compact_sidebar, "Icons-only tabs", "Hides the tab labels in the top bar.");
            divider(ui);
            toggle_row(ui, &mut st.compact_instances, "Compact instances list", "Rows instead of preview cards.");
            divider(ui);
            toggle_row(ui, &mut st.live_previews, "Live window previews", "Shows each client's window on the Instances page.");
            divider(ui);
            toggle_row(
                ui,
                &mut st.overlay,
                "Always-on-top overlay (F7)",
                "A small status pill above your games. Drag it anywhere, right-click it to hide it.",
            );
        });
        section_gap(ui);

        card(ui, |ui| {
            heading(ui, "Launching");
            ui.add_space(6.0);
            toggle_row(
                ui,
                &mut st.multi_instance,
                "Allow multiple Roblox clients (multi-instance)",
                "Each account gets its own client. A tiny hidden helper process (RoAFK itself, started with a flag) holds Roblox's single-instance lock, so your clients keep running if you close RoAFK; it quits by itself once RoAFK and every client are closed. If Roblox was already open before RoAFK first started, launching accounts closes those clients once so the helper can take the lock.",
            );
            divider(ui);
            toggle_row(ui, &mut st.same_server, "Put all accounts in the same server", "");
            divider(ui);
            row_ctl(ui, "Wait between launches", "", 110.0, |ui| {
                ui.add(egui::DragValue::new(&mut st.cooldown_secs).range(0..=120).suffix(" s"))
            });
            divider(ui);
            toggle_row(
                ui,
                &mut st.auto_rejoin,
                "Auto-rejoin clients that close or crash",
                "Rejoins the same game, up to 3 times per 10 minutes per account.",
            );
            divider(ui);
            toggle_row(ui, &mut st.auto_tile, "Tile windows automatically after launching", "");
        });
        section_gap(ui);

        card(ui, |ui| {
            heading(ui, "Discord");
            ui.add_space(6.0);
            toggle_row(
                ui,
                &mut st.discord_presence,
                "Show RoAFK as my Discord activity",
                "Shows \"Playing RoAFK\" with how many clients are running and whether anti-AFK is on. It needs the Discord desktop app, with activity status enabled in Discord's settings. No account names or games are shared.",
            );
        });
        section_gap(ui);

        card(ui, |ui| {
            heading(ui, "App");
            ui.add_space(6.0);
            toggle_row(ui, &mut st.hide_to_tray, "Closing the window hides RoAFK to the tray", "");
            divider(ui);
            toggle_row(
                ui,
                &mut st.check_updates,
                "Check for updates",
                "Asks GitHub every few hours whether a newer release exists and shows a banner if so. Nothing else is sent. Updates only install when you click Update now.",
            );
            ui.add_space(8.0);
            let status = lock_update(&self.update).status.clone();
            ui.horizontal(|ui| {
                if button(ui, "Check now", false).clicked() {
                    self.force_update_check = true;
                    self.update_dismissed = false;
                }
                let line = if status.is_empty() { format!("RoAFK v{}", update::current()) } else { format!("RoAFK v{}  ·  {status}", update::current()) };
                muted(ui, &line);
            });
            divider(ui);
            muted(ui, &format!("Data folder: {}", data_dir().display()));
            ui.add_space(6.0);
            if button(ui, "Open data folder", false).clicked() {
                let _ = win::shell_open(&data_dir().display().to_string());
            }
        });
    }
}

fn page_afk(ui: &mut egui::Ui, s: &Snap, st: &mut Settings, sh: &Shared) {
    header(ui, "Automation", "Anti-AFK", "Stops Roblox kicking idle clients after about 20 minutes.");

    card(ui, |ui| {
        let total = ui.available_width();
        let ring_sz = 156.0;
        let gap = 18.0;
        let sp = ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            // countdown ring
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(ring_sz), Sense::hover());
            let interval = (s.settings.afk_interval_min.max(1) * 60) as f32;
            let (frac, big, small, on) = if !s.settings.anti_afk {
                (0.0_f32, "OFF".to_string(), "anti-AFK is off".to_string(), false)
            } else if let Some(t) = s.afk_next {
                if Instant::now() >= t {
                    // due, but holding off for a quiet moment (or the nudge is just starting)
                    (0.0_f32, "WAIT".to_string(), "for a quiet moment".to_string(), true)
                } else {
                    let secs = t.saturating_duration_since(Instant::now()).as_secs();
                    (
                        (secs as f32 / interval).clamp(0.0, 1.0),
                        format!("{:02}:{:02}", secs / 60, secs % 60),
                        "until next nudge".to_string(),
                        true,
                    )
                }
            } else {
                (1.0_f32, "...".to_string(), "starting".to_string(), true)
            };
            ring(ui, rect, frac, on, &big, &small);
            ui.add_space(gap);

            // controls
            ui.vertical(|ui| {
                ui.set_width((total - ring_sz - gap - sp * 2.0 - 2.0).max(220.0));
                toggle_row(ui, &mut st.anti_afk, "Enable anti-AFK", "F8 toggles it from anywhere.");
                divider(ui);
                row_ctl(ui, "Nudge every", "", 110.0, |ui| {
                    ui.add(egui::DragValue::new(&mut st.afk_interval_min).range(1..=19).suffix(" min"))
                });
                divider(ui);
                toggle_row(
                    ui,
                    &mut st.afk_only_idle,
                    "Only when I'm away",
                    "Waits until you've been away from the PC for a minute or more.",
                );
            });
        });
        ui.add_space(12.0);
        muted(
            ui,
            "Each client is briefly brought to the front, gets an F13 tap then Space (your character hops), and focus returns to what you were using.",
        );
        ui.add_space(8.0);
        if button(ui, "Run now", true).clicked() {
            engine::lock(sh).afk_run_now = true;
        }
    });
    section_gap(ui);

    card(ui, |ui| {
        heading(ui, "Overlay");
        ui.add_space(6.0);
        toggle_row(
            ui,
            &mut st.overlay,
            "Show the always-on-top overlay (F7)",
            "A small status pill above your games with the client count and the next anti-AFK nudge. Drag it anywhere, right-click it to hide it. The same option lives in Settings.",
        );
    });
}

/// Fine-tune: Roblox FastFlag tweaks (written to ClientAppSettings.json, saved between sessions).
fn page_tune(ui: &mut egui::Ui, _s: &Snap, st: &mut Settings) {
    let p = pal();
    header(ui, "Performance", "Fine-tune", "Lighter rendering and a frame-rate cap for Roblox. Saved and re-applied on every launch.");

    card(ui, |ui| {
        heading(ui, "Quick presets");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, "Lightest graphics", true).clicked() {
                st.lowest_graphics = true;
                st.msaa = 1;
                st.texture_quality = 1;
                st.grey_sky = true;
                st.no_grass = true;
                st.pause_lighting = true;
            }
            if button(ui, "Reset all tweaks", false).clicked() {
                st.fps_cap_enabled = false;
                st.lowest_graphics = false;
                st.msaa = 0;
                st.texture_quality = 0;
                st.render_api = 0;
                st.grey_sky = false;
                st.no_grass = false;
                st.pause_lighting = false;
            }
        });
        ui.add_space(4.0);
        muted(ui, "Good for running many accounts at once: less GPU and memory per client.");
    });
    section_gap(ui);

    card(ui, |ui| {
        heading(ui, "Frame rate");
        ui.add_space(6.0);
        toggle_row(ui, &mut st.fps_cap_enabled, "Limit Roblox frame rate", "Off by default.");
        divider(ui);
        let enabled = st.fps_cap_enabled;
        row_ctl(ui, "Frame rate cap", "", 120.0, |ui| {
            ui.add_enabled(enabled, egui::DragValue::new(&mut st.fps_cap).range(5..=240).suffix(" fps"))
        });
    });
    section_gap(ui);

    card(ui, |ui| {
        heading(ui, "Rendering");
        ui.add_space(6.0);
        toggle_row(ui, &mut st.lowest_graphics, "Lowest render quality", "");
        divider(ui);
        ui.label(RichText::new("Anti-aliasing (MSAA)").size(13.5).color(p.txt));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            segmented(ui, &mut st.msaa, &[("Default", 0u8), ("Off", 1), ("2x", 2), ("4x", 4), ("8x", 8)]);
        });
        divider(ui);
        ui.label(RichText::new("Texture quality").size(13.5).color(p.txt));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            segmented(
                ui,
                &mut st.texture_quality,
                &[("Default", 0u8), ("Lowest", 1), ("Low", 2), ("Medium", 3), ("High", 4)],
            );
        });
        divider(ui);
        ui.label(RichText::new("Rendering mode").size(13.5).color(p.txt));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            segmented(
                ui,
                &mut st.render_api,
                &[("Auto", 0u8), ("Direct3D 11", 1), ("Direct3D 10", 2), ("Vulkan", 3), ("OpenGL", 4)],
            );
        });
    });
    section_gap(ui);

    card(ui, |ui| {
        heading(ui, "Scenery");
        ui.add_space(6.0);
        toggle_row(ui, &mut st.grey_sky, "Grey sky", "");
        divider(ui);
        toggle_row(ui, &mut st.no_grass, "No grass", "");
        divider(ui);
        toggle_row(ui, &mut st.pause_lighting, "Pause lighting updates", "");
    });
}
