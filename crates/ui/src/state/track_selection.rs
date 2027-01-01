//! Which rows of a track list are selected, as clicks with modifier keys
//! change it.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows {
    selected: Rc<BTreeSet<usize>>,
    /// Where a Shift-click range starts: the last row clicked without Shift.
    anchor: Option<usize>,
}

impl Rows {
    pub fn click(&mut self, row: usize, extend: bool, toggle: bool) {
        match (extend, self.anchor) {
            (true, Some(anchor)) => {
                let selected = Rc::make_mut(&mut self.selected);
                if !toggle {
                    selected.clear();
                }
                selected.extend(anchor.min(row)..=anchor.max(row));
            }
            _ if toggle => {
                let selected = Rc::make_mut(&mut self.selected);
                if !selected.remove(&row) {
                    selected.insert(row);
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
        self.selected = Rc::new((start..start.saturating_add(count)).collect());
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

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The rows a drag of `row` takes along. Every row drawn asks, so a large
    /// selection is shared rather than copied.
    pub fn dragged(&self, row: usize) -> Rc<BTreeSet<usize>> {
        if self.contains(row) {
            Rc::clone(&self.selected)
        } else {
            Rc::new(BTreeSet::from([row]))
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

/// A track list's selection, and how it has changed.
#[derive(Default)]
pub struct TrackSelection {
    rows: Rows,
    revision: i32,
    selected_at: i64,
}

impl TrackSelection {
    pub fn rows(&self) -> &Rows {
        &self.rows
    }

    /// Changes with every change to the selection.
    pub fn revision(&self) -> i32 {
        self.revision
    }

    /// When rows were last selected, as a number that grows across every
    /// selection in the app; 0 while nothing is selected.
    pub fn selected_at(&self) -> i64 {
        self.selected_at
    }

    pub fn edit(&mut self, edit: impl FnOnce(&mut Rows)) {
        let before = self.rows.clone();
        edit(&mut self.rows);
        if self.rows != before {
            self.revision = self.revision.wrapping_add(1);
            self.selected_at = selected_at(&self.rows);
        }
    }
}

static SELECTIONS: AtomicI64 = AtomicI64::new(0);

/// `selectedAt` after an edit leaves `rows` selected.
fn selected_at(rows: &Rows) -> i64 {
    if !rows.is_empty() {
        SELECTIONS.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        0
    }
}

#[cfg(test)]
#[path = "../tests/state/track_selection_test.rs"]
mod tests;
