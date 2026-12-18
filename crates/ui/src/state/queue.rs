//! The queue panel's list: a copy of the queue's track ids, taken after
//! every edit. Queued tracks whose files are missing are flagged, as
//! playback skips them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use lune_core::{Catalog, ListTrack, MissingTrack};

use crate::services::covers::{self, CoverRows};
use crate::services::format;
use crate::services::session;

/// A queued track: in the library, missing its file, or removed from the
/// library (still listed until the queue is loaded again).
pub enum Queued<'a> {
    Listed(&'a ListTrack),
    Missing(&'a MissingTrack),
    Removed,
}

impl Queued<'_> {
    pub fn title(&self) -> &str {
        match self {
            Queued::Listed(t) => &t.title,
            Queued::Missing(t) => &t.title,
            Queued::Removed => "(missing)",
        }
    }

    pub fn artist(&self) -> Option<String> {
        match self {
            Queued::Listed(ListTrack { artist, .. })
            | Queued::Missing(MissingTrack { artist, .. }) => {
                Some(format::artist(artist.as_deref().unwrap_or_default()))
            }
            Queued::Removed => None,
        }
    }

    pub fn duration(&self) -> Option<String> {
        match self {
            Queued::Listed(t) => Some(format::duration(t.duration_ms)),
            _ => None,
        }
    }

    pub fn art_id(&self) -> Option<i64> {
        match self {
            Queued::Listed(t) => t.art_id,
            _ => None,
        }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, Queued::Missing(_))
    }
}

#[derive(Default)]
pub struct QueueList {
    track_ids: Vec<i64>,
    catalog: Option<Rc<Catalog>>,
    /// The queued tracks whose files are missing (not in the catalog).
    missing: HashMap<i64, MissingTrack>,
    /// The rows showing each cover, so a finished cover doesn't scan the queue.
    cover_rows: CoverRows,
    total_duration: String,
}

impl QueueList {
    /// The session's queue as it is now.
    pub fn current() -> Self {
        let track_ids: Vec<i64> = session::lock_queue()
            .items()
            .iter()
            .map(|item| item.track_id)
            .collect();
        let catalog = session::catalog();
        let total: u64 = catalog.as_ref().map_or(0, |c| {
            track_ids
                .iter()
                .filter_map(|&id| c.by_id(id))
                .map(|t| t.duration_ms)
                .sum()
        });
        Self {
            cover_rows: cover_rows(catalog.as_deref(), &track_ids),
            missing: queued_missing(&session::missing(), &track_ids),
            total_duration: format::long_duration(total),
            track_ids,
            catalog,
        }
    }

    pub fn len(&self) -> usize {
        self.track_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, row: usize) -> Option<Queued<'_>> {
        let &id = self.track_ids.get(row)?;
        Some(
            if let Some(track) = self.catalog.as_ref().and_then(|c| c.by_id(id)) {
                Queued::Listed(track)
            } else if let Some(track) = self.missing.get(&id) {
                Queued::Missing(track)
            } else {
                Queued::Removed
            },
        )
    }

    pub fn cover_rows(&self) -> &CoverRows {
        &self.cover_rows
    }

    /// Of the tracks still in the library.
    pub fn total_duration(&self) -> &str {
        &self.total_duration
    }
}

fn cover_rows(catalog: Option<&Catalog>, track_ids: &[i64]) -> CoverRows {
    covers::rows_by_cover(track_ids.iter().map(|&id| catalog?.by_id(id)?.art_id))
}

fn queued_missing(missing: &[MissingTrack], track_ids: &[i64]) -> HashMap<i64, MissingTrack> {
    if missing.is_empty() {
        return HashMap::new();
    }
    let queued: HashSet<i64> = track_ids.iter().copied().collect();
    missing
        .iter()
        .filter(|track| queued.contains(&track.id))
        .map(|track| (track.id, track.clone()))
        .collect()
}

#[cfg(test)]
#[path = "../tests/state/queue_test.rs"]
mod tests;
