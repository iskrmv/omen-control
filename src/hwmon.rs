//! Fan access on Linux through the kernel's `hp-wmi` driver.
//!
//! The driver appears as a hwmon device called "hp":
//!   fan1_input, fan2_input   measured RPM, readable by everyone
//!   pwm1_enable              0 full speed, 1 manual, 2 automatic
//!   pwm1, pwm2               0 to 255, share of the maximum speed
//!
//! What exists depends on kernel and board. `pwm1` came with Linux 7.0, `pwm2`
//! later, and only for boards the driver lists. Everything else can at most be
//! switched between automatic and full speed.
//!
//! While manual, the driver repeats the request every 90 seconds by itself.
//! Unlike on Windows, fans therefore do NOT return to automatic when this app
//! dies. `Writer` runs in a separate root process that takes care of that.
use crate::firmware::*;
use std::fs;
use std::path::{Path, PathBuf};

/// Where the kernel shows its devices.
pub fn sys() -> PathBuf {
    #[cfg(feature = "test-hooks")]
    if let Some(dir) = std::env::var_os("OMEN_TEST_SYS") {
        return dir.into();
    }
    "/sys".into()
}

#[derive(Clone, Debug)]
pub struct Device {
    dir: PathBuf,
}

impl Device {
    /// `sys` is `/sys`, except in tests.
    pub fn find(sys: &Path) -> Option<Self> {
        let mut dirs: Vec<_> = fs::read_dir(sys.join("class/hwmon")).ok()?.flatten().map(|e| e.path()).collect();
        dirs.sort();
        dirs.into_iter()
            .find(|d| {
                fs::read_to_string(d.join("name")).is_ok_and(|n| n.trim() == "hp") && d.join("pwm1_enable").exists()
            })
            .map(|dir| Self { dir })
    }
    fn read(&self, file: &str) -> Option<u32> {
        fs::read_to_string(self.dir.join(file)).ok()?.trim().parse().ok()
    }
    fn write(&self, file: &str, value: u32) -> Result<(), String> {
        fs::write(self.dir.join(file), value.to_string()).map_err(|e| format!("{file}: {e}"))
    }
    fn has(&self, file: &str) -> bool {
        self.dir.join(file).exists()
    }
}

/// The only code that changes anything. Runs as root, in the helper.
pub struct Writer(Device);

impl Writer {
    pub fn new(device: Device) -> Self {
        Self(device)
    }

    /// One command per line: `auto`, `max`, `manual <cpu> <gpu>`, `alive`.
    pub fn run(&self, line: &str) -> Result<(), String> {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        match words[..] {
            ["auto"] => self.0.write("pwm1_enable", 2),
            ["max"] => self.0.write("pwm1_enable", 0),
            ["alive"] => match self.0.read("pwm1_enable") {
                // Drivers before 7.0 do not repeat this, and the firmware
                // forgets it after two minutes.
                Some(0) => self.0.write("pwm1_enable", 0),
                Some(_) => Ok(()),
                None => Err("the fan driver is gone".into()),
            },
            ["manual", cpu, gpu] => {
                let level = |w: &str| w.parse::<u8>().map(u32::from).map_err(|_| "bad speed".to_string());
                let (cpu, gpu) = (level(cpu)?, level(gpu)?);
                if self.0.read("pwm1_enable") != Some(1) {
                    self.0.write("pwm1_enable", 1)?;
                }
                if self.0.has("pwm2") {
                    self.0.write("pwm1", cpu)?;
                    self.0.write("pwm2", gpu)
                } else {
                    self.0.write("pwm1", cpu.max(gpu))
                }
            }
            _ => Err("unknown command".into()),
        }
    }
}

/// Connection to a `Writer`, normally in another process.
pub trait Link {
    fn send(&mut self, line: &str) -> Result<(), String>;
}

type Connect = Box<dyn FnMut() -> Result<Box<dyn Link>, String>>;

/// Translates the firmware commands the controller uses into hwmon files.
pub struct Fans {
    device: Device,
    connect: Connect,
    link: Option<Box<dyn Link>>,
    /// Maximum speeds (x100 RPM) that agree with everything seen so far.
    candidates: Vec<u8>,
    /// Highest speed seen at full scale, a good guess until then.
    top: Option<u8>,
    changed: bool,
}

/// Used until the real maximum is known, which takes one reading of a fan that
/// is turning. Requests are shares of the maximum, so control works regardless.
const ASSUMED_MAX: u8 = 60;

impl Fans {
    pub fn new(device: Device, connect: Connect) -> Self {
        Self { device, connect, link: None, candidates: (20..=100).collect(), top: None, changed: false }
    }

    fn max(&self) -> u8 {
        match self.candidates[..] {
            [only] => only,
            _ => self.top.unwrap_or(ASSUMED_MAX),
        }
    }

    /// The driver does not tell the maximum, but reports the same speed twice:
    /// as RPM and as a share of the maximum. Together they give it away.
    fn learn(&mut self) {
        if self.candidates.len() == 1 {
            return;
        }
        let before = self.device.read("fan1_input");
        let (Some(pwm), Some(rpm)) = (self.device.read("pwm1"), before) else { return };
        // A changed speed means the two readings do not belong together.
        if rpm < 1000 || self.device.read("fan1_input") != before {
            return;
        }
        let units = rpm / 100;
        if pwm >= 255 {
            // Full scale says only that the maximum was reached or exceeded.
            if (20..=100).contains(&units) && self.top.is_none_or(|t| units as u8 > t) {
                self.top = Some(units as u8);
                self.changed = true;
            }
            return;
        }
        self.candidates.retain(|m| units * 255 / *m as u32 == pwm);
        if self.candidates.is_empty() {
            self.candidates = (20..=100).collect();
        }
        self.changed |= self.candidates.len() == 1;
    }

    fn send(&mut self, line: &str) -> Result<(), FwError> {
        if self.link.is_none() {
            self.link = Some((self.connect)().map_err(FwError::Final)?);
        }
        let result = self.link.as_mut().unwrap().send(line);
        if result.is_err() {
            self.link = None; // reconnect next time
        }
        result.map_err(FwError::Final)
    }
}

impl Firmware for Fans {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> Result<Vec<u8>, FwError> {
        let mut out = vec![0u8; out_len];
        match kind {
            CMD_FAN_SPEED => {
                let cpu = self.device.read("fan1_input");
                let gpu = self.device.read("fan2_input").or(cpu);
                let (Some(cpu), Some(gpu)) = (cpu, gpu) else {
                    return Err(FwError::Final("the hp-wmi driver reports no fan speed".into()));
                };
                (out[0], out[1]) = ((cpu / 100).min(255) as u8, (gpu / 100).min(255) as u8);
                self.learn();
            }
            CMD_FAN_TABLE => {
                let max = self.max();
                // The driver raises requests to the true minimum by itself.
                let min = (max as u32 * 30 / 100) as u8;
                out[0] = 2;
                out[2..8].copy_from_slice(&[min, min, 1, max, max, 1]);
                self.changed = false;
            }
            // Reaches the helper, which asks for permission the first time.
            CMD_KEEPALIVE => self.send("alive")?,
            // Part of every mode change in the driver.
            CMD_MAX_FAN => {}
            CMD_FAN_TARGET => match (input[0], input[1]) {
                // No need for root when the driver is automatic already.
                (0, 0) if self.link.is_none() && self.device.read("pwm1_enable") == Some(2) => {}
                (0, 0) => self.send("auto")?,
                _ if !self.device.has("pwm1") => self.send("max")?,
                (cpu, gpu) => {
                    // Rounded up, because the driver rounds down.
                    let max = self.max() as u32;
                    let pwm = |units: u8| (units as u32 * 255).div_ceil(max).min(255);
                    self.send(&format!("manual {} {}", pwm(cpu), pwm(gpu)))?
                }
            },
            _ => return Err(FwError::Firmware(3)),
        }
        Ok(out)
    }

    fn features(&self) -> Features {
        Features {
            manual: self.device.has("pwm1"),
            separate: self.device.has("pwm2"),
            single_auto: false,
            timeout: false,
        }
    }

    fn limits_changed(&mut self) -> bool {
        self.changed
    }
}

/// Temperatures of the processor, from the drivers made for it.
pub fn cpu_temperatures(sys: &Path) -> Vec<(String, f32)> {
    temperatures(sys, &["coretemp", "k10temp", "zenpower"], &["Package id 0", "Tctl", "Tdie"])
}

/// Temperature of an AMD graphics card: the hottest one, if there are several.
pub fn amd_gpu_temperature(sys: &Path) -> Option<f32> {
    temperatures(sys, &["amdgpu"], &["edge"]).into_iter().map(|t| t.1).reduce(f32::max)
}

fn temperatures(sys: &Path, drivers: &[&str], labels: &[&str]) -> Vec<(String, f32)> {
    let text = |p: PathBuf| fs::read_to_string(p).map(|s| s.trim().to_string()).ok();
    let mut found = vec![];
    for dir in fs::read_dir(sys.join("class/hwmon")).into_iter().flatten().flatten().map(|e| e.path()) {
        let Some(driver) = text(dir.join("name")).filter(|n| drivers.contains(&n.as_str())) else { continue };
        for i in 1..=4 {
            let Some(label) = text(dir.join(format!("temp{i}_label"))) else { continue };
            let value = text(dir.join(format!("temp{i}_input"))).and_then(|v| v.parse::<f32>().ok());
            if let (true, Some(v)) = (labels.contains(&label.as_str()), value) {
                found.push((format!("{driver} {label}"), v / 1000.0));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::BoardInfo;
    use crate::controller::{blocked, Controller, Inputs};
    use crate::policy::{FanSettings, Profile};
    use std::cell::Cell;
    use std::rc::Rc;

    /// A directory that looks like /sys on an HP laptop.
    struct Sys(PathBuf);
    impl Sys {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let root = std::env::temp_dir().join(format!("omen-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let s = Self(root);
            fs::create_dir_all(s.hp()).unwrap();
            s.set("name", "hp\n");
            for (f, v) in files {
                s.set(f, v);
            }
            s
        }
        fn hp(&self) -> PathBuf {
            self.0.join("class/hwmon/hwmon3")
        }
        fn set(&self, file: &str, v: &str) {
            fs::write(self.hp().join(file), v).unwrap();
        }
        fn get(&self, file: &str) -> String {
            fs::read_to_string(self.hp().join(file)).unwrap().trim().into()
        }
        fn fans(&self) -> (Fans, Rc<Cell<u32>>) {
            struct Direct(Writer);
            impl Link for Direct {
                fn send(&mut self, l: &str) -> Result<(), String> {
                    self.0.run(l)
                }
            }
            let asked = Rc::new(Cell::new(0));
            let (count, device) = (asked.clone(), Device::find(&self.0).unwrap());
            let d = device.clone();
            let connect: Connect = Box::new(move || {
                count.set(count.get() + 1);
                Ok(Box::new(Direct(Writer::new(d.clone()))) as Box<dyn Link>)
            });
            (Fans::new(device, connect), asked)
        }
    }
    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const FULL: &[(&str, &str)] =
        &[("fan1_input", "2500"), ("fan2_input", "2700"), ("pwm1_enable", "2"), ("pwm1", "115"), ("pwm2", "125")];
    fn board() -> BoardInfo {
        BoardInfo { manufacturer: "HP".into(), board: "8BA9".into(), ..Default::default() }
    }
    fn inputs() -> Inputs {
        Inputs { zones: vec![("coretemp".into(), 50.0, true)], gpu_temp: Some(45.0), ..Default::default() }
    }
    fn set(profile: Profile) -> FanSettings {
        FanSettings { profile, ..Default::default() }
    }

    #[test]
    fn learns_the_maximum_from_paired_readings() {
        for max in 30..=70u32 {
            let s = Sys::new(&format!("learn{max}"), FULL);
            let (mut f, _) = s.fans();
            for units in [22, 25, 28] {
                s.set("fan1_input", &(units * 100).to_string());
                s.set("pwm1", &(units * 255 / max).to_string());
                fan_speed(&mut f).unwrap();
            }
            assert_eq!(f.max() as u32, max);
        }
    }

    #[test]
    fn requests_survive_the_rounding_in_the_driver() {
        let s = Sys::new("round", FULL);
        let (mut f, _) = s.fans();
        for max in 30..=70u8 {
            f.candidates = vec![max];
            for units in 1..=max {
                set_fans(&mut f, [units, units]).unwrap();
                let pwm: u32 = s.get("pwm1").parse().unwrap();
                assert_eq!(pwm * max as u32 / 255, units as u32, "max {max}");
            }
        }
    }

    #[test]
    fn reading_and_auto_need_no_root() {
        let s = Sys::new("noroot", FULL);
        let (f, asked) = s.fans();
        let mut c = Controller::new(f, &board());
        c.allow_unverified = true;
        for i in 0..20 {
            c.tick(i as f64 * 3.0, &inputs());
        }
        assert!(c.apply(set(Profile::Auto), 60.0));
        assert_eq!(asked.get(), 0);
        assert!(c.apply(set(Profile::Performance), 61.0));
        assert_eq!((asked.get(), s.get("pwm1_enable"), s.get("pwm1")), (1, "1".into(), "255".into()));
        drop(c);
        assert_eq!(s.get("pwm1_enable"), "2");
    }

    #[test]
    fn manual_zero_is_the_minimum_not_auto() {
        let s = Sys::new("zero", FULL);
        let (f, _) = s.fans();
        let mut c = Controller::new(f, &board());
        c.tick(0.0, &inputs());
        assert!(c.apply(FanSettings { cpu: 0, gpu: 100, ..set(Profile::Manual) }, 0.0));
        assert_ne!(s.get("pwm1"), "0");
        assert_eq!(s.get("pwm2"), "255");
    }

    #[test]
    fn one_channel_drives_both_fans_with_the_higher_request() {
        let s = Sys::new("single", &FULL[..4]);
        let (f, _) = s.fans();
        let mut c = Controller::new(f, &board());
        c.tick(0.0, &inputs());
        assert!(c.apply(FanSettings { cpu: 40, gpu: 100, ..set(Profile::Manual) }, 0.0));
        assert_eq!(s.get("pwm1"), "255");
    }

    #[test]
    fn board_without_manual_speeds_offers_auto_and_performance() {
        let s = Sys::new("basic", &FULL[..3]);
        let (f, _) = s.fans();
        let mut c = Controller::new(f, &board());
        c.tick(0.0, &inputs());
        for p in [Profile::Eco, Profile::Manual, Profile::Curve] {
            assert!(blocked(&c.status(), &set(p)).is_some());
            assert!(!c.apply(set(p), 0.0));
            c.restore(set(p));
            c.tick(3.0, &inputs());
            assert_eq!(s.get("pwm1_enable"), "2", "{p:?}");
        }
        assert!(c.apply(set(Profile::Performance), 6.0));
        assert_eq!(s.get("pwm1_enable"), "0");
        assert!(c.apply(set(Profile::Auto), 9.0));
        assert_eq!(s.get("pwm1_enable"), "2");
    }

    #[test]
    fn refused_permission_asks_once_and_changes_nothing() {
        let s = Sys::new("refused", FULL);
        let (mut f, _) = s.fans();
        let asked = Rc::new(Cell::new(0));
        let n = asked.clone();
        f.connect = Box::new(move || {
            n.set(n.get() + 1);
            Err("permission was not given".into())
        });
        let mut c = Controller::new(f, &board());
        c.tick(0.0, &inputs());
        assert!(!c.apply(set(Profile::Performance), 0.0));
        for i in 1..20 {
            c.tick(i as f64 * 3.0, &inputs());
        }
        assert_eq!((asked.get(), s.get("pwm1_enable")), (1, "2".into()));
        assert!(c.status().message.contains("permission"));
    }

    #[test]
    fn writer_rejects_everything_else() {
        let s = Sys::new("writer", FULL);
        let w = Writer::new(Device::find(&s.0).unwrap());
        for bad in ["", "manual", "manual 1", "manual 256 1", "manual -1 1", "manual 1 2 3", "AUTO", "../x", "max 1"] {
            assert!(w.run(bad).is_err(), "{bad}");
        }
        assert_eq!((s.get("pwm1_enable"), s.get("pwm1")), ("2".into(), "115".into()));
    }

    #[test]
    fn finds_the_right_sensors() {
        let s = Sys::new("temps", FULL);
        let dir = s.0.join("class/hwmon/hwmon5");
        fs::create_dir_all(&dir).unwrap();
        for (f, v) in [("name", "coretemp"), ("temp1_label", "Package id 0"), ("temp1_input", "61000")] {
            fs::write(dir.join(f), v).unwrap();
        }
        for (f, v) in [("temp2_label", "Core 0"), ("temp2_input", "99000")] {
            fs::write(dir.join(f), v).unwrap();
        }
        assert_eq!(cpu_temperatures(&s.0), [("coretemp Package id 0".to_string(), 61.0)]);
        assert_eq!(amd_gpu_temperature(&s.0), None);
    }
}
