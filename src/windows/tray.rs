//! Notification-area icon. Lives on the UI thread and is refreshed by a timer,
//! because egui does not run while the window is hidden.
use crate::platform;
use crate::worker::{Command, Handle};
use omen_core::policy::Profile;
use std::cell::RefCell;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::HWND;

struct Tray {
    icon: Option<TrayIcon>,
    profiles: Vec<(Profile, CheckMenuItem)>,
    handle: Handle,
    worker: Option<JoinHandle<()>>,
    tooltip: String,
}

thread_local!(static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) });

pub fn install(handle: Handle, worker: JoinHandle<()>) {
    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Open Omen Control", true, None);
    let quit = MenuItem::with_id("quit", "Quit and return fans to Auto", true, None);
    let profiles: Vec<_> =
        Profile::ALL.iter().map(|p| (*p, CheckMenuItem::with_id(p.label(), p.label(), false, false, None))).collect();
    let _ = menu.append(&open);
    let _ = menu.append(&PredefinedMenuItem::separator());
    for (_, item) in &profiles {
        let _ = menu.append(item);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);

    let icon = Icon::from_rgba(include_bytes!("../../assets/tray-32.rgba").to_vec(), 32, 32).ok().and_then(|i| {
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("Omen Control")
            .with_icon(i)
            .build()
            .ok()
    });

    let h = handle.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| match e.id.as_ref() {
        "open" => platform::show_window(true),
        "quit" => quit_app(),
        id => {
            if let Some(p) = Profile::ALL.iter().find(|p| p.label() == id) {
                h.send(Command::Profile(*p));
            }
        }
    }));
    TrayIconEvent::set_event_handler(Some(|e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            platform::show_window(true);
        }
    }));
    TRAY.with(|t| {
        *t.borrow_mut() = Some(Tray { icon, profiles, handle, worker: Some(worker), tooltip: String::new() })
    });
    platform::every_second(refresh);
}

extern "system" fn refresh(_: HWND, _: u32, _: usize, _: u32) {
    platform::settle_window();
    if platform::quit_requested() {
        quit();
    }
    TRAY.with(|t| {
        let Ok(mut t) = t.try_borrow_mut() else { return };
        let Some(t) = t.as_mut() else { return };
        let s = t.handle.snapshot();
        let active = s.status.active.as_ref().map(|a| a.profile);
        for (p, item) in &t.profiles {
            item.set_checked(active == Some(*p));
            item.set_enabled(s.service && s.status.can_write);
        }
        let text = match s.status.rpm {
            Some([cpu, gpu]) if s.service => format!("Omen Control\nCPU fan {cpu} RPM\nGPU fan {gpu} RPM"),
            _ => "Omen Control\nNo fan readings".to_string(),
        };
        if text != t.tooltip {
            if let Some(icon) = &t.icon {
                let _ = icon.set_tooltip(Some(&text));
            }
            t.tooltip = text;
        }
    });
}

/// Release the fans, remove the icon and end the process.
fn quit_app() {
    TRAY.with(|t| {
        if let Some(t) = t.borrow().as_ref() {
            t.handle.send(Command::Quit);
        }
    });
    quit();
}

pub fn quit() {
    if let Some(mut tray) = TRAY.with(|t| t.borrow_mut().take()) {
        // First things first: the fans. A firmware call normally takes
        // milliseconds. Do not hang forever on a broken one; the firmware
        // leaves manual mode by itself.
        if let Some(worker) = tray.worker.take() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !worker.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if let Some(icon) = &tray.icon {
            let _ = icon.set_visible(false);
        }
        // This can run inside the menu's own click handler, where dropping the
        // menu would panic. The process ends on the next line anyway.
        std::mem::forget(tray);
    }
    std::process::exit(0);
}
