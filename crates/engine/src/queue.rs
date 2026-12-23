//! What the engine is told to play, and what it tells back. The queue itself
//! lives in the app: the engine is given the entry to play and an
//! [`Upcoming`] list of what follows, so it can go on without asking.

use std::path::PathBuf;

/// Identifies one slot in the queue. The same track can appear in the queue
/// more than once, each time with its own `EntryId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryId(pub u64);

#[derive(Debug, Clone, PartialEq)]
pub struct QueueEntry {
    pub id: EntryId,
    pub path: PathBuf,
    /// Linear, applied to every sample. [`QueueEntry::new`] makes it 1.0.
    pub gain: f32,
}

impl QueueEntry {
    pub fn new(id: EntryId, path: PathBuf) -> Self {
        Self {
            id,
            path,
            gain: 1.0,
        }
    }
}

/// What plays after an entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Upcoming {
    pub after: EntryId,
    /// The gain `after` plays at, or `None` once it is no longer in the
    /// queue and keeps the one it has.
    pub gain: Option<f32>,
    /// `after` plays again and again. The `entries` follow only if it can't.
    pub repeat: bool,
    /// In play order. The ones that can't be opened are skipped.
    pub entries: Vec<QueueEntry>,
    /// Playback ends after `entries`. If not, the engine asks for the rest
    /// with [`Event::NeedsMore`] once it gets there.
    pub complete: bool,
}

/// Numbers what the engine was last told to play or stop, chosen by the
/// caller, so it can drop an [`Event`] of something it has since replaced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayId(pub u64);

/// Sent from the engine's own thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// `entry` is heard from now on. `playthrough` goes up each time an entry
    /// starts over, but not when it seeks (see `Status::playthrough`).
    Started {
        play: PlayId,
        entry: EntryId,
        playthrough: u64,
    },
    /// Nothing is heard any longer: the last entry ended, playback was
    /// stopped, or nothing could be played. Sent once for each [`PlayId`].
    Ended { play: PlayId },
    /// The [`Upcoming`] list ran out. Answer with the one after this entry.
    NeedsMore { after: EntryId },
}
