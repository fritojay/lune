//! The main window's size and pane layout, restored from the last run and
//! saved, with the browse position (`session::browse`), when the app quits.

use std::collections::BTreeSet;

use lune_core::{MAX_VOLUME_PERCENT, SortColumn, WindowState};
use qtbridge::qobject;

use crate::api::columns::{self, Column, SPACING};
use crate::services::format::qml_int;
use crate::services::property::set;
use crate::services::session;

pub struct WindowLayout {
    width: i32,
    height: i32,
    maximized: bool,
    filter_pane_width: i32,
    queue_pane_width: i32,
    queue_shown: bool,
    hidden_columns: Vec<String>,
    album_grid: bool,
}

impl From<&WindowState> for WindowLayout {
    fn from(state: &WindowState) -> Self {
        Self {
            width: qml_int(state.width),
            height: qml_int(state.height),
            maximized: state.maximized,
            filter_pane_width: qml_int(state.filter_pane_width),
            queue_pane_width: qml_int(state.queue_pane_width),
            queue_shown: state.queue_shown,
            hidden_columns: names(&state.hidden_columns),
            album_grid: state.album_grid,
        }
    }
}

impl Default for WindowLayout {
    fn default() -> Self {
        Self::from(session::saved_window())
    }
}

#[qobject(Singleton, ConvertToCamelCase)]
impl WindowLayout {
    qproperty!("width", Read = width, Notify = width_changed);
    qproperty!("height", Read = height, Notify = height_changed);
    qproperty!("maximized", Member = maximized, Constant);
    qproperty!(
        "filterPaneWidth",
        Read = filter_pane_width,
        Notify = filter_pane_width_changed
    );
    qproperty!(
        "queuePaneWidth",
        Read = queue_pane_width,
        Notify = queue_pane_width_changed
    );
    qproperty!("queueShown", Member = queue_shown, Constant);
    // The main pane's hidden columns, by `SortColumn::name`.
    qproperty!(
        "hiddenColumns",
        Read = hidden_columns,
        Notify = hidden_columns_changed
    );
    qproperty!(
        "albumGrid",
        Member = album_grid,
        Notify = album_grid_changed
    );

    #[qsignal]
    fn width_changed(&mut self);
    #[qsignal]
    fn height_changed(&mut self);
    #[qsignal]
    fn filter_pane_width_changed(&mut self);
    #[qsignal]
    fn queue_pane_width_changed(&mut self);
    #[qsignal]
    fn hidden_columns_changed(&mut self);
    #[qsignal]
    fn album_grid_changed(&mut self);

    fn width(&self) -> i32 {
        self.width
    }

    fn height(&self) -> i32 {
        self.height
    }

    fn filter_pane_width(&self) -> i32 {
        self.filter_pane_width
    }

    fn queue_pane_width(&self) -> i32 {
        self.queue_pane_width
    }

    fn hidden_columns(&self) -> &Vec<String> {
        &self.hidden_columns
    }

    /// Fits the saved layout to the screen (`WindowState::fitted`).
    #[qslot]
    fn fit(&mut self, available_width: i32, available_height: i32, main_pane_width: f64) {
        let fitted = session::saved_window().clone().fitted(
            u32::try_from(available_width).unwrap_or(0),
            u32::try_from(available_height).unwrap_or(0),
            pixels(main_pane_width),
        );
        let layout = WindowLayout::from(&fitted);
        set!(self.width, width_changed, layout.width);
        set!(self.height, height_changed, layout.height);
        set!(
            self.filter_pane_width,
            filter_pane_width_changed,
            layout.filter_pane_width
        );
        set!(
            self.queue_pane_width,
            queue_pane_width_changed,
            layout.queue_pane_width
        );
    }

    /// `width` and `height` are the size when not maximized.
    #[qslot]
    fn save(
        &mut self,
        width: f64,
        height: f64,
        maximized: bool,
        filter_pane_width: f64,
        queue_pane_width: f64,
        queue_shown: bool,
    ) {
        let config = crate::config();
        if config.bench {
            return;
        }
        let (volume, muted) = session::volume();
        let state = WindowState {
            width: pixels(width),
            height: pixels(height),
            maximized,
            filter_pane_width: pixels(filter_pane_width),
            queue_pane_width: pixels(queue_pane_width),
            queue_shown,
            hidden_columns: session::hidden_columns(),
            album_grid: self.album_grid,
            browse: session::browse(),
            volume_percent: percent(volume),
            muted,
        };
        if let Err(err) = state.save(&config.window_state_path) {
            tracing::warn!(%err, "the window layout was not saved");
        }
    }

    /// Shows or hides column `column` (a `SortColumn::name`).
    #[qslot]
    fn set_column_shown(&mut self, column: String, shown: bool) {
        let hidden = session::hidden_columns();
        if let Some(hidden) = with_column_shown(hidden, &column, shown) {
            set!(self.hidden_columns, hidden_columns_changed, names(&hidden));
            session::set_hidden_columns(hidden);
        }
    }

    /// `hidden` is passed in, though it is `hiddenColumns`, so a QML binding
    /// updates when it changes.
    #[qslot]
    fn column_widths(&self, available: f64, hidden: Vec<String>) -> Vec<f64> {
        column_widths(available, &columns::named(&hidden))
    }
}

fn names(columns: &BTreeSet<SortColumn>) -> Vec<String> {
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
fn column_widths(available: f64, hidden: &BTreeSet<SortColumn>) -> Vec<f64> {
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
#[path = "../tests/api/window_layout_test.rs"]
mod tests;
