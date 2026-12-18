//! A track list's selection as QML reads it. QML reads `revision` so its
//! bindings on `contains` update.

use qtbridge::qobject;

use crate::services::property::set;
use crate::state::track_selection::{self, DropLine, Rows, drop_line};

#[derive(Default)]
pub struct TrackSelection {
    count: i32,
    revision: i32,
    selected_at: i64,
    selection: track_selection::TrackSelection,
}

fn index(i: i32) -> Option<usize> {
    usize::try_from(i).ok()
}

fn qml_rows(rows: impl IntoIterator<Item = usize>) -> Vec<i32> {
    rows.into_iter()
        .map(|row| i32::try_from(row).unwrap_or(i32::MAX))
        .collect()
}

#[qobject(ConvertToCamelCase)]
impl TrackSelection {
    qproperty!("count", Read = count, Notify = count_changed);
    // Changes with every change to the selection.
    qproperty!("revision", Read = revision, Notify = revision_changed);
    // When rows were last selected, as a number that grows across every
    // selection in the app; 0 while nothing is selected.
    qproperty!(
        "selectedAt",
        Read = selected_at,
        Notify = selected_at_changed
    );

    #[qsignal]
    fn count_changed(&mut self);
    #[qsignal]
    fn revision_changed(&mut self);
    #[qsignal]
    fn selected_at_changed(&mut self);

    fn count(&self) -> i32 {
        self.count
    }

    fn revision(&self) -> i32 {
        self.revision
    }

    fn selected_at(&self) -> i64 {
        self.selected_at
    }

    fn edit(&mut self, edit: impl FnOnce(&mut Rows)) {
        self.selection.edit(edit);
        let count = i32::try_from(self.selection.rows().len()).unwrap_or(i32::MAX);
        set!(self.count, count_changed, count);
        set!(self.revision, revision_changed, self.selection.revision());
        set!(
            self.selected_at,
            selected_at_changed,
            self.selection.selected_at()
        );
    }

    /// `extend` is Shift, `toggle` is Ctrl (Cmd on macOS).
    #[qslot]
    fn click(&mut self, row: i32, extend: bool, toggle: bool) {
        if let Some(row) = index(row) {
            self.edit(|rows| rows.click(row, extend, toggle));
        }
    }

    /// Selects only `row`, unless it is already selected: what a
    /// right-click does before its menu acts on the selection.
    #[qslot]
    fn keep(&mut self, row: i32) {
        if let Some(row) = index(row) {
            self.edit(|rows| rows.keep(row));
        }
    }

    #[qslot]
    fn select_range(&mut self, start: i32, count: i32) {
        if let (Some(start), Some(count)) = (index(start), index(count)) {
            self.edit(|rows| rows.select_range(start, count));
        }
    }

    #[qslot]
    fn clear(&mut self) {
        self.edit(Rows::clear);
    }

    #[qslot]
    fn contains(&self, row: i32) -> bool {
        index(row).is_some_and(|row| self.selection.rows().contains(row))
    }

    /// In ascending order.
    #[qslot]
    fn rows(&self) -> Vec<i32> {
        qml_rows(self.selection.rows().rows())
    }

    /// What a drag of `row` moves, in ascending order: the selection if
    /// it holds `row`, else that row alone.
    #[qslot]
    fn dragged(&self, row: i32) -> Vec<i32> {
        index(row).map_or_else(Vec::new, |row| qml_rows(self.selection.rows().dragged(row)))
    }

    /// Where row `row` of a list whose last row is `last_row` shows the
    /// line for a drop before row `drop_row` (-1 for none): "above",
    /// "below", or "".
    #[qslot]
    fn drop_line(&self, row: i32, last_row: i32, drop_row: i32) -> String {
        let line = index(row).map_or(DropLine::None, |row| {
            drop_line(row, index(last_row), index(drop_row))
        });
        match line {
            DropLine::None => "",
            DropLine::Above => "above",
            DropLine::Below => "below",
        }
        .to_owned()
    }
}
