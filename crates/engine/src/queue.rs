//! The real queue lives in `core`/`app`; the engine only needs
//! [`PlayQueue`]. Whenever the queue is edited, call
//! [`Player::queue_changed`](crate::Player::queue_changed) so a pre-buffered
//! next track that is no longer next gets dropped.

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

pub trait PlayQueue: Send + Sync {
    /// `id` as the queue makes it now, or `None` once it is no longer in it.
    fn entry(&self, id: EntryId) -> Option<QueueEntry>;

    /// The entry that plays when `id` ends (`id` itself to repeat it), or
    /// `None` at the end of the queue (or if `id` is no longer in the queue).
    fn next_after(&self, id: EntryId) -> Option<QueueEntry>;
    fn previous_before(&self, id: EntryId) -> Option<QueueEntry>;

    /// The entry skipping forward from `id` goes to, which is never `id`
    /// repeated.
    fn skip_after(&self, id: EntryId) -> Option<QueueEntry> {
        self.next_after(id)
    }
}
