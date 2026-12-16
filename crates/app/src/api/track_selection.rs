//! Which rows of a track list are selected, as clicks with modifier keys
//! change it. QML reads `revision` so its bindings on `contains` update.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicI64, Ordering};

use qtbridge::qobject;

use crate::services::property::set;

/// The selection itself, apart from Qt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    selected: BTreeSet<usize>,
    /// Where a Shift-click range starts: the last row clicked without Shift.
    anchor: Option<usize>,
}

impl Rows {
    pub fn click(&mut self, row: usize, extend: bool, toggle: bool) {
        match (extend, self.anchor) {
            (true, Some(anchor)) => {
                if !toggle {
                    self.selected.clear();
                }
                self.selected.extend(anchor.min(row)..=anchor.max(row));
            }
            _ if toggle => {
                if !self.selected.remove(&row) {
                    self.selected.insert(row);
                }
                self.anchor = Some(row);
            }
            _ => self.select_range(row, 1),
        }
    }

    pub fn keep(&mut self, row: usize) {
        if !self.selected.contains(&row) {
            self.select_range(row, 1);
        }
    }

    pub fn select_range(&mut self, start: usize, count: usize) {
        self.selected = (start..start.saturating_add(count)).collect();
        self.anchor = Some(start);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn contains(&self, row: usize) -> bool {
        self.selected.contains(&row)
    }

    pub fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.selected.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn dragged(&self, row: usize) -> Vec<usize> {
        if self.contains(row) {
            self.rows().collect()
        } else {
            vec![row]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropLine {
    None,
    Above,
    /// Only the last row, for a drop after it: no row is there to show it
    /// above.
    Below,
}

pub fn drop_line(row: usize, last_row: Option<usize>, drop_row: Option<usize>) -> DropLine {
    match drop_row {
        Some(drop) if drop == row => DropLine::Above,
        Some(drop) if Some(row) == last_row && drop == row + 1 => DropLine::Below,
        _ => DropLine::None,
    }
}

#[derive(Default)]
pub struct TrackSelection {
    count: i32,
    revision: i32,
    selected_at: i64,
    rows: Rows,
}

static SELECTIONS: AtomicI64 = AtomicI64::new(0);

/// `selectedAt` after an edit leaves `rows` selected.
fn selected_at(rows: &Rows) -> i64 {
    if rows.len() > 0 {
        SELECTIONS.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        0
    }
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
        let before = self.rows.clone();
        edit(&mut self.rows);
        if self.rows == before {
            return;
        }
        let count = i32::try_from(self.rows.len()).unwrap_or(i32::MAX);
        set!(self.count, count_changed, count);
        let revision = self.revision.wrapping_add(1);
        set!(self.revision, revision_changed, revision);
        let selected_at = selected_at(&self.rows);
        set!(self.selected_at, selected_at_changed, selected_at);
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
        index(row).is_some_and(|row| self.rows.contains(row))
    }

    /// In ascending order.
    #[qslot]
    fn rows(&self) -> Vec<i32> {
        qml_rows(self.rows.rows())
    }

    /// What a drag of `row` moves, in ascending order: the selection if
    /// it holds `row`, else that row alone.
    #[qslot]
    fn dragged(&self, row: i32) -> Vec<i32> {
        index(row).map_or_else(Vec::new, |row| qml_rows(self.rows.dragged(row)))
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

#[cfg(test)]
#[path = "../tests/api/track_selection_test.rs"]
mod tests;
