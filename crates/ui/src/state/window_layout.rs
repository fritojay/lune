//! The main window's size and pane layout, restored from the last run and
//! saved, with the browse position (`session::browse`), when the app quits.

use std::collections::BTreeSet;

use lune_core::{MAX_VOLUME_PERCENT, SortColumn, WindowState};

use crate::services::session;
use crate::state::columns::{self, Column, SPACING};

/// The window as the UI has it when the app quits. Sizes are the UI's,
/// in logical pixels; `width` and `height` are the size when not maximized.
pub struct Window {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
    pub filter_pane_width: f64,
    pub queue_pane_width: f64,
    pub queue_shown: bool,
}

/// The saved layout fitted to the screen (`WindowState::fitted`).
pub fn fitted(available_width: u32, available_height: u32, main_pane_width: f64) -> WindowState {
    session::saved_window().clone().fitted(
        available_width,
        available_height,
        pixels(main_pane_width),
    )
}

/// Saves the layout for the next run, unless benchmarking.
pub fn save(window: &Window, album_grid: bool) {
    let config = crate::config();
    if config.bench {
        return;
    }
    let (volume, muted) = session::volume();
    let state = WindowState {
        width: pixels(window.width),
        height: pixels(window.height),
        maximized: window.maximized,
        filter_pane_width: pixels(window.filter_pane_width),
        queue_pane_width: pixels(window.queue_pane_width),
        queue_shown: window.queue_shown,
        hidden_columns: session::hidden_columns(),
        album_grid,
        browse: session::browse(),
        volume_percent: percent(volume),
        muted,
    };
    if let Err(err) = state.save(&config.window_state_path) {
        tracing::warn!(%err, "the window layout was not saved");
    }
}

/// Shows or hides column `column` (a `SortColumn::name`). Returns whether
/// that changed the hidden columns.
pub fn set_column_shown(column: &str, shown: bool) -> bool {
    match with_column_shown(session::hidden_columns(), column, shown) {
        Some(hidden) => {
            session::set_hidden_columns(hidden);
            true
        }
        None => false,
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
fn with_column_shown(
    mut hidden: BTreeSet<SortColumn>,
    column: &str,
    shown: bool,
) -> Option<BTreeSet<SortColumn>> {
    let column = SortColumn::from_name(column)?;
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

/// QML sizes are reals. The cast saturates, and NaN becomes 0.
fn pixels(value: f64) -> u32 {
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
