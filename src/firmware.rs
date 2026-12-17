//! The HP firmware command set, limited to fans and thermal reads.
//! No raw EC access, power limits or clocks are exposed anywhere in this app.
use crate::policy::Limits;
use std::fmt;

pub const CMD_KEEPALIVE: u32 = 0x10;
pub const CMD_TEMPERATURE: u32 = 0x23;
pub const CMD_MAX_FAN: u32 = 0x27;
pub const CMD_THERMAL: u32 = 0x2A;
pub const CMD_FAN_SPEED: u32 = 0x2D;
pub const CMD_FAN_TARGET: u32 = 0x2E;
pub const CMD_FAN_TABLE: u32 = 0x2F;

#[derive(Clone, Debug, PartialEq)]
pub enum FwError {
    /// The call never produced a firmware answer.
    Transport(String),
    /// The firmware answered with a non-zero return code.
    Firmware(u32),
    BadReply,
    /// Another attempt in a different form would not help.
    Final(String),
}

impl fmt::Display for FwError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FwError::Transport(m) | FwError::Final(m) => write!(f, "{m}"),
            FwError::Firmware(3) => write!(f, "the firmware does not support this command (code 3)"),
            FwError::Firmware(5) => write!(f, "the firmware rejected the request size (code 5)"),
            FwError::Firmware(c) => write!(f, "the firmware returned code {c}"),
            FwError::BadReply => write!(f, "the firmware reply was not understood"),
        }
    }
}

/// One BIOS call. `out_len` is 0, 4 or 128.
pub trait Firmware {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> Result<Vec<u8>, FwError>;
    fn features(&self) -> Features {
        Features::default()
    }
    /// The speed limits became known more exactly since the table was read.
    fn limits_changed(&mut self) -> bool {
        false
    }
}

/// What the interface can do. The HP firmware can do everything; the Linux
/// driver passes on only a part, depending on kernel and board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// Any speed, not just automatic and full.
    pub manual: bool,
    /// Different speeds for the two fans.
    pub separate: bool,
    /// One fan can stay automatic while the other is set by hand.
    pub single_auto: bool,
    /// Manual mode ends by itself when nobody renews it.
    pub timeout: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self { manual: true, separate: true, single_auto: true, timeout: true }
    }
}

pub fn fan_table(fw: &mut dyn Firmware) -> Result<Limits, FwError> {
    let data = fw.query(CMD_FAN_TABLE, &[0; 4], 128)?;
    Limits::parse(&data).map_err(FwError::Transport)
}

/// Measured speed of both fans, in units of 100 RPM.
pub fn fan_speed(fw: &mut dyn Firmware) -> Result<[u8; 2], FwError> {
    match fw.query(CMD_FAN_SPEED, &[0; 4], 128)?[..] {
        [cpu, gpu, ..] if cpu <= 150 && gpu <= 150 => Ok([cpu, gpu]),
        _ => Err(FwError::BadReply),
    }
}

/// Enter user-defined mode, or extend it. The firmware drops back to automatic
/// about 120 seconds after the last call, even if this process is gone.
pub fn keepalive(fw: &mut dyn Firmware) -> Result<(), FwError> {
    fw.query(CMD_KEEPALIVE, &[0; 4], 4).map(drop)
}

pub fn clear_maximum(fw: &mut dyn Firmware) -> Result<(), FwError> {
    write(fw, CMD_MAX_FAN, [0, 0])
}

pub fn set_fans(fw: &mut dyn Firmware, units: [u8; 2]) -> Result<(), FwError> {
    write(fw, CMD_FAN_TARGET, units)
}

/// Normal form first (4 bytes, no reply). Some firmware wants a padded buffer
/// and an acknowledgement, which is the form verified on board 8C78.
fn write(fw: &mut dyn Firmware, kind: u32, bytes: [u8; 2]) -> Result<(), FwError> {
    let first = match fw.query(kind, &[bytes[0], bytes[1], 0, 0], 0) {
        Ok(_) => return Ok(()),
        Err(e @ FwError::Final(_)) => return Err(e),
        Err(e) => e,
    };
    let mut padded = [0u8; 16];
    padded[..2].copy_from_slice(&bytes);
    fw.query(kind, &padded, 4).map(drop).map_err(|_| first)
}

/// Simulated laptop used by `--demo` and by the tests.
pub struct Simulator {
    pub speed: [f32; 2],
    pub target: [u8; 2],
    pub temp: f32,
    pub calls: Vec<(u32, Vec<u8>)>,
    /// Command that should fail, if any.
    pub fail: Option<u32>,
    pub stalled: bool,
    pub needs_padding: bool,
    step: u32,
}

impl Default for Simulator {
    fn default() -> Self {
        Self {
            speed: [24.0, 26.0],
            target: [0; 2],
            temp: 58.0,
            calls: vec![],
            fail: None,
            stalled: false,
            needs_padding: false,
            step: 0,
        }
    }
}

impl Simulator {
    /// Advance the pretend laptop by one poll.
    pub fn advance(&mut self) {
        self.step += 1;
        let wave = (self.step as f32 * 0.21).sin();
        self.temp = 60.0 + 7.0 * wave - (self.speed[0] - 24.0) * 0.25;
        for fan in 0..2 {
            let goal = match self.target[fan] {
                0 => 24.0 + 2.0 * fan as f32 + 3.0 * wave,
                t => t as f32,
            };
            self.speed[fan] += (goal - self.speed[fan]) * 0.45;
        }
    }
}

impl Firmware for Simulator {
    fn query(&mut self, kind: u32, input: &[u8], out_len: usize) -> Result<Vec<u8>, FwError> {
        self.calls.push((kind, input.to_vec()));
        if self.fail == Some(kind) {
            return Err(FwError::Firmware(6));
        }
        let mut out = vec![0u8; out_len];
        match kind {
            CMD_FAN_TABLE => {
                out[0] = 2;
                out[2..8].copy_from_slice(&[20, 23, 25, 60, 63, 50]);
            }
            CMD_FAN_SPEED if !self.stalled => {
                out[0] = self.speed[0].round() as u8;
                out[1] = self.speed[1].round() as u8;
            }
            CMD_THERMAL | CMD_TEMPERATURE => out[0] = self.temp.round() as u8,
            CMD_FAN_TARGET | CMD_MAX_FAN if self.needs_padding && input.len() < 16 => {
                return Err(FwError::Firmware(5));
            }
            CMD_FAN_TARGET => self.target = [input[0], input[1]],
            _ => {}
        }
        Ok(out)
    }
}
