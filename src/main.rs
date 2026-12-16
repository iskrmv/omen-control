#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod controls;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod motion;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod updater;
#[cfg(windows)]
mod wmi;
#[cfg(windows)]
mod worker;

#[cfg(not(windows))]
fn main() {
    eprintln!("Omen Control runs on Windows. Only the fan policy tests build here: cargo test --lib");
}

#[cfg(windows)]
fn main() {
    use eframe::egui;
    use omen_core::board::BoardInfo;
    use std::sync::{Arc, OnceLock};

    let has = |flag: &str| std::env::args().any(|a| a == flag);
    // Used by the installer and uninstaller.
    if has("--quit") {
        std::process::exit(if platform::quit_other_instance() { 0 } else { 1 });
    }
    for (flag, on) in [("--enable-autostart", true), ("--disable-autostart", false)] {
        if has(flag) {
            std::process::exit(if platform::set_autostart(on).is_ok() { 0 } else { 1 });
        }
    }
    let demo = has("--demo");
    let background = has("--background");
    if !platform::claim_single_instance(background) {
        return;
    }
    let settings = if demo { settings::Settings::default() } else { settings::Settings::load() };
    let board = if demo {
        BoardInfo {
            manufacturer: "HP".into(),
            product: "Simulated OMEN laptop".into(),
            board: "8C78".into(),
            bios: "demo".into(),
            cpu: "Simulated CPU".into(),
        }
    } else {
        platform::board_info()
    };

    let ctx: Arc<OnceLock<egui::Context>> = Arc::default();
    let wake = ctx.clone();
    let (handle, thread) = worker::spawn(demo, board.clone(), settings.clone(), move || {
        if platform::window_visible() {
            if let Some(ctx) = wake.get() {
                ctx.request_repaint();
            }
        }
    });

    let wake = ctx.clone();
    let updater = updater::Updater::new(move || {
        if platform::window_visible() {
            if let Some(ctx) = wake.get() {
                ctx.request_repaint();
            }
        }
    });
    if !demo {
        let h = handle.clone();
        updater.check_daily(move || h.snapshot().check_updates);
    }

    let h = handle.clone();
    platform::on_suspend(move |sleeping| if sleeping { h.suspend() } else { h.send(worker::Command::Resume) });

    if !demo {
        let h = handle.clone();
        std::thread::spawn(move || {
            let _ = wmi::watch_omen_key(|| {
                if h.snapshot().omen_key {
                    platform::show_window(true);
                }
            });
        });
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Omen Control")
            .with_inner_size([900.0, 760.0])
            .with_min_inner_size([780.0, 600.0])
            .with_visible(!background)
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/window-64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        centered: true,
        ..Default::default()
    };
    if background {
        platform::show_window(false);
    }
    let for_ui = handle.clone();
    let result = eframe::run_native(
        "Omen Control",
        options,
        Box::new(move |cc| {
            let _ = ctx.set(cc.egui_ctx.clone());
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(cc) {
                if let raw_window_handle::RawWindowHandle::Win32(h) = h.as_raw() {
                    platform::set_window(h.hwnd.get());
                }
            }
            tray::install(for_ui.clone(), thread);
            Ok(Box::new(ui::App::new(&cc.egui_ctx, cc.gl.as_deref(), for_ui, updater, board, settings, demo)))
        }),
    );
    handle.send(worker::Command::Quit);
    if let Err(e) = result {
        platform::error_box(&format!("The window could not be opened: {e}"));
    }
    tray::quit();
}
