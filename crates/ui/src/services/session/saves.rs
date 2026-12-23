//! Saving the queue, plays, and playlists. [`save`] is called on the UI
//! thread; the [`Saver`] runs on the library writer's thread.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use lune_core::{Library, Playlist, QueueCursor, QueueSnapshot};

use super::errors::report_error;
use crate::services::library::writer::{Write, Writes};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    Queue(QueueSnapshot),
    /// Only the current item, shuffle, or repeat changed.
    Cursor(QueueCursor),
    /// Playback moved to another item: a cursor save that the next track
    /// change repeats.
    TrackChanged(QueueCursor),
    /// Playback of a track (by id) started.
    Play(i64, SystemTime),
    /// All of them, as they are now.
    Playlists(Vec<Playlist>),
}

/// What the library writer keeps between saves.
pub struct Saver {
    /// What is stored, so a save rewrites only what changed.
    saved_playlists: Vec<Playlist>,
    failures: QueueSaveFailures,
}

impl Saver {
    pub fn new(library: &Library) -> Self {
        let saved_playlists = library.playlists().unwrap_or_else(|err| {
            tracing::warn!(%err, "the first playlist save rewrites them all");
            Vec::new()
        });
        Self {
            saved_playlists,
            failures: QueueSaveFailures::default(),
        }
    }

    pub fn write(&mut self, library: &mut Library, batch: &[Save]) {
        for save in batch {
            if let Save::Play(track_id, at) = *save
                && let Err(err) = library.record_play(track_id, at)
            {
                tracing::error!(%err, "could not record a play");
            }
        }
        let playlists = batch.iter().rev().find_map(|save| match save {
            Save::Playlists(playlists) => Some(playlists),
            _ => None,
        });
        if let Some(playlists) = playlists {
            match library.save_playlists(&self.saved_playlists, playlists) {
                Ok(()) => self.saved_playlists = playlists.clone(),
                Err(err) => {
                    report_error(&format!("The playlists could not be saved: {err}"));
                }
            }
        }
        let Some((result, repeated)) = save_queue(library, batch) else {
            return;
        };
        match result {
            Ok(()) => self.failures.saved(),
            Err(err) if self.failures.is_quiet(repeated, err.is_busy()) => {
                tracing::warn!(%err, "could not save the queue position");
            }
            Err(err) => report_error(&format!("The queue could not be saved: {err}")),
        }
    }
}

/// Writes the last queue save in `batch`, and the last cursor save if it came
/// later. `None` without either. Also returns whether the next track change
/// repeats all of it.
fn save_queue(library: &mut Library, batch: &[Save]) -> Option<(lune_core::Result<()>, bool)> {
    let mut snapshot = None;
    let mut cursor = None;
    let mut repeated = true;
    for save in batch {
        match save {
            Save::Queue(queue) => {
                snapshot = Some(queue);
                cursor = None;
                repeated = false;
            }
            Save::Cursor(to) => {
                cursor = Some(to);
                repeated = false;
            }
            Save::TrackChanged(to) => cursor = Some(to),
            Save::Play(..) | Save::Playlists(_) => {}
        }
    }
    if snapshot.is_none() && cursor.is_none() {
        return None;
    }
    let result = snapshot
        .map_or(Ok(()), |queue| library.save_queue(queue))
        .and_then(|()| cursor.map_or(Ok(()), |cursor| library.save_queue_cursor(cursor)));
    Some((result, repeated))
}

fn writes() -> &'static Mutex<Option<Writes>> {
    static WRITES: OnceLock<Mutex<Option<Writes>>> = OnceLock::new();
    WRITES.get_or_init(Mutex::default)
}

/// Where [`save`] sends the saves: the library writer's.
pub fn set_writes(to: Writes) {
    *writes().lock().unwrap_or_else(PoisonError::into_inner) = Some(to);
}

/// Which failed queue saves are only logged: a busy [`Save::TrackChanged`]
/// on its own is repeated at the next track change, so only a second one in a row is
/// shown. Any other failure is shown, such as the save on quitting, which
/// nothing repeats.
#[derive(Default)]
struct QueueSaveFailures {
    failed_before: bool,
}

impl QueueSaveFailures {
    fn saved(&mut self) {
        self.failed_before = false;
    }

    fn is_quiet(&mut self, repeated: bool, busy: bool) -> bool {
        let quiet = repeated && busy && !self.failed_before;
        self.failed_before = true;
        quiet
    }
}

/// Saves the queue, a play, or the playlists on the library writer; bursts
/// of queue or playlist saves are coalesced into one.
pub fn save(what: Save) {
    if let Some(writes) = writes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        writes.send(Write::Save(what));
    }
}

/// Waits for pending saves; call before exiting.
pub fn finish_saving() {
    let writes = writes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(writes) = writes {
        writes.flush();
    }
}

#[cfg(test)]
#[path = "../../tests/services/session/saves_test.rs"]
mod tests;
