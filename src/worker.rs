//! Background thread that owns the fan controller. The UI only sends commands
//! and reads snapshots, so a slow firmware call never freezes the window.
use crate::platform::{self, CpuSensors, Gpu};
use crate::settings::{PowerSettings, Settings};
use omen_core::board::BoardInfo;
use omen_core::controller::{Controller, Inputs, Status};
use omen_core::firmware::{Features, Firmware, FwError, Simulator};
use omen_core::policy::{FanSettings, Profile};
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(3);
pub const HISTORY_SECS: f64 = 60.0;

pub enum Command {
    Apply(FanSettings),
    /// Switch profile, keeping the accepted slider and curve values.
    Profile(Profile),
    Power(PowerSettings),
    Service(bool),
    Unlock(bool),
    /// Display preferences; fan-related fields are ignored.
    Prefs(Settings),
    Suspend(Sender<()>),
    Resume,
    Quit,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub status: Status,
    /// (seconds, cpu rpm, gpu rpm)
    pub history: VecDeque<(f64, Option<[u32; 2]>)>,
    pub now: f64,
    pub on_ac: Option<bool>,
    pub gpu_name: String,
    pub gpu_message: String,
    pub conflict: Option<String>,
    pub power_message: String,
    pub raw: BTreeMap<u32, String>,
    pub save_error: String,
    pub omen_key: bool,
    pub check_updates: bool,
    pub service: bool,
    /// For a window that is opened later.
    pub settings: Option<Settings>,
    /// Increases whenever a profile was accepted.
    pub accepted: u32,
}

#[derive(Clone)]
pub struct Handle {
    tx: Sender<Command>,
    pub state: Arc<Mutex<Snapshot>>,
}

impl Handle {
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// Release the fans and wait until it is done, or two seconds pass.
    pub fn suspend(&self) {
        let (tx, rx) = channel();
        self.send(Command::Suspend(tx));
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

/// Keeps the last raw reply of every command for the diagnostics file.
struct Recorder {
    inner: Backend,
    raw: BTreeMap<u32, String>,
}

impl Firmware for Recorder {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> Result<Vec<u8>, FwError> {
        let result = self.inner.query(kind, input, out_len);
        let text = match &result {
            Ok(d) => d.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
            Err(e) => format!("error: {e}"),
        };
        self.raw.insert(kind, text);
        result
    }
    fn features(&self) -> Features {
        self.inner.features()
    }
    fn limits_changed(&mut self) -> bool {
        self.inner.limits_changed()
    }
}

/// Real firmware, the demo simulator, or a stand-in that explains the failure.
enum Backend {
    Hp(Box<dyn Firmware>),
    Demo(Simulator),
    Missing(String),
}

impl Firmware for Backend {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> Result<Vec<u8>, FwError> {
        match self {
            Backend::Hp(b) => b.query(kind, input, out_len),
            Backend::Demo(s) => s.query(kind, input, out_len),
            Backend::Missing(why) => Err(FwError::Final(why.clone())),
        }
    }
    fn features(&self) -> Features {
        match self {
            Backend::Hp(b) => b.features(),
            _ => Features::default(),
        }
    }
    fn limits_changed(&mut self) -> bool {
        match self {
            Backend::Hp(b) => b.limits_changed(),
            _ => false,
        }
    }
}

struct Worker {
    controller: Controller<Recorder>,
    settings: Settings,
    saved: Settings,
    state: Arc<Mutex<Snapshot>>,
    snap: Snapshot,
    started: Instant,
    cpu: Option<CpuSensors>,
    gpu: Option<Gpu>,
    last_ac: Option<bool>,
    ticks: u32,
    demo: bool,
    wake_ui: Box<dyn Fn() + Send>,
}

pub fn spawn(
    demo: bool,
    board: BoardInfo,
    settings: Settings,
    wake_ui: impl Fn() + Send + 'static,
) -> (Handle, std::thread::JoinHandle<()>) {
    let (tx, rx) = channel();
    let state = Arc::new(Mutex::new(Snapshot { service: settings.service, ..Default::default() }));
    let handle = Handle { tx, state: state.clone() };
    let thread = std::thread::spawn(move || {
        let (backend, gpu, cpu) = if demo {
            (Backend::Demo(Simulator::default()), None, None)
        } else {
            platform::init_worker_thread();
            let backend = platform::open_firmware().map_or_else(Backend::Missing, Backend::Hp);
            (backend, Some(Gpu::open()), Some(CpuSensors::open()))
        };
        let mut controller = Controller::new(Recorder { inner: backend, raw: BTreeMap::new() }, &board);
        controller.allow_unverified = !board.board.is_empty() && settings.unlocked_board == board.board;
        // The Linux driver has its own list of boards and offers nothing else.
        controller.allow_unverified |= cfg!(target_os = "linux");
        if settings.fans.profile != Profile::Auto {
            controller.restore(settings.fans.clone());
        }
        if !settings.service {
            controller.pause();
        }
        let snap = Snapshot { service: settings.service, ..Default::default() };
        Worker {
            controller,
            saved: settings.clone(),
            settings,
            state,
            snap,
            started: Instant::now(),
            cpu,
            gpu,
            last_ac: None,
            ticks: 0,
            demo,
            wake_ui: Box::new(wake_ui),
        }
        .run(rx, &board);
    });
    (handle, thread)
}

impl Worker {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn run(mut self, rx: Receiver<Command>, board: &BoardInfo) {
        let mut suspended = false;
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                if self.settings.service && !suspended {
                    self.poll();
                }
                self.publish();
                next = Instant::now() + POLL;
            }
            match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Command::Apply(s)) => self.apply(s),
                Ok(Command::Profile(profile)) => {
                    let s = FanSettings { profile, ..self.settings.fans.clone() };
                    self.apply(s);
                }
                Ok(Command::Power(p)) => {
                    self.settings.power = p;
                    self.last_ac = None; // evaluate the new rules right away
                    self.follow_power();
                }
                Ok(Command::Service(on)) => {
                    self.settings.service = on;
                    self.snap.service = on;
                    if on {
                        self.controller.resume();
                        next = Instant::now();
                    } else {
                        self.controller.pause();
                        self.snap.history.clear();
                    }
                }
                Ok(Command::Unlock(on)) => {
                    self.controller.allow_unverified = on;
                    self.settings.unlocked_board = if on { board.board.clone() } else { String::new() };
                    if !on && self.controller.status().target_rpm.is_some() {
                        self.controller.pause();
                        self.controller.resume();
                    }
                }
                Ok(Command::Prefs(p)) => {
                    self.settings.fahrenheit = p.fahrenheit;
                    self.settings.theme = p.theme;
                    self.settings.colors = p.colors;
                    self.settings.animate = p.animate;
                    self.settings.omen_key = p.omen_key;
                    self.settings.check_updates = p.check_updates;
                }
                Ok(Command::Suspend(done)) => {
                    suspended = true;
                    self.controller.pause();
                    let _ = done.send(());
                }
                Ok(Command::Resume) => {
                    suspended = false;
                    if self.settings.service {
                        self.controller.resume();
                    }
                    next = Instant::now() + Duration::from_secs(2);
                }
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return, // Drop releases the fans
                Err(RecvTimeoutError::Timeout) => continue,
            }
            self.publish();
        }
    }

    fn apply(&mut self, s: FanSettings) {
        if !self.settings.service {
            return;
        }
        let now = self.now();
        if self.controller.apply(s.clone(), now) {
            self.settings.fans = s;
            self.snap.accepted += 1;
        }
    }

    fn poll(&mut self) {
        self.ticks += 1;
        let mut inputs = Inputs::default();
        if self.ticks == 1 {
            // Read-only queries whose answers differ between models. Only used
            // in the diagnostics file.
            for (kind, first) in [(0x23, 1), (0x28, 0), (0x2A, 0), (0x2C, 0)] {
                let _ = self.controller.fw.query(kind, &[first, 0, 0, 0], if kind == 0x23 { 4 } else { 128 });
            }
        }
        if let Backend::Demo(sim) = &mut self.controller.fw.inner {
            sim.advance();
            inputs.gpu_temp = Some((sim.temp - 8.0).round());
        }
        if let Some(c) = &self.cpu {
            inputs.zones = c.read();
        }
        // Reading NVML keeps the discrete GPU awake. Skip it when nobody is
        // looking and the firmware is in charge anyway.
        let controlling = self.settings.fans.profile != Profile::Auto || self.controller.status().target_rpm.is_some();
        if let Some(gpu) = &mut self.gpu {
            if controlling || platform::window_visible() {
                inputs.gpu_temp = gpu.temperature();
            } else {
                gpu.rest();
            }
            inputs.gpu_asleep = gpu.asleep();
        }
        if !self.demo && self.ticks % 10 == 1 {
            self.snap.conflict = platform::conflicting_app();
        }
        let now = self.now();
        self.controller.tick(now, &inputs);
        self.follow_power();
        let rpm = self.controller.status().rpm;
        self.snap.history.push_back((now, rpm));
        while self.snap.history.front().is_some_and(|h| now - h.0 > HISTORY_SECS + 4.0) {
            self.snap.history.pop_front();
        }
    }

    fn follow_power(&mut self) {
        let source = if self.demo { Some(true) } else { platform::on_ac() };
        self.snap.on_ac = source;
        let Some(ac) = source else { return };
        if self.last_ac == source || !self.settings.service {
            return;
        }
        let power = self.settings.power.clone();
        if power.switch_profiles {
            if !self.controller.ready() {
                return; // try again on the next poll
            }
            let profile = if ac { power.ac_profile } else { power.battery_profile };
            if self.controller.status().active.map(|a| a.profile) != Some(profile) {
                self.apply(FanSettings { profile, ..self.settings.fans.clone() });
            }
        }
        self.last_ac = source;
        let mode = if ac { power.ac_mode } else { power.battery_mode };
        self.snap.power_message = match if self.demo { Ok(()) } else { platform::set_power_mode(mode) } {
            Ok(()) => String::new(),
            Err(e) => e,
        };
    }

    fn publish(&mut self) {
        if !self.demo && self.settings != self.saved {
            if let Err(e) = self.settings.save() {
                self.snap.save_error = format!("Settings could not be saved: {e}");
            }
            self.saved = self.settings.clone();
        }
        self.snap.status = self.controller.status();
        self.snap.raw = self.controller.fw.raw.clone();
        self.snap.now = self.now();
        self.snap.omen_key = self.settings.omen_key;
        self.snap.check_updates = self.settings.check_updates;
        match &self.gpu {
            Some(g) => (self.snap.gpu_name, self.snap.gpu_message) = (g.name.clone(), g.message.clone()),
            None => self.snap.gpu_name = "Simulated GPU".into(),
        }
        self.snap.settings = Some(self.settings.clone());
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = self.snap.clone();
        (self.wake_ui)();
    }
}
