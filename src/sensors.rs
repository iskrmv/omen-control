//! Temperature bookkeeping. Some ACPI sensors are stuck at one value forever;
//! a curve driven by such a sensor would never react to heat.

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub label: String,
    pub celsius: f32,
    /// Known good, or has been seen changing.
    pub trusted: bool,
}

#[derive(Default)]
pub struct Tracker {
    seen: Vec<(String, f32, bool)>,
}

impl Tracker {
    pub fn update(&mut self, label: &str, celsius: f32, known_good: bool) -> Option<Reading> {
        if !celsius.is_finite() || !(1.0..=125.0).contains(&celsius) {
            return None;
        }
        let trusted = match self.seen.iter_mut().find(|s| s.0 == label) {
            Some(s) => {
                s.2 |= (s.1 - celsius).abs() >= 0.5;
                s.2
            }
            None => {
                self.seen.push((label.into(), celsius, known_good));
                known_good
            }
        };
        Some(Reading { label: label.into(), celsius, trusted })
    }
}

/// Hottest trusted reading, or the hottest of all when none has proven itself.
/// The flag says whether the value may drive a curve.
pub fn hottest(readings: &[Reading]) -> Option<(f32, bool)> {
    let max = |trusted: bool| readings.iter().filter(|r| !trusted || r.trusted).map(|r| r.celsius).reduce(f32::max);
    max(true).map(|t| (t, true)).or_else(|| max(false).map(|t| (t, false)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stuck_sensor_is_not_trusted() {
        let mut t = Tracker::default();
        for _ in 0..100 {
            assert!(!t.update("zone", 28.0, false).unwrap().trusted);
        }
        assert!(t.update("zone", 30.0, false).unwrap().trusted);
        assert!(t.update("zone", 30.0, false).unwrap().trusted);
        assert!(t.update("zone", 0.0, false).is_none());
        assert!(t.update("zone", 200.0, false).is_none());
    }
    #[test]
    fn trusted_reading_wins_over_hotter_stuck_one() {
        let r = |c, trusted| Reading { label: String::new(), celsius: c, trusted };
        assert_eq!(hottest(&[r(99.0, false), r(50.0, true)]), Some((50.0, true)));
        assert_eq!(hottest(&[r(40.0, false)]), Some((40.0, false)));
        assert_eq!(hottest(&[]), None);
    }
}
