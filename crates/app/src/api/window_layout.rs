//! The main window's layout as QML reads it: the [`window_layout`] state.

use lune_core::{SortColumn, WindowState};
use qtbridge::qobject;

use crate::property::set;
use lune_ui::services::format::qml_int;
use lune_ui::services::session;
use lune_ui::state::columns;
use lune_ui::state::window_layout::{self, Window, column_widths, names};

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
        let fitted = window_layout::fitted(
            u32::try_from(available_width).unwrap_or(0),
            u32::try_from(available_height).unwrap_or(0),
            main_pane_width,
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
        let window = Window {
            width,
            height,
            maximized,
            filter_pane_width,
            queue_pane_width,
            queue_shown,
        };
        window_layout::save(&window, self.album_grid);
    }

    /// Shows or hides column `column` (a `SortColumn::name`).
    #[qslot]
    fn set_column_shown(&mut self, column: String, shown: bool) {
        if let Some(column) = SortColumn::from_name(&column)
            && window_layout::set_column_shown(column, shown)
        {
            let hidden = names(&session::hidden_columns());
            set!(self.hidden_columns, hidden_columns_changed, hidden);
        }
    }

    /// `hidden` is passed in, though it is `hiddenColumns`, so a QML binding
    /// updates when it changes.
    #[qslot]
    fn column_widths(&self, available: f64, hidden: Vec<String>) -> Vec<f64> {
        column_widths(available, &columns::named(&hidden))
    }
}

#[cfg(test)]
#[path = "../tests/api/window_layout_test.rs"]
mod tests;
