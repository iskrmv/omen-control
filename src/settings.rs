//! Preferences, stored as JSON in %APPDATA%\OmenControl.
use crate::platform::PowerMode;
use omen_core::policy::{FanSettings, Profile};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerSettings {
    pub switch_profiles: bool,
    pub battery_profile: Profile,
    pub ac_profile: Profile,
    pub battery_mode: PowerMode,
    pub ac_mode: PowerMode,
}

impl Default for PowerSettings {
    fn default() -> Self {
        Self {
            switch_profiles: false,
            battery_profile: Profile::Auto,
            ac_profile: Profile::Auto,
            battery_mode: PowerMode::Unchanged,
            ac_mode: PowerMode::Unchanged,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The last profile the firmware accepted, never an unapplied draft.
    pub fans: FanSettings,
    pub power: PowerSettings,
    pub service: bool,
    pub fahrenheit: bool,
    pub theme: Theme,
    pub animate: bool,
    pub omen_key: bool,
    pub check_updates: bool,
    /// Board ID the user unlocked by hand. Tied to the board on purpose.
    pub unlocked_board: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fans: FanSettings::default(),
            power: PowerSettings::default(),
            service: true,
            fahrenheit: false,
            theme: Theme::System,
            animate: true,
            omen_key: true,
            check_updates: true,
            unlocked_board: String::new(),
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("OmenControl").join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Self = path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if !s.fans.valid() {
            s.fans = FanSettings::default();
        }
        s
    }
    pub fn save(&self) -> std::io::Result<()> {
        let path = path().ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}
