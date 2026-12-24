//! What changed since the UI was last told, as each part of
//! [`Lune`](crate::lune::Lune) says it.

use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The library loaded or changed.
    Catalog,
    /// The library's folders, or what its thread is doing.
    Library,
    Missing,
    LeftOut,
    Playlists,
    /// The source, the selected filter, or the sort.
    Browse,
    /// The main pane shows something else, from its start.
    View,
    /// The main pane has the same selection with the library changed
    /// underneath (a rescan), so the list keeps its position.
    ViewRefreshed,
    /// The search was cleared other than from the search field.
    SearchCleared,
    Columns,
    /// Its contents, order, or shuffle. Not the item playing.
    Queue,
    /// The queue's current item, which the lists mark.
    NowPlaying,
    /// Anything else shown of the player but the position.
    Playback,
    /// Only the position, many times a second while playing.
    Position,
    /// A cover was made.
    Covers,
    Preferences,
    /// An error to show came or was dismissed.
    Errors,
}

/// Shared by the parts of one [`Lune`](crate::lune::Lune), which takes them.
#[derive(Clone, Default)]
pub struct Changes(Rc<RefCell<Vec<Change>>>);

impl Changes {
    pub fn add(&self, change: Change) {
        self.0.borrow_mut().push(change);
    }

    /// Those since the last call, once each, in order.
    pub fn take(&self) -> Vec<Change> {
        let mut taken = Vec::new();
        for change in self.0.take() {
            if !taken.contains(&change) {
                taken.push(change);
            }
        }
        taken
    }
}

#[cfg(test)]
#[path = "../tests/services/changes_test.rs"]
mod tests;
