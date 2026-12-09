// RoAFK 2 - local-only Roblox account manager + anti-AFK for Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod discord;
mod engine;
mod keeper;
mod overlay;
mod roblox;
mod store;
mod ui;
mod update;
mod vault;
mod win;

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

pub const WINDOW_TITLE: &str = "RoAFK";

fn load_icon_rgba() -> (Vec<u8>, u32, u32) {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("icon.png is valid")
        .into_rgba8();
    let (w, h) = img.dimensions();
    (img.into_raw(), w, h)
}

fn apply_fonts(ctx: &egui::Context) {
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".to_owned(), egui::FontData::from_owned(bytes));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".to_owned());
        ctx.set_fonts(fonts);
    }
}

fn main() -> eframe::Result<()> {
    // Hidden helper mode: hold Roblox's single-instance lock so clients survive RoAFK closing.
    if std::env::args().any(|a| a == "--lock-keeper") {
        keeper::run();
        return Ok(());
    }

    // Just updated: the previous copy is still shutting down, wait for it before the
    // single-instance check below, then tidy up the old files a bit later.
    if std::env::args().any(|a| a == "--updated") {
        update::wait_for_previous();
    }

    // Single instance: if RoAFK is already running, bring it forward and exit.
    unsafe {
        let name = win::wide("Local\\RoAFK_single_instance");
        let _h = win::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if win::GetLastError() == win::ERROR_ALREADY_EXISTS {
            win::show_window(WINDOW_TITLE);
            return Ok(());
        }
    }

    update::cleanup_later();

    let data = store::load();
    let data_multi_on = data.settings.multi_instance;
    engine::set_multi_instance(data_multi_on);
    let shared = engine::new_state(data);
    engine::log(&shared, "RoAFK ready");
    if data_multi_on {
        if engine::using_keeper() {
            engine::log(&shared, "Lock keeper active: your clients keep running if you close RoAFK");
        } else {
            engine::log(&shared, "Lock keeper unavailable: RoAFK is holding Roblox's lock itself");
        }
    }
    engine::restore_links(&shared);
    engine::sync_tweaks(&shared);

    engine::spawn_monitor(shared.clone());
    engine::spawn_afk(shared.clone());
    engine::spawn_hotkeys(shared.clone());
    overlay::spawn(shared.clone());
    discord::spawn(shared.clone());
    engine::ensure_avatars(&shared);

    let (rgba, w, h) = load_icon_rgba();
    let viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_inner_size([1240.0, 800.0])
        .with_decorations(false) // RoAFK draws its own title bar
        .with_min_inner_size([900.0, 600.0])
        .with_icon(egui::IconData { rgba: rgba.clone(), width: w, height: h });
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            apply_fonts(&cc.egui_ctx);
            let main_hwnd = win::own_window(WINDOW_TITLE);
            if main_hwnd != 0 {
                win::set_round_corners(main_hwnd);
            }
            let logo = cc.egui_ctx.load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba),
                egui::TextureOptions::LINEAR,
            );

            // ----- Tray (created on the main thread, inside the event loop) -----
            let menu = Menu::new();
            let show_item = MenuItem::new("Show RoAFK", true, None);
            let afk_item = MenuItem::new("Toggle anti-AFK", true, None);
            let overlay_item = MenuItem::new("Toggle overlay", true, None);
            let quit_item = MenuItem::new("Exit", true, None);
            let _ = menu.append_items(&[
                &show_item,
                &afk_item,
                &overlay_item,
                &PredefinedMenuItem::separator(),
                &quit_item,
            ]);
            let (show_id, afk_id, overlay_id, quit_id) = (
                show_item.id().clone(),
                afk_item.id().clone(),
                overlay_item.id().clone(),
                quit_item.id().clone(),
            );
            let sh_menu = shared.clone();
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                if e.id == show_id {
                    win::show_window(WINDOW_TITLE);
                } else if e.id == afk_id {
                    engine::toggle_afk(&sh_menu);
                } else if e.id == overlay_id {
                    engine::toggle_overlay(&sh_menu);
                } else if e.id == quit_id {
                    std::process::exit(0);
                }
            }));
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = e
                {
                    win::show_window(WINDOW_TITLE);
                }
            }));

            let tray_icon = tray_icon::Icon::from_rgba(rgba, w, h).expect("tray icon");
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip("RoAFK")
                .with_icon(tray_icon)
                .build()
                .expect("failed to create tray icon");

            Ok(Box::new(ui::App::new(shared, tray, logo)))
        }),
    )
}
