//! The main window's size and pane layout, restored from the last run and
//! saved when the app quits, and the widths of its columns.

use std::collections::BTreeSet;

use lune_core::{MAX_VOLUME_PERCENT, SortColumn, WindowState};

use crate::state::browser::Browser;
use crate::state::columns::{self, Column, SPACING};
use crate::state::player::Player;

/// The window as the UI has it when the app quits. Sizes are the UI's,
/// in logical pixels; `width` and `height` are the size when not maximized.
pub struct Window {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
    pub filter_pane_width: f64,
    pub queue_pane_width: f64,
    pub queue_shown: bool,
    pub album_grid: bool,
    pub open_album: Option<i64>,
}

impl Window {
    /// What to save for the next run, with what `browser` and `player` show.
    pub fn state(&self, browser: &Browser, player: &Player) -> WindowState {
        WindowState {
            width: pixels(self.width),
            height: pixels(self.height),
            maximized: self.maximized,
            filter_pane_width: pixels(self.filter_pane_width),
            queue_pane_width: pixels(self.queue_pane_width),
            queue_shown: self.queue_shown,
            hidden_columns: browser.hidden_columns().clone(),
            album_grid: self.album_grid,
            open_album: self.open_album,
            search: browser.search_text().to_owned(),
            browse: browser.state().clone(),
            volume_percent: percent(player.volume()),
            muted: player.muted(),
        }
    }
}

pub fn names(columns: &BTreeSet<SortColumn>) -> Vec<String> {
    columns
        .iter()
        .map(|column| column.name().to_owned())
        .collect()
}

/// `hidden` with `column` shown or hidden, or `None` for a column that
/// doesn't exist or no change.
pub fn with_column_shown(
    mut hidden: BTreeSet<SortColumn>,
    column: SortColumn,
    shown: bool,
) -> Option<BTreeSet<SortColumn>> {
    let changed = if shown {
        hidden.remove(&column)
    } else {
        hidden.insert(column)
    };
    changed.then_some(hidden)
}

const MIN_SHRUNK_WIDTH: f64 = 40.0;

/// When the row is too narrow, hideable columns shrink, then drop out from the
/// right; only then does the title, which takes what the others leave, shrink.
pub fn column_widths(available: f64, hidden: &BTreeSet<SortColumn>) -> Vec<f64> {
    let available = if available.is_finite() {
        available.max(0.0)
    } else {
        0.0
    };
    let shown: Vec<&Column> = columns::shown(hidden).collect();
    let natural = |size: &Column| {
        size.max_share
            .map_or(size.width, |share| size.width.min(available * share))
    };
    let mut kept = vec![true; shown.len()];
    loop {
        let gaps = SPACING * kept.iter().filter(|&&k| k).count().saturating_sub(1) as f64;
        let (mut fixed, mut flexible) = (0.0, 0.0);
        for (size, _) in shown.iter().zip(&kept).filter(|(_, k)| **k) {
            if size.hideable {
                flexible += natural(size);
            } else {
                fixed += natural(size);
            }
        }
        let scale = if flexible > 0.0 {
            ((available - fixed - gaps) / flexible).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let squeezed = shown
            .iter()
            .zip(&kept)
            .any(|(size, k)| *k && size.hideable && natural(size) * scale < MIN_SHRUNK_WIDTH);
        if squeezed
            && let Some(last) = shown
                .iter()
                .zip(&kept)
                .rposition(|(size, k)| *k && size.hideable)
        {
            kept[last] = false;
            continue;
        }
        let mut widths: Vec<f64> = shown
            .iter()
            .zip(&kept)
            .map(|(size, k)| match (k, size.hideable) {
                (false, _) => 0.0,
                (true, true) => (natural(size) * scale).floor(),
                (true, false) => natural(size),
            })
            .collect();
        if let Some(title) = shown
            .iter()
            .position(|size| size.column == SortColumn::Title)
        {
            let others: f64 = widths.iter().sum::<f64>() - widths[title];
            widths[title] = (available - gaps - others).max(0.0).floor();
        }
        return widths;
    }
}

/// The UI's sizes are reals. The cast saturates, and NaN becomes 0.
pub fn pixels(value: f64) -> u32 {
    value.round() as u32
}

/// A volume from 0.0 to 1.0 as a whole percentage; full for one that isn't
/// a number, as the player takes it.
fn percent(volume: f64) -> u32 {
    if volume.is_nan() {
        return MAX_VOLUME_PERCENT;
    }
    ((volume * 100.0).round() as u32).min(MAX_VOLUME_PERCENT)
}

#[cfg(test)]
#[path = "../tests/state/window_layout_test.rs"]
mod tests;
