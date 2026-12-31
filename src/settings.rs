//! Preferences, stored as JSON in %APPDATA%\OmenControl or ~/.config/omen-control.
use omen_core::policy::{FanSettings, Profile};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerMode {
    Unchanged,
    Efficiency,
    Balanced,
    Performance,
}

impl PowerMode {
    pub const ALL: [PowerMode; 4] =
        [PowerMode::Unchanged, PowerMode::Efficiency, PowerMode::Balanced, PowerMode::Performance];
    pub fn label(self) -> &'static str {
        match self {
            PowerMode::Unchanged => "Don't change",
            PowerMode::Efficiency => "Efficiency",
            PowerMode::Balanced => "Balanced",
            PowerMode::Performance => "Performance",
        }
    }
}

/// Colour theme. Each one exists in a dark and a light version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Colors {
    Copper,
    Ember,
    Glacier,
    Orchid,
    Moss,
    Graphite,
    TokyoNight,
}

impl Colors {
    pub const ALL: [Colors; 7] = [
        Colors::Copper,
        Colors::Ember,
        Colors::Glacier,
        Colors::Orchid,
        Colors::Moss,
        Colors::Graphite,
        Colors::TokyoNight,
    ];
    /// What a new installation starts with.
    pub const FIRST: Colors = if cfg!(target_os = "linux") { Colors::TokyoNight } else { Colors::Copper };
    pub fn label(self) -> &'static str {
        match self {
            Colors::Copper => "Copper",
            Colors::Ember => "Ember",
            Colors::Glacier => "Glacier",
            Colors::Orchid => "Orchid",
            Colors::Moss => "Moss",
            Colors::Graphite => "Graphite",
            Colors::TokyoNight => "Tokyo Night",
        }
    }
}

/// A name this version does not know (after a downgrade, say) must not throw
/// away the rest of the settings.
fn known_colors<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Colors, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or(Colors::FIRST))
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
    #[serde(deserialize_with = "known_colors")]
    pub colors: Colors,
    pub animate: bool,
    /// Windows only. On Linux the key belongs to the desktop's own shortcuts.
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
            colors: Colors::FIRST,
            animate: true,
            omen_key: true,
            check_updates: true,
            unlocked_board: String::new(),
        }
    }
}

#[cfg(windows)]
fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("OmenControl").join("settings.json"))
}

#[cfg(not(windows))]
fn path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join("settings.json"))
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_and_newer_files_load() {
        let old: Settings = serde_json::from_str(r#"{"theme":"Dark","fahrenheit":true}"#).unwrap();
        assert_eq!((old.theme, old.colors, old.fahrenheit), (Theme::Dark, Colors::FIRST, true));
        let new: Settings = serde_json::from_str(r#"{"colors":"Plasma","fahrenheit":true}"#).unwrap();
        assert_eq!((new.colors, new.fahrenheit), (Colors::FIRST, true));
        for c in Colors::ALL {
            let s = Settings { colors: c, ..Default::default() };
            let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(back.colors, c);
        }
    }
}
