//! Fan profiles, firmware limits and the temperature curve.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Profile {
    Auto,
    Eco,
    Manual,
    Performance,
    Curve,
}

impl Profile {
    pub const ALL: [Profile; 5] = [Profile::Auto, Profile::Eco, Profile::Manual, Profile::Performance, Profile::Curve];
    pub fn label(self) -> &'static str {
        match self {
            Profile::Auto => "Auto",
            Profile::Eco => "Eco",
            Profile::Manual => "Manual",
            Profile::Performance => "Performance",
            Profile::Curve => "Curve",
        }
    }
    pub fn explanation(self) -> &'static str {
        match self {
            Profile::Auto => "The laptop firmware adjusts both fans.",
            Profile::Eco => "Requests 30% on both fans. The firmware minimum still applies.",
            Profile::Manual => "Set each fan yourself. 0% hands that fan back to the firmware.",
            Profile::Performance => "Runs both fans at their maximum speed. CPU and GPU power limits are not changed.",
            Profile::Curve => "Fans follow the hotter of the CPU and GPU. Drag the points to shape the curve.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub temp: u8,
    pub percent: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FanSettings {
    pub profile: Profile,
    pub cpu: u8,
    pub gpu: u8,
    pub points: [CurvePoint; 4],
}

impl Default for FanSettings {
    fn default() -> Self {
        let p = |temp, percent| CurvePoint { temp, percent };
        Self { profile: Profile::Auto, cpu: 70, gpu: 70, points: [p(45, 35), p(60, 50), p(75, 75), p(90, 100)] }
    }
}

impl FanSettings {
    pub fn valid(&self) -> bool {
        self.cpu <= 100
            && self.gpu <= 100
            && self.points.iter().all(|p| p.percent <= 100)
            && self.points.windows(2).all(|w| w[0].temp < w[1].temp && w[0].percent <= w[1].percent)
            && self.points[3] == CurvePoint { temp: 90, percent: 100 }
    }

    /// Two settings are the same request when the active profile would behave
    /// identically; leftover values of inactive profiles are ignored.
    pub fn same_request(&self, other: &Self) -> bool {
        self.profile == other.profile
            && match self.profile {
                Profile::Manual => self.cpu == other.cpu && self.gpu == other.gpu,
                Profile::Curve => self.points == other.points,
                _ => true,
            }
    }

    /// Requested percentages (CPU, GPU). `None` means the curve has no
    /// trustworthy temperature to work from.
    pub fn targets(&self, temperature: Option<f32>) -> Option<(u8, u8)> {
        match self.profile {
            Profile::Auto => Some((0, 0)),
            Profile::Eco => Some((30, 30)),
            Profile::Manual => Some((self.cpu, self.gpu)),
            Profile::Performance => Some((100, 100)),
            Profile::Curve => {
                let t = temperature.filter(|t| t.is_finite())?;
                if !self.valid() {
                    return None;
                }
                let v = curve_percent(&self.points, t);
                Some((v, v))
            }
        }
    }

    /// Move one curve point and drag its neighbours along so the curve never
    /// decreases. The last point is fixed at 100%.
    pub fn set_point(&mut self, index: usize, percent: u8) {
        if index >= 3 {
            return;
        }
        let percent = percent.min(100);
        self.points[index].percent = percent;
        for p in &mut self.points[..index] {
            p.percent = p.percent.min(percent);
        }
        for p in &mut self.points[index + 1..3] {
            p.percent = p.percent.max(percent);
        }
    }
}

fn curve_percent(points: &[CurvePoint; 4], t: f32) -> u8 {
    if t <= points[0].temp as f32 {
        return points[0].percent;
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.temp as f32 {
            let ratio = (t - a.temp as f32) / (b.temp - a.temp) as f32;
            return (a.percent as f32 + (b.percent as f32 - a.percent as f32) * ratio).round() as u8;
        }
    }
    100
}

/// Speed limits reported by the firmware, in units of 100 RPM: `[cpu, gpu]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub min: [u8; 2],
    pub max: [u8; 2],
}

impl Limits {
    /// Parse the 128-byte fan table: fan count, row count, then rows of
    /// (CPU speed, GPU speed, noise). Anything unexpected is rejected, because
    /// these limits are what keep a request inside the fans' real range.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() != 128 {
            return Err(format!("the fan table has {} bytes instead of 128", data.len()));
        }
        if data[0] == 0 {
            return Err("the fan table lists no fans".into());
        }
        let mut out = Limits { min: [u8::MAX; 2], max: [0; 2] };
        for (i, row) in data[2..].chunks_exact(3).enumerate() {
            // The table ends at an empty row, or after the announced count.
            if row == [0, 0, 0] || (data[1] > 0 && i >= data[1] as usize) {
                break;
            }
            for (fan, &speed) in row[..2].iter().enumerate() {
                match speed {
                    // "Fan off" row. Not a speed this app may request.
                    0 => {}
                    10..=100 => {
                        out.min[fan] = out.min[fan].min(speed);
                        out.max[fan] = out.max[fan].max(speed);
                    }
                    _ => return Err(format!("the fan table contains an impossible speed ({speed} in row {i})")),
                }
            }
        }
        if out.max.contains(&0) {
            return Err("the fan table has no speeds for one of the fans".into());
        }
        Ok(out)
    }

    /// Percent of the fan's own maximum, never below its minimum.
    /// Zero stays zero: it means "firmware automatic", not "stop".
    pub fn target(&self, fan: usize, percent: u8) -> u8 {
        if percent == 0 {
            return 0;
        }
        let units = (self.max[fan] as u32 * percent.min(100) as u32 + 50) / 100;
        (units as u8).max(self.min[fan])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[[u8; 3]]) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[0] = 2;
        for (i, r) in rows.iter().enumerate() {
            d[2 + i * 3..5 + i * 3].copy_from_slice(r);
        }
        d
    }

    #[test]
    fn limits_and_targets() {
        let l = Limits::parse(&table(&[[20, 25, 30], [50, 60, 45]])).unwrap();
        assert_eq!(l, Limits { min: [20, 25], max: [50, 60] });
        assert_eq!(l.target(0, 70), 35);
        assert_eq!(l.target(1, 70), 42);
        assert_eq!(l.target(0, 100), 50);
        assert_eq!(l.target(0, 0), 0);
        assert_eq!(l.target(0, 1), 20);
        for p in 1..=255u8 {
            assert!((20..=50).contains(&l.target(0, p)));
        }
    }

    #[test]
    fn rejects_bad_tables() {
        let good = table(&[[20, 25, 30]]);
        assert!(Limits::parse(&good[..127]).is_err());
        assert!(Limits::parse(&table(&[])).is_err());
        assert!(Limits::parse(&table(&[[20, 0, 30]])).is_err());
        assert!(Limits::parse(&table(&[[255, 25, 30]])).is_err());
        assert!(Limits::parse(&table(&[[5, 25, 30]])).is_err());
        assert!(Limits::parse(&[0; 128]).is_err());
    }

    #[test]
    fn fan_off_rows_do_not_become_the_minimum() {
        let l = Limits::parse(&table(&[[0, 0, 20], [0, 22, 25], [21, 24, 30], [55, 58, 50]])).unwrap();
        assert_eq!(l, Limits { min: [21, 22], max: [55, 58] });
        assert_eq!(l.target(0, 1), 21);
    }

    #[test]
    fn rows_after_the_announced_count_are_ignored() {
        let mut t = table(&[[20, 22, 25], [55, 58, 50], [200, 3, 1]]);
        assert!(Limits::parse(&t).is_err());
        t[1] = 2;
        assert_eq!(Limits::parse(&t).unwrap().max, [55, 58]);
    }

    #[test]
    fn full_length_table_is_accepted() {
        assert!(Limits::parse(&table(&[[20, 25, 30]; 42])).is_ok());
    }

    #[test]
    fn curve() {
        let s = FanSettings { profile: Profile::Curve, ..Default::default() };
        assert_eq!(s.targets(Some(20.0)), Some((35, 35)));
        assert_eq!(s.targets(Some(67.5)), Some((63, 63)));
        assert_eq!(s.targets(Some(90.0)), Some((100, 100)));
        assert_eq!(s.targets(Some(120.0)), Some((100, 100)));
        assert_eq!(s.targets(None), None);
        assert_eq!(s.targets(Some(f32::NAN)), None);
    }

    #[test]
    fn dragging_keeps_curve_valid() {
        let mut s = FanSettings::default();
        for i in 0..5 {
            for p in [0, 100, 40, 255, 10] {
                s.set_point(i, p);
                assert!(s.valid(), "{i} {p} {:?}", s.points);
            }
        }
    }
}
