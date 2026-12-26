//! The app's settings, kept in a TOML file the user can also edit by hand.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{CoreError, PREAMP_DB, ReplayGainMode, Result, ScanMode, UNTAGGED_DB, clamp_db};

const FOLDERS_KEY: &str = "library_folders";

pub const SCROLL_SPEEDS: RangeInclusive<u32> = 1..=10;
pub const DEFAULT_SCROLL_SPEED: u32 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorScheme {
    /// Follows the system's light or dark mode.
    #[default]
    System,
    Light,
    Dark,
}

impl ColorScheme {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// As the settings file has it.
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Lexicographical,
    Natural,
}

impl SortOrder {
    pub const ALL: [Self; 2] = [Self::Lexicographical, Self::Natural];

    /// As the settings file has it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lexicographical => "lexicographical",
            Self::Natural => "natural",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// With [`Settings::daily_thorough_scan`], how old a folder's last thorough
/// scan may be before its launch scan is thorough.
pub const THOROUGH_SCAN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn clamp_scroll_speed(speed: u32) -> u32 {
    speed.clamp(*SCROLL_SPEEDS.start(), *SCROLL_SPEEDS.end())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library_folders: Vec<PathBuf>,
    /// Multiplies how far one mouse wheel step scrolls a list. Always within
    /// [`SCROLL_SPEEDS`]; an out-of-range value in the file is clamped on load.
    pub scroll_speed: u32,
    /// The audio output the user chose, as the engine names it; `None` is
    /// the system default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_device: Option<String>,
    /// Off: each track plays out to its end before the next one is opened,
    /// which leaves a short gap between them.
    pub gapless: bool,
    /// Which ReplayGain tag tracks play at, if any.
    pub replaygain: ReplayGainMode,
    /// Added to a track's ReplayGain gain, in dB. Always within
    /// [`PREAMP_DB`](crate::PREAMP_DB); a value out of range in the file is
    /// clamped on load.
    pub replaygain_preamp_db: f32,
    /// The gain, in dB, of a track without ReplayGain tags while ReplayGain
    /// is on. Always within [`UNTAGGED_DB`](crate::UNTAGGED_DB), clamped on
    /// load.
    pub replaygain_untagged_db: f32,
    pub startup_scan: ScanMode,
    /// Makes the launch scan of a folder thorough when it hasn't had a
    /// thorough scan within [`THOROUGH_SCAN_EVERY`].
    pub daily_thorough_scan: bool,
    pub color_scheme: ColorScheme,
    /// The font family the user chose; `None` is the system's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    pub sort_order: SortOrder,
    /// Whether the file lists the library folders. One that doesn't (left
    /// empty by a crash, or edited by hand) leaves the library as it is
    /// rather than pruning it to no folders, and is saved without the list
    /// until a folder is set.
    #[serde(skip)]
    pub folders_listed: bool,
    /// Keys this version doesn't know, such as a newer version's settings or
    /// a typo, kept so saving writes them back.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            library_folders: Vec::new(),
            scroll_speed: DEFAULT_SCROLL_SPEED,
            output_device: None,
            gapless: true,
            replaygain: ReplayGainMode::Off,
            replaygain_preamp_db: 0.0,
            replaygain_untagged_db: 0.0,
            startup_scan: ScanMode::Quick,
            daily_thorough_scan: true,
            color_scheme: ColorScheme::System,
            font: None,
            sort_order: SortOrder::Lexicographical,
            folders_listed: true,
            extra: toml::Table::new(),
        }
    }
}

impl Settings {
    /// `None` when there is no settings file yet.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(CoreError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let error = |err: toml::de::Error| CoreError::Settings {
            path: path.to_path_buf(),
            message: err.to_string(),
        };
        // An unreadable folder list must block saving, so it can't
        // overwrite the user's folders.
        let table: toml::Table = toml::from_str(&text).map_err(error)?;
        let folders_listed = table.contains_key(FOLDERS_KEY);
        let mut settings: Self =
            crate::lenient::from_table(table, &[FOLDERS_KEY]).map_err(error)?;
        settings.folders_listed = folders_listed;
        for key in settings.extra.keys() {
            tracing::warn!(key, "unknown setting is ignored");
        }
        settings.set_scroll_speed(settings.scroll_speed);
        settings.replaygain_preamp_db = clamp_db(settings.replaygain_preamp_db, &PREAMP_DB);
        settings.replaygain_untagged_db = clamp_db(settings.replaygain_untagged_db, &UNTAGGED_DB);
        Ok(Some(settings))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let error = |message: String| CoreError::Settings {
            path: path.to_path_buf(),
            message,
        };
        let mut table = toml::Table::try_from(self).map_err(|err| error(err.to_string()))?;
        if !self.folders_listed && self.library_folders.is_empty() {
            table.remove(FOLDERS_KEY);
        }
        let text = toml::to_string_pretty(&table).map_err(|err| error(err.to_string()))?;
        crate::paths::write_own_file(path, text.as_bytes())
    }

    /// Sets every setting but the library folders to its default, and keeps
    /// the keys this version doesn't know. Returns whether any changed.
    pub fn restore_defaults(&mut self) -> bool {
        let defaults = Self {
            library_folders: self.library_folders.clone(),
            folders_listed: self.folders_listed,
            extra: self.extra.clone(),
            ..Self::default()
        };
        let changed = *self != defaults;
        *self = defaults;
        changed
    }

    /// Returns whether they changed.
    pub fn set_library_folders(&mut self, folders: &[PathBuf]) -> bool {
        if self.library_folders == folders {
            return false;
        }
        folders.clone_into(&mut self.library_folders);
        self.folders_listed = true;
        true
    }

    /// Clamps `speed` into [`SCROLL_SPEEDS`]. Returns whether it changed.
    pub fn set_scroll_speed(&mut self, speed: u32) -> bool {
        let speed = clamp_scroll_speed(speed);
        let changed = self.scroll_speed != speed;
        self.scroll_speed = speed;
        changed
    }
}

/// Adds `folder` to `folders` unless it is already covered: the same folder,
/// or one inside a listed folder. Listed folders inside the new one are
/// dropped, since it covers them. Returns whether anything changed.
pub fn add_folder(folders: &mut Vec<PathBuf>, folder: PathBuf) -> bool {
    if folders.iter().any(|f| folder.starts_with(f)) {
        return false;
    }
    folders.retain(|f| !f.starts_with(&folder));
    folders.push(folder);
    true
}

pub fn remove_folder(folders: &mut Vec<PathBuf>, folder: &Path) -> bool {
    let before = folders.len();
    folders.retain(|f| f != folder);
    folders.len() != before
}

#[cfg(test)]
#[path = "tests/settings_test.rs"]
mod tests;
