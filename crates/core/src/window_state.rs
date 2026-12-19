//! The main window's size, layout, and browse position from the last run,
//! so the next run opens the same way. Unlike [`Settings`](crate::Settings), the app rewrites
//! this file on every quit, so it lives apart from the hand-edited config.

use std::collections::BTreeSet;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::{CoreError, FilterValue, Grouping, Result, Sort, SortColumn, Source};

/// Smallest window a saved size can restore, so a bad value can't leave the
/// window too small to find and resize.
const MIN_WINDOW_WIDTH: u32 = 400;
const MIN_WINDOW_HEIGHT: u32 = 300;

pub const MAX_VOLUME_PERCENT: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// The size when not maximized, so leaving maximized restores it.
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub filter_pane_width: u32,
    pub queue_pane_width: u32,
    pub queue_shown: bool,
    /// The main pane's columns the user turned off. Stored as the hidden
    /// ones so a column added in a later version starts out shown.
    #[serde(deserialize_with = "columns_or_default")]
    pub hidden_columns: BTreeSet<SortColumn>,
    /// The main pane shows albums as a grid of covers rather than a list.
    pub album_grid: bool,
    /// The album whose tracks are open in the grid.
    pub open_album: Option<i64>,
    /// The search field's text.
    pub search: String,
    pub browse: BrowseState,
    /// The output volume, up to [`MAX_VOLUME_PERCENT`].
    pub volume_percent: u32,
    pub muted: bool,
}

/// What the main pane shows: the source, the filter value selected in it,
/// the column sort (`None` is album order), and the direction of album
/// order's years, which a column sort leaves as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedBrowse")]
pub struct BrowseState {
    pub source: Source,
    pub selected: FilterValue,
    pub sort: Option<Sort>,
    pub album_descending: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SavedBrowse {
    #[serde(deserialize_with = "or_default")]
    source: Option<Source>,
    /// Saved instead of `source` before there were playlists.
    #[serde(deserialize_with = "or_default")]
    grouping: Grouping,
    #[serde(deserialize_with = "or_default")]
    selected: FilterValue,
    #[serde(deserialize_with = "or_default")]
    sort: Option<Sort>,
    #[serde(deserialize_with = "or_default")]
    album_descending: bool,
}

impl From<SavedBrowse> for BrowseState {
    fn from(saved: SavedBrowse) -> Self {
        Self {
            source: saved.source.unwrap_or(Source::Library(saved.grouping)),
            selected: saved.selected,
            sort: saved.sort,
            album_descending: saved.album_descending,
        }
    }
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            maximized: false,
            filter_pane_width: 250,
            queue_pane_width: 300,
            queue_shown: true,
            hidden_columns: BTreeSet::new(),
            album_grid: false,
            open_album: None,
            search: String::new(),
            browse: BrowseState::default(),
            volume_percent: MAX_VOLUME_PERCENT,
            muted: false,
        }
    }
}

impl WindowState {
    /// The defaults when there is no file yet. Fields missing from the file
    /// keep their defaults, and unknown ones are ignored, so a file from an
    /// older or newer version still restores what it can.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(CoreError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        let error = |err: toml::de::Error| CoreError::WindowState {
            path: path.to_path_buf(),
            message: err.to_string(),
        };
        let state: Self = crate::lenient::from_table(toml::from_str(&text).map_err(error)?, &[])
            .map_err(error)?;
        Ok(Self {
            width: state.width.max(MIN_WINDOW_WIDTH),
            height: state.height.max(MIN_WINDOW_HEIGHT),
            volume_percent: state.volume_percent.min(MAX_VOLUME_PERCENT),
            ..state
        })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|err| CoreError::WindowState {
            path: path.to_path_buf(),
            message: err.to_string(),
        })?;
        crate::paths::write_own_file(path, text.as_bytes())
    }

    /// Fits a layout saved on a bigger screen, such as one since unplugged,
    /// to a screen of `available_width` by `available_height` (0 when
    /// unknown). If the side panes leave the main pane less than
    /// `main_pane_width`, they shrink in proportion. The queue pane counts
    /// even while hidden, so it still fits when shown.
    pub fn fitted(self, available_width: u32, available_height: u32, main_pane_width: u32) -> Self {
        let fit = |size: u32, available: u32| match available {
            0 => size,
            available => size.min(available),
        };
        let width = fit(self.width, available_width);
        let height = fit(self.height, available_height);
        let window_width = match (self.maximized, available_width) {
            (true, available) if available > 0 => available,
            _ => width,
        };
        let room = u64::from(window_width.saturating_sub(main_pane_width));
        let sides = u64::from(self.filter_pane_width) + u64::from(self.queue_pane_width);
        let shrink = |pane: u32| {
            if sides <= room {
                return pane;
            }
            u32::try_from(u64::from(pane) * room / sides).unwrap_or(pane)
        };
        Self {
            width,
            height,
            filter_pane_width: shrink(self.filter_pane_width),
            queue_pane_width: shrink(self.queue_pane_width),
            ..self
        }
    }
}

/// A browse value this version can't read, such as a source from a newer
/// one, falls back to its default without losing the others.
fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    deserializer: D,
) -> std::result::Result<T, D::Error> {
    let value = toml::Value::deserialize(deserializer)?;
    Ok(value.try_into().unwrap_or_else(|err| {
        tracing::warn!(%err, "a saved browse value is ignored");
        T::default()
    }))
}

/// A column this version doesn't have, such as one from a newer version, is
/// left out rather than losing the others.
fn columns_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<BTreeSet<SortColumn>, D::Error> {
    let value = toml::Value::deserialize(deserializer)?;
    let values: Vec<toml::Value> = value.try_into().unwrap_or_else(|err| {
        tracing::warn!(%err, "the saved hidden columns are ignored");
        Vec::new()
    });
    Ok(values
        .into_iter()
        .filter_map(|value| {
            value
                .try_into()
                .inspect_err(|err| tracing::warn!(%err, "a saved hidden column is ignored"))
                .ok()
        })
        .collect())
}

#[cfg(test)]
#[path = "tests/window_state_test.rs"]
mod tests;
