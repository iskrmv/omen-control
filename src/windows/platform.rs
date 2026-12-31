//! Small Windows helpers: registry, NVML, power, processes, autostart.
use crate::settings::PowerMode;
use crate::wmi::{self, HpBios, Wmi};
use omen_core::board::BoardInfo;
use omen_core::firmware::Firmware;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use windows::core::{s, w, GUID, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---- Machine identity -----------------------------------------------------

fn reg_string(key: PCWSTR, value: PCWSTR) -> String {
    let mut buf = [0u16; 256];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if ok != ERROR_SUCCESS {
        return String::new();
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

pub fn board_info() -> BoardInfo {
    let bios = w!("HARDWARE\\DESCRIPTION\\System\\BIOS");
    BoardInfo {
        manufacturer: reg_string(bios, w!("BaseBoardManufacturer")),
        product: reg_string(bios, w!("SystemProductName")),
        board: reg_string(bios, w!("BaseBoardProduct")),
        bios: reg_string(bios, w!("BIOSVersion")),
        cpu: reg_string(w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w!("ProcessorNameString")),
    }
}

// ---- NVIDIA temperature through NVML --------------------------------------

type Init = unsafe extern "C" fn() -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type Name = unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32;
type Temp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;

struct Nvidia {
    device: *mut c_void,
    read: Temp,
    name: String,
}

impl Nvidia {
    fn open() -> Result<Self, String> {
        unsafe {
            // System32 only: this process is elevated, so a DLL must never be
            // picked up from the folder the app happens to run from.
            let lib = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|_| "No NVIDIA driver was found.")?;
            let find = |name: PCSTR| GetProcAddress(lib, name).ok_or("The NVIDIA driver is too old.");
            let init: Init = std::mem::transmute(find(s!("nvmlInit_v2"))?);
            let by_index: ByIndex = std::mem::transmute(find(s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let name: Name = std::mem::transmute(find(s!("nvmlDeviceGetName"))?);
            let read: Temp = std::mem::transmute(find(s!("nvmlDeviceGetTemperature"))?);
            let check =
                |code: i32| if code == 0 { Ok(()) } else { Err(format!("The NVIDIA driver returned error {code}.")) };
            check(init())?;
            let mut device = std::ptr::null_mut();
            check(by_index(0, &mut device))?;
            let mut buf = [0 as c_char; 96];
            let label = if name(device, buf.as_mut_ptr(), buf.len() as u32) == 0 {
                CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            Ok(Self { device, read, name: label })
        }
    }
    fn temperature(&self) -> Option<f32> {
        let mut t = 0;
        let ok = unsafe { (self.read)(self.device, 0, &mut t) } == 0;
        (ok && (1..=125).contains(&t)).then_some(t as f32)
    }
}

pub struct Gpu {
    nvidia: Option<Nvidia>,
    pub name: String,
    pub message: String,
}

impl Gpu {
    pub fn open() -> Self {
        match Nvidia::open() {
            Ok(n) => Self { name: n.name.clone(), nvidia: Some(n), message: String::new() },
            Err(message) => Self { nvidia: None, name: String::new(), message },
        }
    }
    pub fn temperature(&mut self) -> Option<f32> {
        self.nvidia.as_ref()?.temperature()
    }
    pub fn asleep(&self) -> bool {
        false
    }
    pub fn rest(&mut self) {}
}

// ---- Firmware and processor temperatures ----------------------------------

pub fn init_worker_thread() {
    wmi::init_thread();
}

pub fn open_firmware() -> Result<Box<dyn Firmware>, String> {
    HpBios::open().map(|b| Box::new(b) as Box<dyn Firmware>)
}

/// ACPI thermal zones as (name, °C, known to be good). Some never change.
pub struct CpuSensors(Option<Wmi>);
impl CpuSensors {
    pub fn open() -> Self {
        Self(Wmi::connect("root\\wmi").ok())
    }
    pub fn read(&self) -> Vec<(String, f32, bool)> {
        let zones = self.0.as_ref().map(Wmi::thermal_zones).unwrap_or_default();
        zones.into_iter().map(|(n, t)| (n, t, false)).collect()
    }
}

pub fn system_details() -> String {
    String::new()
}

// ---- Power source, power mode and sleep -----------------------------------

pub fn on_ac() -> Option<bool> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    match s.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Set the same power mode as Settings > System > Power, for the power source
/// in use right now.
pub fn set_power_mode(mode: PowerMode) -> Result<(), String> {
    let id = match mode {
        PowerMode::Unchanged => return Ok(()),
        PowerMode::Efficiency => GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
        PowerMode::Balanced => GUID::zeroed(),
        PowerMode::Performance => GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
    };
    unsafe {
        let lib = LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|e| e.message())?;
        let f =
            GetProcAddress(lib, s!("PowerSetActiveOverlayScheme")).ok_or("This Windows version has no power modes.")?;
        let f: unsafe extern "system" fn(GUID) -> u32 = std::mem::transmute(f);
        match f(id) {
            0 => Ok(()),
            code => Err(format!("Windows refused the power mode (error {code}). It needs the Balanced power plan.")),
        }
    }
}

/// Run `f(true)` before sleep and `f(false)` after waking.
pub fn on_suspend(f: impl Fn(bool) + Send + Sync + 'static) {
    unsafe extern "system" fn callback(context: *const c_void, event: u32, _: *const c_void) -> u32 {
        let f = unsafe { &*(context as *const Box<dyn Fn(bool) + Send + Sync>) };
        match event {
            PBT_APMSUSPEND => f(true),
            PBT_APMRESUMEAUTOMATIC => f(false),
            _ => {}
        }
        0
    }
    // Registered for the life of the process, so both values are leaked.
    let boxed: Box<dyn Fn(bool) + Send + Sync> = Box::new(f);
    let context = Box::into_raw(Box::new(boxed));
    let params =
        Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(callback), Context: context.cast() }));
    let mut handle = std::ptr::null_mut();
    unsafe {
        let _ = PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(params as *mut _ as *mut c_void),
            &mut handle,
        );
    }
}

// ---- Other software that controls the same fans ---------------------------

pub fn conflicting_app() -> Option<String> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        let mut found = None;
        while more && found.is_none() {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
            if name.contains("omencommandcenter") {
                found = Some("OMEN Gaming Hub".to_string());
            } else if name == "omenmon.exe" {
                found = Some("OmenMon".to_string());
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

// ---- Main window ----------------------------------------------------------
// The window is hidden with Win32 directly. If winit hid it, egui would stop
// running and could never be asked to show it again.

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(true);

pub fn set_window(hwnd: isize) {
    WINDOW.store(hwnd, Ordering::Release);
}
static CONTEXT: OnceLock<eframe::egui::Context> = OnceLock::new();

pub fn set_context(ctx: &eframe::egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
}
pub fn repaint() {
    if let Some(ctx) = CONTEXT.get().filter(|_| window_visible()) {
        ctx.request_repaint();
    }
}
pub fn window_hidden() -> bool {
    !VISIBLE.load(Ordering::Acquire)
}
/// Neither hidden nor minimized.
pub fn window_visible() -> bool {
    let hwnd = HWND(WINDOW.load(Ordering::Acquire) as *mut c_void);
    !window_hidden() && !unsafe { IsIconic(hwnd) }.as_bool()
}
/// Called once a second on the UI thread.
///
/// Windows sends no paint messages to a hidden or minimized window, and eframe
/// spins at full speed for as long as a repaint it asked for has not arrived.
/// Delivering one by hand each second answers it and lets the loop sleep.
pub fn settle_window() {
    if window_visible() {
        return;
    }
    let hwnd = HWND(WINDOW.load(Ordering::Acquire) as *mut c_void);
    unsafe {
        if window_hidden() && IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        // Drop the undeliverable request, then answer it directly.
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_VALIDATE | RDW_NOINTERNALPAINT);
        let _ = PostMessageW(Some(hwnd), WM_PAINT, WPARAM(0), LPARAM(0));
    }
}
pub fn show_window(show: bool) {
    let hwnd = HWND(WINDOW.load(Ordering::Acquire) as *mut c_void);
    VISIBLE.store(show, Ordering::Release);
    if hwnd.is_invalid() {
        return;
    }
    unsafe {
        if show {
            let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        } else {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

// ---- One running copy -----------------------------------------------------

const SHOW_EVENT: PCWSTR = w!("Local\\OmenControl.Show");
const QUIT_EVENT: PCWSTR = w!("Local\\OmenControl.Quit");
static QUIT: AtomicBool = AtomicBool::new(false);

/// Returns false when another copy already runs; that copy is asked to show
/// its window unless `quiet`.
pub fn claim_single_instance(quiet: bool) -> bool {
    unsafe {
        let Ok(show) = CreateEventW(None, false, false, SHOW_EVENT) else { return true };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !quiet {
                let _ = SetEvent(show);
            }
            return false;
        }
        on_event(show, || show_window(true));
        if let Ok(quit) = CreateEventW(None, false, false, QUIT_EVENT) {
            on_event(quit, || QUIT.store(true, Ordering::Release));
        }
        true
    }
}

fn on_event(event: HANDLE, f: impl Fn() + Send + 'static) {
    let raw = event.0 as isize;
    std::thread::spawn(move || loop {
        unsafe { WaitForSingleObject(HANDLE(raw as *mut c_void), INFINITE) };
        f();
    });
}

/// The installer asked this copy to close.
pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Acquire)
}

fn event_exists(name: PCWSTR) -> bool {
    unsafe { OpenEventW(EVENT_MODIFY_STATE, false, name) }.map(|h| unsafe { CloseHandle(h) }).is_ok()
}

/// `--quit`: close the running copy and wait for it. Used by the installer.
/// Returns false when a copy is still running afterwards.
pub fn quit_other_instance() -> bool {
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, QUIT_EVENT) {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
            for _ in 0..100 {
                if !event_exists(QUIT_EVENT) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
    !event_exists(SHOW_EVENT)
}

// ---- Start at sign-in -----------------------------------------------------

const TASK: &str = "Omen Control";

fn system32(exe: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join(exe)
}

pub fn install_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into())).join("Omen Control")
}

fn schtasks(args: &[&str]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(system32("schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn autostart_enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_ok()
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    if !enable {
        return schtasks(&["/Delete", "/TN", TASK, "/F"]);
    }
    // The task starts elevated without a prompt, so it must point at a file
    // that only administrators can replace.
    let dir = install_dir();
    let target = dir.join("omen-control.exe");
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !same_file(&current, &target) {
        std::fs::copy(&current, &target).map_err(|e| format!("Could not copy to Program Files: {e}"))?;
    }
    let user = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").unwrap_or_default(),
        std::env::var("USERNAME").map_err(|e| e.to_string())?
    );
    let xml = dir.join("task.xml");
    let text: Vec<u8> =
        std::iter::once(0xFEFFu16).chain(task_xml(&user, &target).encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&xml, text).map_err(|e| e.to_string())?;
    let result = schtasks(&["/Create", "/TN", TASK, "/XML", &xml.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&xml);
    result
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Plain `schtasks /SC ONLOGON` would not start on battery and would be killed
/// after three days, so the full definition is written out.
fn task_xml(user: &str, exe: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (user, exe) = (esc(user), esc(&exe.to_string_lossy()));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--background</Arguments></Exec></Actions>
</Task>"#
    )
}

/// False when "Animation effects" is off in Windows accessibility settings.
pub fn system_animations() -> bool {
    let mut on = windows::core::BOOL(1);
    let _ =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default()) };
    on.as_bool()
}

// ---- Dialogs --------------------------------------------------------------

fn save_dialog(default_name: &str) -> Option<PathBuf> {
    let mut file = [0u16; 1024];
    for (slot, c) in file.iter_mut().zip(default_name.encode_utf16()) {
        *slot = c;
    }
    let mut o = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(WINDOW.load(Ordering::Acquire) as *mut c_void),
        lpstrFilter: w!("Text file\0*.txt\0"),
        lpstrFile: windows::core::PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrDefExt: w!("txt"),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe { GetSaveFileNameW(&mut o) }.as_bool().then(|| {
        let len = file.iter().position(|c| *c == 0).unwrap_or(0);
        PathBuf::from(String::from_utf16_lossy(&file[..len]))
    })
}

/// Returns a message for the user, or nothing when the dialog was cancelled.
pub fn save_diagnostics(text: &str) -> Result<Option<String>, String> {
    let Some(path) = save_dialog("omen-control-diagnostics.txt") else { return Ok(None) };
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(Some(path.display().to_string()))
}

pub fn error_box(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Omen Control"), MB_OK | MB_ICONERROR) };
}

/// Run `f` on the UI thread's message loop, even while the window is hidden.
pub fn every_second(f: extern "system" fn(HWND, u32, usize, u32)) {
    unsafe {
        SetTimer(
            None,
            0,
            1000,
            Some(std::mem::transmute::<
                extern "system" fn(HWND, u32, usize, u32),
                unsafe extern "system" fn(HWND, u32, usize, u32),
            >(f)),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_definition_escapes_names() {
        let xml = task_xml("PC\\A&B", Path::new("C:\\Program Files\\Omen Control\\omen-control.exe"));
        assert!(xml.contains("<UserId>PC\\A&amp;B</UserId>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false<"));
    }
    #[test]
    fn helpers_do_not_crash() {
        println!("{:?}", board_info());
        println!("{:?}", on_ac());
        println!("{:?}", conflicting_app());
        println!("{:?}", Nvidia::open().err());
        on_suspend(|_| {});
    }
}

/// Text, title and number font: file and position in it.
pub fn fonts() -> Vec<(std::path::PathBuf, u32)> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let dir = std::path::PathBuf::from(root).join("Fonts");
    ["segoeui.ttf", "seguisb.ttf", "bahnschrift.ttf"].map(|f| (dir.join(f), 0)).to_vec()
}
