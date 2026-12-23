//! Decides which track is decoded next. It alone asks the [`PlayQueue`], and
//! skips the tracks that can't be opened.

use std::sync::Arc;

use super::source::Source;
use crate::queue::{EntryId, PlayQueue, QueueEntry};

pub(super) const MAX_OPEN_ATTEMPTS: usize = 32;

pub(super) struct Sequencer {
    queue: Arc<dyn PlayQueue>,
    /// The entry to go on from after [`Opening::Unfinished`].
    unopened: Option<QueueEntry>,
    /// The first of the unplayable entries skipped in a row, so a repeating
    /// queue of them stops after one lap instead of going round forever.
    first_failed: Option<EntryId>,
}

pub(super) enum Opening {
    Opened(QueueEntry, Source),
    /// [`MAX_OPEN_ATTEMPTS`] entries in a row were unplayable;
    /// [`Sequencer::resume`] tries the ones after them.
    Unfinished,
    /// No entry is left, or every one is unplayable.
    NoneLeft,
}

/// The first buffered track that is no longer what the queue plays there.
pub(super) struct Mismatch {
    /// Timeline frame it starts at.
    pub(super) from: u64,
    /// What plays there instead.
    pub(super) next: Option<QueueEntry>,
}

impl Sequencer {
    pub(super) fn new(queue: Arc<dyn PlayQueue>) -> Self {
        Self {
            queue,
            unopened: None,
            first_failed: None,
        }
    }

    /// Forgets the entries it was trying to open.
    pub(super) fn reset(&mut self) {
        self.unopened = None;
        self.first_failed = None;
    }

    /// Whether [`Self::resume`] has entries to try.
    pub(super) fn is_unfinished(&self) -> bool {
        self.unopened.is_some()
    }

    /// The lap's first unplayable entry may have been removed, and a lap
    /// that waits for it would never end.
    pub(super) fn restart_lap(&mut self) {
        self.first_failed = None;
    }

    /// `id` as the queue makes it now.
    pub(super) fn entry(&self, id: EntryId) -> Option<QueueEntry> {
        self.queue.entry(id)
    }

    pub(super) fn next_after(&self, id: EntryId) -> Option<QueueEntry> {
        self.queue.next_after(id)
    }

    pub(super) fn skip_after(&self, id: EntryId) -> Option<QueueEntry> {
        self.queue.skip_after(id)
    }

    /// Goes on after [`Opening::Unfinished`]; `None` if there is nothing to
    /// go on from.
    pub(super) fn resume(&mut self) -> Option<Opening> {
        let entry = self.unopened.take()?;
        Some(self.open(Some(entry)))
    }

    /// Opens `entry`, or the first playable one after it. Gives up after
    /// [`MAX_OPEN_ATTEMPTS`] and leaves the rest to [`Self::resume`], so a
    /// queue of missing files (e.g. on an unmounted drive) can't stall
    /// command handling. Unplayable entries are skipped past as a skip
    /// forward would, so a repeated one isn't tried again.
    pub(super) fn open(&mut self, mut entry: Option<QueueEntry>) -> Opening {
        self.unopened = None;
        let mut attempts = 0;
        while let Some(e) = entry {
            if attempts == MAX_OPEN_ATTEMPTS {
                self.unopened = Some(e);
                return Opening::Unfinished;
            }
            attempts += 1;
            match Source::open(&e.path) {
                Ok(source) => {
                    self.first_failed = None;
                    return Opening::Opened(e, source);
                }
                Err(err) => {
                    tracing::warn!(err = %err, "skipping unplayable track");
                    let first = *self.first_failed.get_or_insert(e.id);
                    entry = self.queue.skip_after(e.id).filter(|next| next.id != first);
                }
            }
        }
        self.first_failed = None;
        Opening::NoneLeft
    }

    /// The nearest playable entry before `id`, opened. Unplayable ones (e.g.
    /// missing files) are skipped, up to [`MAX_OPEN_ATTEMPTS`] of them.
    pub(super) fn open_previous(&self, id: EntryId) -> Option<(QueueEntry, Source)> {
        let mut entry = self.queue.previous_before(id);
        for _ in 0..MAX_OPEN_ATTEMPTS {
            let e = entry?;
            match Source::open(&e.path) {
                Ok(source) => return Some((e, source)),
                Err(err) => {
                    tracing::warn!(err = %err, "skipping unplayable track");
                    entry = self.queue.previous_before(e.id);
                }
            }
        }
        None
    }

    /// Checks the tracks `buffered` after `playing`, each with the timeline
    /// frame it starts at, against the queue. Whole entries are compared, so
    /// one whose gain changed is a mismatch too.
    pub(super) fn mismatch(
        &self,
        playing: EntryId,
        buffered: &[(u64, QueueEntry)],
    ) -> Option<Mismatch> {
        let mut previous = playing;
        for (start, entry) in buffered {
            let next = self.queue.next_after(previous);
            if next.as_ref() != Some(entry) {
                return Some(Mismatch { from: *start, next });
            }
            previous = entry.id;
        }
        None
    }
}

#[cfg(test)]
#[path = "../tests/decode/sequencer_test.rs"]
mod tests;
