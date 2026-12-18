//! Rows of a track list (the main pane's view or the queue), and the tracks
//! or queue slots at them.

use std::collections::BTreeSet;

use lune_core::{Catalog, Queue, QueueItem, SlotId, TrackRef, View};

use crate::services::session;

/// A list that shows tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackSource {
    /// The main pane's view.
    View,
    Queue,
}

impl TrackSource {
    pub const ALL: [Self; 2] = [Self::View, Self::Queue];

    /// By the name QML gives it.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "view" => Some(Self::View),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }
}

/// Rows of a track list, ascending and without repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Indices into the main pane's view.
    View(Vec<usize>),
    Queue(Vec<usize>),
}

impl Selection {
    pub fn new(source: TrackSource, rows: impl IntoIterator<Item = usize>) -> Self {
        let rows = rows
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        match source {
            TrackSource::View => Self::View(rows),
            TrackSource::Queue => Self::Queue(rows),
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

pub fn queue_slots(queue: &Queue, rows: &[usize]) -> Vec<SlotId> {
    rows.iter()
        .filter_map(|&row| queue.items().get(row))
        .map(|item| item.slot)
        .collect()
}

/// `None` until the library has loaded.
pub fn selected_tracks(selection: &Selection) -> Option<Vec<TrackRef>> {
    let catalog = session::catalog()?;
    let queue = session::lock_queue();
    Some(selection.tracks(&catalog, &session::view(), queue.items()))
}

#[cfg(test)]
#[path = "../tests/services/selection_test.rs"]
mod tests;
