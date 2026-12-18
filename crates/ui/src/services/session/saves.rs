//! Saving the queue, plays, and playlists. [`save`] is called on the UI
//! thread; the [`Saver`] runs on the library writer's thread.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use lune_core::{Library, Playlist, Queue};

use super::errors::report_error;
use super::queue::{lock, queue};
use crate::services::library::writer::{Write, Writes};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    Queue,
    /// Only the current item, shuffle, or repeat changed.
    Cursor,
    /// Playback moved to another item: a cursor save that the next track
    /// change repeats.
    TrackChanged,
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
        // The most a save in the batch asks for covers the others.
        let Some(save) = [Save::Queue, Save::Cursor, Save::TrackChanged]
            .into_iter()
            .find(|save| batch.contains(save))
        else {
            return;
        };
        let result = if save == Save::Queue {
            save_from_queue(queue(), Queue::snapshot, |snapshot| {
                library.save_queue(snapshot)
            })
        } else {
            save_from_queue(queue(), Queue::cursor_state, |cursor| {
                library.save_queue_cursor(cursor)
            })
        };
        match result {
            Ok(()) => self.failures.saved(),
            Err(err) if self.failures.is_quiet(&save, err.is_busy()) => {
                tracing::warn!(%err, "could not save the queue position");
            }
            Err(err) => report_error(&format!("The queue could not be saved: {err}")),
        }
    }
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
/// is repeated at the next track change, so only a second one in a row is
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

    fn is_quiet(&mut self, save: &Save, busy: bool) -> bool {
        let quiet = *save == Save::TrackChanged && busy && !self.failed_before;
        self.failed_before = true;
        quiet
    }
}

/// Copies what `write` needs out of the queue, then writes it with the lock
/// released: the database can be busy for seconds (a scan), and the output
/// buffer handler and the UI need the lock meanwhile.
fn save_from_queue<T>(
    queue: &Mutex<Queue>,
    copy: impl FnOnce(&Queue) -> T,
    write: impl FnOnce(&T) -> lune_core::Result<()>,
) -> lune_core::Result<()> {
    // A statement of its own: a temporary guard lives to the end of its statement.
    let copied = copy(&lock(queue));
    write(&copied)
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
