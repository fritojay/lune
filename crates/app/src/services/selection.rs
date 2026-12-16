//! The rows QML names in a track list (the main pane's view or the queue),
//! and the tracks or queue slots at them.

use std::collections::BTreeSet;

use lune_core::{Catalog, Queue, QueueItem, SlotId, TrackRef, View};

use crate::services::session;

/// Rows of one of the lists QML shows tracks in, ascending and without
/// repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Indices into the main pane's view.
    View(Vec<usize>),
    Queue(Vec<usize>),
}

impl Selection {
    /// Negative rows are left out.
    pub fn new(source: &str, rows: impl IntoIterator<Item = i32>) -> Option<Self> {
        let rows: Vec<usize> = rows
            .into_iter()
            .filter_map(index)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        match source {
            "view" => Some(Self::View(rows)),
            "queue" => Some(Self::Queue(rows)),
            _ => {
                tracing::error!(source, "no such track list");
                None
            }
        }
    }

    /// Its tracks, in order. Rows past the end of the list are left out.
    pub fn tracks(&self, catalog: &Catalog, view: &View, queue: &[QueueItem]) -> Vec<TrackRef> {
        match self {
            Self::View(rows) => rows_of(&view.tracks, rows)
                .filter_map(|&i| catalog.track(i))
                .map(|t| TrackRef {
                    id: t.id,
                    path: t.path.clone(),
                    replaygain: t.replaygain,
                })
                .collect(),
            Self::Queue(rows) => rows_of(queue, rows)
                .map(|item| TrackRef {
                    id: item.track_id,
                    path: item.path.clone(),
                    replaygain: item.replaygain,
                })
                .collect(),
        }
    }
}

fn rows_of<'a, T>(list: &'a [T], rows: &'a [usize]) -> impl Iterator<Item = &'a T> {
    rows.iter().filter_map(|&row| list.get(row))
}

pub(crate) fn index(i: i32) -> Option<usize> {
    usize::try_from(i).ok()
}

pub(crate) fn selection(source: &str, rows: &[i32]) -> Option<Selection> {
    Selection::new(source, rows.iter().copied())
}

pub(crate) fn queue_slots(queue: &Queue, rows: &[i32]) -> Vec<SlotId> {
    let rows = rows.iter().filter_map(|&row| index(row));
    rows.filter_map(|row| queue.items().get(row))
        .map(|item| item.slot)
        .collect()
}

/// `None` until the library has loaded.
pub(crate) fn selected_tracks(selection: &Selection) -> Option<Vec<TrackRef>> {
    let catalog = session::catalog()?;
    let queue = session::lock_queue();
    Some(selection.tracks(&catalog, &session::view(), queue.items()))
}

#[cfg(test)]
#[path = "../tests/services/selection_test.rs"]
mod tests;
