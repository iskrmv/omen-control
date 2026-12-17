//! Tray icon over D-Bus (StatusNotifierItem): KDE, Waybar, and GNOME with the
//! AppIndicator extension. Without any of these the app works the same; it is
//! opened again by starting it again.
use crate::platform;
use crate::worker::{Command, Handle};
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use omen_core::policy::Profile;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct Icon {
    handle: Handle,
    active: Option<Profile>,
    enabled: bool,
    text: String,
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "omen-control".into()
    }
    fn title(&self) -> String {
        "Omen Control".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let mut data = include_bytes!("../../assets/window-64.rgba").to_vec();
        for pixel in data.chunks_exact_mut(4) {
            pixel.rotate_right(1); // RGBA to ARGB
        }
        vec![ksni::Icon { width: 64, height: 64, data }]
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Omen Control".into(), description: self.text.clone(), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        platform::show_window();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let item = |label: &str, f: fn()| {
            StandardItem { label: label.into(), activate: Box::new(move |_: &mut Self| f()), ..Default::default() }
                .into()
        };
        let mut menu = vec![item("Open Omen Control", platform::show_window), MenuItem::Separator];
        menu.extend(Profile::ALL.map(|p| {
            CheckmarkItem {
                label: p.label().into(),
                enabled: self.enabled,
                checked: self.active == Some(p),
                activate: Box::new(move |t: &mut Self| t.handle.send(Command::Profile(p))),
                ..Default::default()
            }
            .into()
        }));
        menu.push(MenuItem::Separator);
        menu.push(item("Quit and return fans to Auto", || {
            std::thread::spawn(quit);
        }));
        menu
    }
}

static WORKER: Mutex<Option<(Handle, JoinHandle<()>)>> = Mutex::new(None);

pub fn install(handle: Handle, worker: JoinHandle<()>) {
    *WORKER.lock().unwrap() = Some((handle.clone(), worker));
    std::thread::spawn(move || {
        let icon = Icon { handle: handle.clone(), active: None, enabled: false, text: String::new() };
        // Also fine when the panel starts later than this app.
        let Ok(tray) = icon.assume_sni_available(true).spawn() else { return };
        let mut last = (None, false, String::new());
        loop {
            let s = handle.snapshot();
            let text = match s.status.rpm {
                Some([cpu, gpu]) if s.service => format!("CPU fan {cpu} RPM, GPU fan {gpu} RPM"),
                _ => "No fan readings".into(),
            };
            let now = (s.status.active.as_ref().map(|a| a.profile), s.service && s.status.can_write, text);
            if now != last {
                last = now.clone();
                tray.update(move |t| (t.active, t.enabled, t.text) = now);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// Release the fans and end the process. Must not run on the worker or tray
/// thread.
pub fn quit() {
    release();
    // Skips the cleanup of the graphics driver, which can wait for seconds on a
    // window that is on another workspace. Nothing is left to save.
    unsafe { libc::_exit(0) }
}

/// Hand the fans back and wait until that is done.
pub fn release() {
    let Some((handle, worker)) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    handle.send(Command::Quit);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !worker.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    platform::release_single_instance();
}
