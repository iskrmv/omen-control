//! Owns the fans. Every write to the firmware goes through this state machine.
use crate::board::{BoardInfo, Support};
use crate::firmware::{self as fw, Features, Firmware};
use crate::policy::{FanSettings, Limits, Profile};
use crate::sensors::{hottest, Reading, Tracker};

const KEEPALIVE_SECS: f64 = 30.0;
const BOOST_ON: f32 = 90.0;
const BOOST_OFF: f32 = 80.0;
/// Time the fans get to reach a new target before a mismatch is reported.
const SETTLE_SECS: f64 = 20.0;

/// Readings gathered outside the firmware interface.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// CPU sensors: (name, °C, known to be good).
    pub zones: Vec<(String, f32, bool)>,
    pub gpu_temp: Option<f32>,
    /// The graphics chip is powered down, so it cannot be hot.
    pub gpu_asleep: bool,
}

/// What the UI sees after each poll.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub ready: bool,
    pub can_write: bool,
    pub limits: Option<Limits>,
    pub rpm: Option<[u32; 2]>,
    /// Targets in RPM while this app controls the fans; 0 means firmware.
    pub target_rpm: Option<[u32; 2]>,
    pub cpu_readings: Vec<Reading>,
    pub cpu_temp: Option<f32>,
    /// False while the CPU sensor has not proven that it reacts.
    pub cpu_trusted: bool,
    pub gpu_temp: Option<f32>,
    pub gpu_asleep: bool,
    pub features: Features,
    pub active: Option<FanSettings>,
    pub boost: bool,
    pub message: String,
    pub error: bool,
}

pub struct Controller<F: Firmware> {
    pub fw: F,
    support: Support,
    pub allow_unverified: bool,
    limits: Option<Limits>,
    rpm: Option<[u8; 2]>,
    tracker: Tracker,
    readings: Vec<Reading>,
    gpu_temp: Option<f32>,
    gpu_asleep: bool,
    /// The accepted profile. Kept while paused so it resumes afterwards.
    active: Option<FanSettings>,
    /// True from the first write until the firmware confirmed automatic mode.
    manual: bool,
    releasing: bool,
    sent: [u8; 2],
    sent_at: f64,
    keepalive_at: f64,
    bad_samples: u8,
    boost: bool,
    paused: bool,
    message: String,
    error: bool,
}

impl<F: Firmware> Controller<F> {
    pub fn new(firmware: F, board: &BoardInfo) -> Self {
        Self {
            fw: firmware,
            support: board.support(),
            allow_unverified: false,
            limits: None,
            rpm: None,
            tracker: Tracker::default(),
            readings: vec![],
            gpu_temp: None,
            gpu_asleep: false,
            active: None,
            manual: false,
            releasing: false,
            sent: [0; 2],
            sent_at: 0.0,
            keepalive_at: 0.0,
            bad_samples: 0,
            boost: false,
            paused: false,
            message: "Connecting to the HP firmware…".into(),
            error: false,
        }
    }

    fn say(&mut self, message: impl Into<String>) {
        self.message = message.into();
        self.error = false;
    }
    fn fail(&mut self, message: impl Into<String>) {
        self.message = message.into();
        self.error = true;
    }

    pub fn ready(&self) -> bool {
        self.limits.is_some() && self.rpm.is_some()
    }
    pub fn can_write(&self) -> bool {
        self.ready()
            && match self.support {
                Support::Reference | Support::Known => true,
                Support::Unverified => self.allow_unverified,
                Support::NotHp => false,
            }
    }

    /// The temperature a curve may use: both chips must be readable.
    fn curve_temp(&self) -> Option<f32> {
        match (hottest(&self.readings), self.gpu_temp) {
            (Some((cpu, true)), Some(gpu)) => Some(cpu.max(gpu)),
            (Some((cpu, true)), None) if self.gpu_asleep => Some(cpu),
            _ => None,
        }
    }

    /// Poll the firmware and keep the active profile running. Call every 3 s.
    pub fn tick(&mut self, now: f64, inputs: &Inputs) {
        if self.paused || self.support == Support::NotHp {
            if self.support == Support::NotHp {
                self.fail("This is not an HP laptop, so there is no fan interface to talk to.");
            }
            return;
        }
        // Readings do not depend on the table, so they are shown either way.
        self.sample(inputs);
        if self.limits.is_none() || self.fw.limits_changed() {
            match fw::fan_table(&mut self.fw) {
                Ok(l) => self.limits = Some(l),
                Err(e) => return self.fail(format!("Readings only, fan control is not available: {e}.")),
            }
        }
        if self.ready() && (self.message.starts_with("Connecting") || self.message.starts_with("Readings only")) {
            self.say("The firmware is controlling both fans.");
        }
        if self.releasing {
            // An earlier release failed. Keep trying; no keepalive is sent, so
            // the firmware's own timeout ends manual mode as well.
            self.release();
            return;
        }
        if self.manual && !self.check_health(now) {
            return;
        }
        self.drive(now);
    }

    fn sample(&mut self, inputs: &Inputs) {
        self.rpm = match fw::fan_speed(&mut self.fw) {
            Ok(s) => Some(s),
            Err(e) => {
                if !self.manual {
                    self.fail(format!("Fan speeds could not be read: {e}."));
                }
                None
            }
        };
        self.gpu_temp = inputs.gpu_temp;
        self.gpu_asleep = inputs.gpu_asleep;
        self.readings.clear();
        let (kind, label, input) = match self.support {
            // On 8C78 this byte is known to be the CPU temperature.
            Support::Reference => (fw::CMD_THERMAL, "CPU (firmware)", [0u8; 4]),
            _ => (fw::CMD_TEMPERATURE, "BIOS sensor", [1, 0, 0, 0]),
        };
        let out_len = if kind == fw::CMD_THERMAL { 128 } else { 4 };
        let known_good = self.support == Support::Reference;
        if let Ok(data) = self.fw.query(kind, &input, out_len) {
            let value = data.first().copied().unwrap_or(0) as f32;
            self.readings.extend(self.tracker.update(label, value, known_good));
        }
        for (name, celsius, good) in &inputs.zones {
            self.readings.extend(self.tracker.update(name, *celsius, *good));
        }
    }

    /// Returns false when manual control had to be given up.
    fn check_health(&mut self, now: f64) -> bool {
        let stalled = match self.rpm {
            None => true,
            Some(rpm) => (0..2).any(|i| self.sent[i] > 0 && rpm[i] == 0),
        };
        self.bad_samples = if stalled { self.bad_samples + 1 } else { 0 };
        if self.bad_samples >= 3 {
            self.abandon("A fan stopped reporting its speed");
            return false;
        }
        if now >= self.keepalive_at {
            if let Err(e) = fw::keepalive(&mut self.fw) {
                self.abandon(&format!("Manual mode could not be kept alive: {e}"));
                return false;
            }
            self.keepalive_at = now + KEEPALIVE_SECS;
        }
        true
    }

    /// Bring the fans in line with the active profile.
    fn drive(&mut self, now: f64) {
        let Some(active) = self.active.clone().filter(|a| a.profile != Profile::Auto) else { return };
        if !self.can_write() && !self.manual {
            return;
        }
        let features = self.fw.features();
        if !features.manual && active.profile != Profile::Performance {
            // A saved profile from another kernel or another system.
            self.active = None;
            return self.fail(ONLY_MAX);
        }
        let hot = hottest(&self.readings).map(|h| h.0).into_iter().chain(self.gpu_temp).reduce(f32::max);
        match hot {
            Some(t) if t >= BOOST_ON && !self.boost => {
                self.boost = true;
                self.say("Cooling boost: full speed until temperatures fall below 80 °C.");
            }
            Some(t) if t < BOOST_OFF && self.boost => {
                self.boost = false;
                self.say(format!("{} resumed after the cooling boost.", active.profile.label()));
            }
            _ => {}
        }
        let target = if self.boost { Some((100, 100)) } else { active.targets(self.curve_temp()) };
        let Some((cpu, gpu)) = target else {
            if self.manual {
                self.release();
            }
            if !self.releasing {
                self.say("Waiting for both temperature sensors. The firmware is controlling the fans.");
            }
            return;
        };
        let (cpu, gpu) = match (features.separate, features.single_auto) {
            (false, _) => (cpu.max(gpu).max(1), cpu.max(gpu).max(1)),
            (_, false) => (cpu.max(1), gpu.max(1)),
            _ => (cpu, gpu),
        };
        let limits = self.limits.expect("drive() runs only after discovery");
        let units = [limits.target(0, cpu), limits.target(1, gpu)];
        if self.manual && units == self.sent {
            self.check_response(now);
            return;
        }
        let resumed = !self.manual;
        if let Err(e) = self.write(units, now) {
            self.abandon(&e);
        } else if resumed && !self.boost {
            self.say(format!("{} is active.", active.profile.label()));
        }
    }

    fn check_response(&mut self, now: f64) {
        let Some(rpm) = self.rpm else { return };
        if now - self.sent_at < SETTLE_SECS || self.boost || !self.fw.features().manual {
            return;
        }
        // With one channel for both, the second fan keeps its own distance.
        let fans = if self.fw.features().separate { 2 } else { 1 };
        let off = (0..fans).any(|i| self.sent[i] > 0 && rpm[i].abs_diff(self.sent[i]) > 10);
        if off {
            self.fail("The firmware accepted the request, but the measured speed is not following it.");
        } else if self.error {
            self.say("Fans are following the request.");
        }
    }

    fn write(&mut self, units: [u8; 2], now: f64) -> Result<(), String> {
        // Set first: after any failed step the fans must be released.
        let entering = !self.manual;
        self.manual = true;
        if entering {
            self.bad_samples = 0;
            fw::keepalive(&mut self.fw).map_err(|e| format!("Manual mode was refused: {e}"))?;
            self.keepalive_at = now + KEEPALIVE_SECS;
            fw::clear_maximum(&mut self.fw)
                .map_err(|e| format!("The maximum-speed override could not be cleared: {e}"))?;
        }
        fw::set_fans(&mut self.fw, units).map_err(|e| format!("The fan speed was refused: {e}"))?;
        self.sent = units;
        self.sent_at = now;
        Ok(())
    }

    /// Hand both fans back to the firmware.
    fn release(&mut self) -> bool {
        let cleared = fw::clear_maximum(&mut self.fw);
        let result = fw::set_fans(&mut self.fw, [0, 0]).and(cleared);
        self.sent = [0; 2];
        self.boost = false;
        match result {
            Ok(()) => {
                if self.releasing {
                    self.say("The firmware is controlling both fans again.");
                }
                self.manual = false;
                self.releasing = false;
                true
            }
            Err(e) => {
                self.releasing = true;
                let hint = if self.fw.features().timeout {
                    "Retrying; the firmware also takes over by itself within two minutes."
                } else {
                    "Retrying."
                };
                self.fail(format!("Returning to Auto failed: {e}. {hint}"));
                false
            }
        }
    }

    fn abandon(&mut self, why: &str) {
        self.active = None;
        if self.release() {
            self.fail(format!("{why}. Returned to Auto."));
        }
    }

    /// Reason the given settings cannot be applied right now.
    pub fn blocked(&self, s: &FanSettings) -> Option<&'static str> {
        blocked(&self.status(), s)
    }

    pub fn apply(&mut self, settings: FanSettings, now: f64) -> bool {
        if let Some(reason) = self.blocked(&settings) {
            self.fail(reason);
            return false;
        }
        if settings.profile == Profile::Auto {
            self.active = Some(settings);
            // Written even when this process holds nothing, so Auto also
            // recovers fans left in manual mode by a crash or another tool.
            self.manual = true;
            if self.release() {
                self.say("Auto applied. The firmware is controlling both fans.");
            }
            return true;
        }
        if self.releasing {
            // Start over with the full entry sequence.
            self.releasing = false;
            self.manual = false;
        }
        let label = settings.profile.label();
        self.active = Some(settings);
        self.error = false;
        self.message.clear();
        self.drive(now);
        if self.active.is_some() && !self.error && !self.boost {
            self.say(format!("{label} applied. Measured speeds update every 3 seconds."));
        }
        self.active.is_some()
    }

    /// Resume a saved profile at startup. Unlike `apply`, waits for sensors.
    pub fn restore(&mut self, settings: FanSettings) {
        if settings.valid() {
            self.active = Some(settings);
        }
    }

    /// Before sleep, shutdown or switching the service off.
    pub fn pause(&mut self) {
        self.paused = true;
        if self.manual {
            self.release();
        }
        self.rpm = None;
    }
    pub fn resume(&mut self) {
        self.paused = false;
        self.bad_samples = 0;
    }

    pub fn status(&self) -> Status {
        let cpu = hottest(&self.readings);
        Status {
            ready: self.ready(),
            can_write: self.can_write(),
            limits: self.limits,
            rpm: self.rpm.map(|r| r.map(|v| v as u32 * 100)),
            target_rpm: (self.manual && !self.releasing).then(|| self.sent.map(|v| v as u32 * 100)),
            cpu_readings: self.readings.clone(),
            cpu_temp: cpu.map(|c| c.0),
            cpu_trusted: cpu.is_some_and(|c| c.1),
            gpu_temp: self.gpu_temp,
            gpu_asleep: self.gpu_asleep,
            features: self.fw.features(),
            active: self.active.clone(),
            boost: self.boost,
            message: self.message.clone(),
            error: self.error,
        }
    }
}

const ONLY_MAX: &str =
    "On this laptop the Linux driver offers only Auto and Performance. Newer kernels support more models.";

/// Shared by the controller and the UI, so the button and the rule agree.
pub fn blocked(s: &Status, settings: &FanSettings) -> Option<&'static str> {
    if !s.ready {
        return Some("The firmware fan interface is not available.");
    }
    if !s.can_write {
        return Some("Fan control is locked because this board is not on the supported list.");
    }
    if !settings.valid() {
        return Some("These settings are not valid.");
    }
    if !s.features.manual && !matches!(settings.profile, Profile::Auto | Profile::Performance) {
        return Some(ONLY_MAX);
    }
    if settings.profile == Profile::Curve {
        if s.cpu_temp.is_none() || (s.gpu_temp.is_none() && !s.gpu_asleep) {
            return Some("The curve needs both a CPU and a GPU temperature.");
        }
        if !s.cpu_trusted {
            return Some("The CPU sensor has not changed yet, so it may be stuck. The curve unlocks once it moves.");
        }
    }
    None
}

impl<F: Firmware> Drop for Controller<F> {
    fn drop(&mut self) {
        if self.manual {
            self.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firmware::Simulator;

    fn board(id: &str) -> BoardInfo {
        BoardInfo { manufacturer: "HP".into(), board: id.into(), ..Default::default() }
    }
    fn gpu(t: f32) -> Inputs {
        Inputs { gpu_temp: Some(t), ..Default::default() }
    }
    fn set(profile: Profile) -> FanSettings {
        FanSettings { profile, ..Default::default() }
    }
    fn start(id: &str) -> Controller<Simulator> {
        let mut c = Controller::new(Simulator::default(), &board(id));
        c.tick(0.0, &gpu(50.0));
        c
    }
    fn writes(c: &Controller<Simulator>) -> Vec<u32> {
        c.fw.calls
            .iter()
            .map(|x| x.0)
            .filter(|k| [fw::CMD_KEEPALIVE, fw::CMD_MAX_FAN, fw::CMD_FAN_TARGET].contains(k))
            .collect()
    }

    #[test]
    fn startup_is_read_only() {
        let mut c = start("8C78");
        for i in 1..50 {
            c.tick(i as f64 * 3.0, &gpu(99.0));
        }
        assert!(c.status().ready);
        assert!(writes(&c).is_empty());
    }

    #[test]
    fn manual_apply_keepalive_and_drop() {
        let mut c = start("8C78");
        assert!(c.apply(FanSettings { cpu: 50, gpu: 1, ..set(Profile::Manual) }, 0.0));
        assert_eq!(writes(&c), [fw::CMD_KEEPALIVE, fw::CMD_MAX_FAN, fw::CMD_FAN_TARGET]);
        assert_eq!(c.fw.target, [30, 23]);
        c.fw.calls.clear();
        for i in 1..=40 {
            c.tick(i as f64 * 3.0, &gpu(50.0));
        }
        assert_eq!(writes(&c), [fw::CMD_KEEPALIVE; 4]); // 120 s
    }

    #[test]
    fn unverified_board_needs_opt_in() {
        let mut c = start("FFFF");
        assert!(!c.apply(set(Profile::Performance), 0.0));
        assert!(writes(&c).is_empty());
        c.allow_unverified = true;
        assert!(c.apply(set(Profile::Performance), 0.0));
        assert_eq!(c.fw.target, [60, 63]);
    }

    #[test]
    fn other_vendors_are_never_touched() {
        let info = BoardInfo { manufacturer: "Dell Inc.".into(), board: "8C78".into(), ..Default::default() };
        let mut c = Controller::new(Simulator::default(), &info);
        c.allow_unverified = true;
        c.tick(0.0, &gpu(50.0));
        assert!(!c.apply(set(Profile::Eco), 0.0));
        assert!(c.fw.calls.is_empty());
    }

    #[test]
    fn stalled_fan_returns_to_auto() {
        let mut c = start("8C78");
        c.apply(set(Profile::Eco), 0.0);
        c.fw.stalled = true;
        for i in 1..=3 {
            c.tick(i as f64 * 3.0, &gpu(50.0));
        }
        assert_eq!(c.fw.target, [0, 0]);
        assert!(c.status().active.is_none() && c.status().error);
    }

    #[test]
    fn failed_write_releases() {
        let mut c = start("8C78");
        c.fw.fail = Some(fw::CMD_FAN_TARGET);
        assert!(!c.apply(set(Profile::Eco), 0.0));
        assert!(c.releasing);
        c.fw.fail = None;
        c.tick(3.0, &gpu(50.0));
        assert!(!c.manual && !c.releasing);
        assert_eq!(c.fw.target, [0, 0]);
    }

    #[test]
    fn failed_release_never_sends_keepalive() {
        let mut c = start("8C78");
        c.apply(set(Profile::Eco), 0.0);
        c.fw.fail = Some(fw::CMD_MAX_FAN);
        c.apply(set(Profile::Auto), 1.0);
        c.fw.calls.clear();
        for i in 1..60 {
            c.tick(i as f64 * 3.0, &gpu(50.0));
        }
        assert!(!writes(&c).contains(&fw::CMD_KEEPALIVE));
    }

    #[test]
    fn boost_overrides_and_recovers() {
        let mut c = start("8C78");
        c.apply(set(Profile::Eco), 0.0);
        assert_eq!(c.fw.target, [20, 23]);
        c.tick(3.0, &gpu(91.0));
        assert_eq!(c.fw.target, [60, 63]);
        c.tick(6.0, &gpu(85.0));
        assert_eq!(c.fw.target, [60, 63]);
        c.tick(9.0, &gpu(79.0));
        assert_eq!(c.fw.target, [20, 23]);
    }

    #[test]
    fn curve_waits_for_sensors_and_comes_back() {
        let mut c = start("8C78");
        assert!(c.apply(set(Profile::Curve), 0.0));
        c.tick(3.0, &gpu(75.0));
        assert_eq!(c.fw.target, [45, 47]);
        c.tick(6.0, &Inputs::default());
        assert_eq!(c.fw.target, [0, 0]);
        c.tick(9.0, &gpu(75.0));
        assert_eq!(c.fw.target, [45, 47]);
    }

    #[test]
    fn curve_refuses_unproven_cpu_sensor() {
        let mut c = start("8BD4");
        assert!(!c.apply(set(Profile::Curve), 0.0));
        c.fw.temp += 2.0;
        c.tick(3.0, &gpu(50.0));
        assert!(c.apply(set(Profile::Curve), 3.0));
    }

    #[test]
    fn sleep_releases_then_resumes() {
        let mut c = start("8C78");
        c.apply(set(Profile::Performance), 0.0);
        c.pause();
        assert_eq!(c.fw.target, [0, 0]);
        c.fw.calls.clear();
        c.tick(3.0, &gpu(50.0));
        assert!(c.fw.calls.is_empty());
        c.resume();
        c.tick(6.0, &gpu(50.0));
        assert_eq!(c.fw.target, [60, 63]);
    }

    #[test]
    fn auto_recovers_fans_left_by_another_process() {
        let mut c = start("8C78");
        c.fw.target = [60, 63];
        assert!(c.apply(set(Profile::Auto), 0.0));
        assert_eq!(c.fw.target, [0, 0]);
    }

    #[test]
    fn padded_write_fallback() {
        let mut c = start("8C78");
        c.fw.needs_padding = true;
        assert!(c.apply(set(Profile::Performance), 0.0));
        assert_eq!(c.fw.target, [60, 63]);
    }

    #[test]
    fn saved_profile_resumes_after_discovery() {
        let mut c = Controller::new(Simulator::default(), &board("8C78"));
        c.restore(set(Profile::Performance));
        c.tick(0.0, &gpu(50.0));
        assert_eq!(c.fw.target, [60, 63]);
    }
}
