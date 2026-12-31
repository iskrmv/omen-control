#![cfg_attr(windows, windows_subsystem = "windows")]

mod controls;
mod glass;
mod motion;
#[cfg_attr(windows, path = "windows/platform.rs")]
#[cfg_attr(not(windows), path = "linux/platform.rs")]
mod platform;
#[cfg(not(windows))]
#[path = "linux/remote.rs"]
mod remote;
mod settings;
mod theme;
#[cfg_attr(windows, path = "windows/tray.rs")]
#[cfg_attr(not(windows), path = "linux/tray.rs")]
mod tray;
mod ui;
mod updater;
#[cfg(windows)]
#[path = "windows/wmi.rs"]
mod wmi;
mod worker;

use eframe::egui;
use omen_core::board::BoardInfo;

fn main() {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    if has("--version") {
        println!("omen-control {}", updater::VERSION);
        return;
    }
    // Used by installers.
    if has("--quit") {
        std::process::exit(if platform::quit_other_instance() { 0 } else { 1 });
    }
    for (flag, on) in [("--enable-autostart", true), ("--disable-autostart", false)] {
        if has(flag) {
            std::process::exit(if platform::set_autostart(on).is_ok() { 0 } else { 1 });
        }
    }
    #[cfg(not(windows))]
    if let Some(code) = remote::from_command_line() {
        std::process::exit(code);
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

    let (handle, thread) = worker::spawn(demo, board.clone(), settings.clone(), platform::repaint);
    #[cfg(not(windows))]
    remote::serve(handle.clone());
    let updater = updater::Updater::new(platform::repaint);
    if !demo {
        let h = handle.clone();
        updater.check_daily(move || h.snapshot().check_updates);
    }
    let h = handle.clone();
    platform::on_suspend(move |sleeping| if sleeping { h.suspend() } else { h.send(worker::Command::Resume) });

    run(App { demo, background, handle, updater, board, settings }, thread);
}

struct App {
    demo: bool,
    background: bool,
    handle: worker::Handle,
    updater: updater::Updater,
    board: BoardInfo,
    settings: settings::Settings,
}

fn window() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title("Omen Control")
        .with_app_id("omen-control")
        .with_inner_size([900.0, 760.0])
        .with_min_inner_size([780.0, 600.0])
        .with_icon(egui::IconData { rgba: include_bytes!("../assets/window-64.rgba").to_vec(), width: 64, height: 64 })
}

/// One window for the whole life of the process, hidden while not needed.
#[cfg(windows)]
fn run(app: App, worker: std::thread::JoinHandle<()>) {
    let App { demo, background, handle, updater, board, settings } = app;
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
    let options =
        eframe::NativeOptions { viewport: window().with_visible(!background), centered: true, ..Default::default() };
    if background {
        platform::show_window(false);
    }
    let for_ui = handle.clone();
    let result = eframe::run_native(
        "Omen Control",
        options,
        Box::new(move |cc| {
            platform::set_context(&cc.egui_ctx);
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(cc) {
                if let raw_window_handle::RawWindowHandle::Win32(h) = h.as_raw() {
                    platform::set_window(h.hwnd.get());
                }
            }
            tray::install(for_ui.clone(), worker);
            Ok(Box::new(ui::App::new(&cc.egui_ctx, cc.gl.as_deref(), for_ui, updater, board, settings, demo)))
        }),
    );
    handle.send(worker::Command::Quit);
    if let Err(e) = result {
        platform::error_box(&format!("The window could not be opened: {e}"));
    }
    tray::quit();
}

/// A new window every time, because Wayland has no hidden ones.
#[cfg(not(windows))]
fn run(app: App, worker: std::thread::JoinHandle<()>) {
    tray::install(app.handle.clone(), worker);
    let mut first = !app.background;
    loop {
        if !std::mem::take(&mut first) {
            platform::wait_for_show();
        }
        let settings = app.handle.snapshot().settings.unwrap_or_else(|| app.settings.clone());
        let (handle, updater, board, demo) = (app.handle.clone(), app.updater.clone(), app.board.clone(), app.demo);
        let options = eframe::NativeOptions { viewport: window(), centered: true, ..Default::default() };
        let result = eframe::run_native(
            "Omen Control",
            options,
            Box::new(move |cc| {
                platform::window_opened(&cc.egui_ctx);
                Ok(Box::new(ui::App::new(&cc.egui_ctx, cc.gl.as_deref(), handle, updater, board, settings, demo)))
            }),
        );
        platform::window_closed();
        if let Err(e) = result {
            platform::error_box(&format!("The window could not be opened: {e}"));
            tray::quit();
        }
    }
}
