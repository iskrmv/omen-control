//! Linux counterpart of `windows/platform.rs`, with the same functions.
use crate::settings::PowerMode;
use omen_core::board::BoardInfo;
use omen_core::firmware::Firmware;
use omen_core::hwmon::{self, Device, Fans, Link};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_else(|| "/".into()).into()
}

pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    Some(base.unwrap_or_else(|| home().join(".config")).join("omen-control"))
}

// ---- Machine identity -----------------------------------------------------

pub fn board_info() -> BoardInfo {
    let dmi = |f: &str| read(hwmon::sys().join("class/dmi/id").join(f));
    let cpu = read("/proc/cpuinfo");
    let cpu = cpu.lines().find_map(|l| l.strip_prefix("model name")).unwrap_or_default();
    BoardInfo {
        manufacturer: dmi("board_vendor"),
        product: dmi("product_name"),
        board: dmi("board_name"),
        bios: dmi("bios_version"),
        cpu: cpu.trim_start_matches([' ', '\t', ':']).to_string(),
    }
}

/// Kernel version and the state of the driver, for the diagnostics file.
pub fn system_details() -> String {
    let mut out = format!("Kernel: {}\n", read("/proc/sys/kernel/osrelease"));
    for dir in fs::read_dir(hwmon::sys().join("class/hwmon")).into_iter().flatten().flatten().map(|e| e.path()) {
        if read(dir.join("name")) == "hp" {
            for f in ["fan1_input", "fan2_input", "pwm1_enable", "pwm1", "pwm2"] {
                let state = fs::read_to_string(dir.join(f)).map_or_else(|e| e.to_string(), |v| v.trim().to_string());
                out += &format!("hp {f}: {state}\n");
            }
        }
    }
    out
}

// ---- Fans -----------------------------------------------------------------

pub fn init_worker_thread() {}

pub fn open_firmware() -> Result<Box<dyn Firmware>, String> {
    let device = Device::find(&hwmon::sys()).ok_or_else(|| {
        if Path::new("/sys/module/hp_wmi").exists() {
            "the hp-wmi driver found no fans it can control on this laptop".to_string()
        } else {
            "the hp-wmi kernel driver is not loaded".to_string()
        }
    })?;
    Ok(Box::new(Fans::new(device, Box::new(|| Ok(Box::new(Helper::start()?) as Box<dyn Link>)))))
}

/// The root process that writes for us.
struct Helper {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Helper {
    fn start() -> Result<Self, String> {
        let program = helper_path()?;
        let root = unsafe { libc::geteuid() } == 0;
        let mut command = if root { Command::new(&program) } else { Command::new("pkexec") };
        if !root {
            command.arg(&program);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "polkit (pkexec) is not installed, and it is needed to ask for permission")?;
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().ok_or("the helper has no output")?);
        let mut me = Self { child, input, output };
        // Waits for the password dialog, if there is one.
        match me.line() {
            Some(l) if l == "ready" => Ok(me),
            Some(l) => Err(l.trim_start_matches("error ").to_string()),
            None => Err(match me.child.wait().ok().and_then(|s| s.code()) {
                Some(126) => "permission was not given",
                Some(127) => "permission was not given. If no password dialog appeared, start a polkit agent",
                _ => "the helper stopped unexpectedly",
            }
            .into()),
        }
    }

    fn line(&mut self) -> Option<String> {
        let mut l = String::new();
        let n = self.output.by_ref().take(500).read_line(&mut l).ok()?;
        (n > 0).then(|| l.trim().to_string())
    }
}

impl Link for Helper {
    fn send(&mut self, line: &str) -> Result<(), String> {
        let gone = || "the connection to the helper was lost".to_string();
        let input = self.input.as_mut().ok_or_else(gone)?;
        writeln!(input, "{line}").map_err(|_| gone())?;
        match self.line().ok_or_else(gone)?.as_str() {
            "ok" => Ok(()),
            other => Err(other.trim_start_matches("error ").to_string()),
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Closing its input makes the helper release the fans and leave.
        self.input.take();
        let _ = self.child.wait();
    }
}

fn helper_path() -> Result<PathBuf, String> {
    const NAME: &str = "omen-control-helper";
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(NAME)));
    if std::env::var_os("APPIMAGE").is_none() {
        // The polkit rule names these exact paths.
        let installed = ["/usr/lib/omen-control", "/usr/local/lib/omen-control"].map(|d| Path::new(d).join(NAME));
        return installed.into_iter().chain(beside).find(|p| p.exists()).ok_or("its helper program is missing".into());
    }
    // Root cannot look into a mounted AppImage, so it needs a copy outside.
    let inside = beside.filter(|p| p.exists()).ok_or("its helper program is missing")?;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or("XDG_RUNTIME_DIR is not set")?;
    let copy = dir.join(NAME);
    let _ = fs::remove_file(&copy);
    fs::copy(inside, &copy)
        .and_then(|_| fs::set_permissions(&copy, fs::Permissions::from_mode(0o700)))
        .map_err(|e| format!("the helper could not be unpacked: {e}"))?;
    Ok(copy)
}

/// CPU temperatures as (name, °C, known to be good).
pub struct CpuSensors;
impl CpuSensors {
    pub fn open() -> Self {
        Self
    }
    pub fn read(&self) -> Vec<(String, f32, bool)> {
        hwmon::cpu_temperatures(&hwmon::sys()).into_iter().map(|(n, t)| (n, t, true)).collect()
    }
}

// ---- Graphics temperature -------------------------------------------------

type Plain = unsafe extern "C" fn() -> c_int;
type ByIndex = unsafe extern "C" fn(u32, *mut *mut c_void) -> c_int;
type Name = unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> c_int;
type Temp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> c_int;

struct Nvml {
    device: *mut c_void,
    read: Temp,
    shutdown: Plain,
    name: String,
}

impl Nvml {
    fn open() -> Result<Self, String> {
        unsafe {
            let lib = libc::dlopen(c"libnvidia-ml.so.1".as_ptr(), libc::RTLD_NOW);
            if lib.is_null() {
                return Err("The NVIDIA driver library was not found.".into());
            }
            let find = |name: &CStr| {
                let f = libc::dlsym(lib, name.as_ptr());
                if f.is_null() {
                    Err("The NVIDIA driver is too old.".to_string())
                } else {
                    Ok(f)
                }
            };
            let init: Plain = std::mem::transmute(find(c"nvmlInit_v2")?);
            let shutdown: Plain = std::mem::transmute(find(c"nvmlShutdown")?);
            let by_index: ByIndex = std::mem::transmute(find(c"nvmlDeviceGetHandleByIndex_v2")?);
            let name: Name = std::mem::transmute(find(c"nvmlDeviceGetName")?);
            let read: Temp = std::mem::transmute(find(c"nvmlDeviceGetTemperature")?);
            let check = |c: c_int| if c == 0 { Ok(()) } else { Err(format!("The NVIDIA driver returned error {c}.")) };
            check(init())?;
            let mut device = std::ptr::null_mut();
            check(by_index(0, &mut device)).inspect_err(|_| {
                shutdown();
            })?;
            let mut buf = [0 as c_char; 96];
            let label = if name(device, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            Ok(Self { device, read, shutdown, name: label })
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

pub struct Gpu {
    /// PCI directory of the NVIDIA card, if there is one.
    nvidia: Option<PathBuf>,
    nvml: Option<Nvml>,
    pub name: String,
    pub message: String,
}

impl Gpu {
    pub fn open() -> Self {
        let nvidia = fs::read_dir(hwmon::sys().join("bus/pci/devices"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|d| read(d.join("vendor")) == "0x10de" && read(d.join("class")).starts_with("0x03"));
        let message = "No graphics temperature was found.".into();
        Self { nvidia, nvml: None, name: String::new(), message }
    }

    /// Powered down to save energy. Asking for its temperature would wake it.
    pub fn asleep(&self) -> bool {
        self.nvidia.as_ref().is_some_and(|d| read(d.join("power/runtime_status")) == "suspended")
    }

    pub fn temperature(&mut self) -> Option<f32> {
        if self.nvidia.is_none() {
            let t = hwmon::amd_gpu_temperature(&hwmon::sys());
            if t.is_some() {
                self.name = "AMD Radeon".into();
            }
            return t;
        }
        if self.asleep() {
            self.rest();
            return None;
        }
        if self.nvml.is_none() {
            match Nvml::open() {
                Ok(n) => {
                    self.name = n.name.clone();
                    self.nvml = Some(n);
                }
                Err(e) => self.message = e,
            }
        }
        let n = self.nvml.as_ref()?;
        let mut t = 0;
        let ok = unsafe { (n.read)(n.device, 0, &mut t) } == 0;
        (ok && (1..=125).contains(&t)).then_some(t as f32)
    }

    /// Nobody needs the value right now. Let go, so the card may power down.
    pub fn rest(&mut self) {
        self.nvml = None;
    }
}

// ---- Power source, power mode and sleep -----------------------------------

pub fn on_ac() -> Option<bool> {
    let supplies: Vec<_> =
        fs::read_dir(hwmon::sys().join("class/power_supply")).ok()?.flatten().map(|e| e.path()).collect();
    let mains: Vec<_> = supplies.iter().filter(|d| read(d.join("type")) == "Mains").collect();
    if mains.is_empty() {
        return None;
    }
    Some(mains.iter().any(|d| read(d.join("online")) == "1"))
}

/// Through power-profiles-daemon or a replacement for it, such as tuned-ppd.
pub fn set_power_mode(mode: PowerMode) -> Result<(), String> {
    let name = match mode {
        PowerMode::Unchanged => return Ok(()),
        PowerMode::Efficiency => "power-saver",
        PowerMode::Balanced => "balanced",
        PowerMode::Performance => "performance",
    };
    let bus = Connection::system().map_err(|e| e.to_string())?;
    let mut last = String::new();
    for (service, path) in [
        ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"),
        ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
    ] {
        let set = Proxy::new(&bus, service, path, service)
            .and_then(|p| p.set_property("ActiveProfile", name).map_err(zbus::Error::from));
        match set {
            Ok(()) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
    }
    eprintln!("power mode: {last}");
    Err(format!("The power mode \"{name}\" could not be set. It needs power-profiles-daemon."))
}

/// Run `f(true)` before sleep and `f(false)` after waking.
pub fn on_suspend(f: impl Fn(bool) + Send + Sync + 'static) {
    std::thread::spawn(move || -> zbus::Result<()> {
        let bus = Connection::system()?;
        const NAME: &str = "org.freedesktop.login1";
        let manager = Proxy::new(&bus, NAME, "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
        // While this is held, the system waits for us before it goes to sleep.
        let hold = || -> Option<zbus::zvariant::OwnedFd> {
            manager.call("Inhibit", &("sleep", "Omen Control", "Returns the fans to automatic", "delay")).ok()
        };
        let mut lock = hold();
        for signal in manager.receive_signal("PrepareForSleep")? {
            let sleeping: bool = signal.body().deserialize()?;
            f(sleeping);
            lock = if sleeping { None } else { hold() };
        }
        drop(lock);
        Ok(())
    });
}

// ---- Other software that controls the same fans ---------------------------

pub fn conflicting_app() -> Option<String> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        match read(e.path().join("comm")).as_str() {
            "coolercontrold" => Some("CoolerControl"),
            "nbfc_service" => Some("NBFC"),
            "fancontrol" => Some("fancontrol"),
            _ => None,
        }
        .map(String::from)
    })
}

// ---- Main window ----------------------------------------------------------
// A Wayland window cannot be hidden, so closing really closes it. The process
// lives on without a window, and `main` opens a new one when asked to.

struct Window {
    wanted: bool,
    open: Option<eframe::egui::Context>,
}
static WINDOW: Mutex<Window> = Mutex::new(Window { wanted: false, open: None });
static WAKE: Condvar = Condvar::new();

fn window() -> std::sync::MutexGuard<'static, Window> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn window_visible() -> bool {
    window().open.is_some()
}
pub fn window_opened(ctx: &eframe::egui::Context) {
    window().open = Some(ctx.clone());
}
pub fn window_closed() {
    window().open = None;
}
pub fn repaint() {
    if let Some(ctx) = window().open.clone() {
        ctx.request_repaint();
    }
}
pub fn show_window() {
    use eframe::egui::ViewportCommand;
    let open = {
        let mut w = window();
        w.wanted = w.open.is_none();
        w.open.clone()
    };
    WAKE.notify_all();
    if let Some(ctx) = open {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }
}
/// Block until a window is asked for.
pub fn wait_for_show() {
    let mut w = window();
    while !w.wanted {
        w = WAKE.wait(w).unwrap_or_else(|e| e.into_inner());
    }
    w.wanted = false;
}

// ---- One running copy -----------------------------------------------------

static QUIT: AtomicBool = AtomicBool::new(false);

fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir());
    let uid = unsafe { libc::getuid() };
    dir.unwrap_or_else(std::env::temp_dir).join(format!("omen-control-{uid}.sock"))
}

fn tell(word: &str) -> bool {
    UnixStream::connect(socket_path()).and_then(|mut s| s.write_all(word.as_bytes())).is_ok()
}

/// Send a request to the running copy and wait for its answer. `None` when no
/// copy runs.
pub fn ask(request: &str) -> Option<String> {
    let mut s = UnixStream::connect(socket_path()).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.write_all(request.as_bytes()).ok()?;
    s.shutdown(std::net::Shutdown::Write).ok()?;
    let mut answer = String::new();
    s.read_to_string(&mut answer).ok()?;
    Some(answer)
}

type Answer = Box<dyn Fn(&str) -> String + Send + Sync>;
static ANSWER: OnceLock<Answer> = OnceLock::new();

/// Who answers the requests of `ask`.
pub fn answer_with(f: impl Fn(&str) -> String + Send + Sync + 'static) {
    let _ = ANSWER.set(Box::new(f));
}

/// Returns false when another copy already runs; that copy is asked to show
/// its window unless `quiet`.
pub fn claim_single_instance(quiet: bool) -> bool {
    if tell(if quiet { "ping" } else { "show" }) {
        return false;
    }
    let path = socket_path();
    let _ = fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return true };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut word = String::new();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            let _ = (&stream).take(64).read_to_string(&mut word);
            match word.as_str() {
                "show" => show_window(),
                "quit" if !QUIT.swap(true, Ordering::AcqRel) => {
                    std::thread::spawn(crate::tray::quit);
                }
                "ping" | "" => {}
                request => {
                    let answer = ANSWER.get().map_or_else(|| "error starting".into(), |f| f(request));
                    let _ = stream.write_all(answer.as_bytes());
                }
            }
        }
    });
    true
}

/// Called last, so that a following copy can start right away.
pub fn release_single_instance() {
    let _ = fs::remove_file(socket_path());
}

/// `--quit`: close the running copy and wait for it.
pub fn quit_other_instance() -> bool {
    if !tell("quit") {
        return true;
    }
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        if !tell("ping") {
            return true;
        }
    }
    false
}

// ---- Start at sign-in -----------------------------------------------------

/// How to start this program again: the AppImage file rather than the
/// temporary place it is mounted at.
pub fn own_path() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok())
}

fn autostart_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    base.join("autostart/omen-control.desktop")
}

pub fn autostart_enabled() -> bool {
    autostart_file().exists()
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    let file = autostart_file();
    if !enable {
        return fs::remove_file(file).map_err(|e| e.to_string());
    }
    let exe = own_path().ok_or("the program file was not found")?;
    let exe: String = exe
        .to_string_lossy()
        .chars()
        .flat_map(|c| {
            // Quoting rules of the desktop entry format.
            let escape = matches!(c, '"' | '`' | '$' | '\\').then_some("\\\\").unwrap_or_default();
            escape.chars().chain([c]).chain((c == '%').then_some('%'))
        })
        .collect();
    fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Omen Control\nExec=\"{exe}\" --background\nIcon=omen-control\n"
    );
    fs::write(file, text).map_err(|e| e.to_string())
}

// ---- Odds and ends --------------------------------------------------------

pub fn system_animations() -> bool {
    true
}

/// The light or dark setting of the desktop, if it has one.
pub fn prefers_dark() -> Option<bool> {
    let bus = Connection::session().ok()?;
    let name = "org.freedesktop.portal.Desktop";
    let p = Proxy::new(&bus, name, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings").ok()?;
    let v: zbus::zvariant::OwnedValue = p.call("ReadOne", &("org.freedesktop.appearance", "color-scheme")).ok()?;
    match u32::try_from(v).ok()? {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Text, title and number font: file and position in it. Follows the interface
/// font of the desktop, like GTK apps do.
pub fn fonts() -> Vec<(PathBuf, u32)> {
    let output = |program: &str, args: &[&str]| {
        let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    // Looks like 'Noto Sans 11'
    let chosen = output("gsettings", &["get", "org.gnome.desktop.interface", "font-name"]).unwrap_or_default();
    let chosen = chosen.trim_matches('\'').trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').trim();
    let family = if chosen.is_empty() { "sans-serif".to_string() } else { chosen.replace([':', '-', ','], " ") };
    let find = |style: &str| {
        let found = output("fc-match", &["-f", "%{file}\t%{index}", &format!("{family}{style}")])?;
        let (file, index) = found.split_once('\t')?;
        // The upper half names an instance of a variable font.
        Some((PathBuf::from(file), index.parse::<u32>().ok()? & 0xFFFF))
    };
    let Some(text) = find("") else { return vec![] };
    let title = find(":bold").unwrap_or_else(|| text.clone());
    vec![text.clone(), title, text]
}

pub fn open_link(url: &str) {
    if let Ok(mut c) = Command::new("xdg-open").arg(url).stdin(Stdio::null()).spawn() {
        std::thread::spawn(move || c.wait());
    }
}

/// Returns where the text was saved.
pub fn save_diagnostics(text: &str) -> Result<Option<String>, String> {
    let downloads = Command::new("xdg-user-dir").arg("DOWNLOAD").output().ok();
    let downloads = downloads.map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    let dir = downloads.filter(|d| d.is_absolute() && d.is_dir()).unwrap_or_else(home);
    let path = dir.join("omen-control-diagnostics.txt");
    fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(Some(path.display().to_string()))
}

pub fn error_box(text: &str) {
    eprintln!("{text}");
}
