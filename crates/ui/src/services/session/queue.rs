//! The play queue, shared by the UI thread, which edits it, and the engine's
//! output buffer handler thread, which reads it through [`EngineQueue`].

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};

use lune_core::{GainSource, Queue, QueueItem, SlotId, Unity};
use lune_engine::{EntryId, PlayQueue, QueueEntry};

use super::{Change, notify};

pub(super) fn queue() -> &'static Arc<Mutex<Queue>> {
    static QUEUE: OnceLock<Arc<Mutex<Queue>>> = OnceLock::new();
    QUEUE.get_or_init(Arc::default)
}

pub fn lock_queue() -> MutexGuard<'static, Queue> {
    lock(queue())
}

pub(super) fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    // Every edit leaves the queue consistent before it can panic.
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Call after editing the queue through [`lock_queue`].
pub fn queue_edited() {
    notify(Change::Queue);
}

/// The engine's view of the queue.
pub struct EngineQueue;

fn gain_source() -> &'static RwLock<Arc<dyn GainSource>> {
    static SOURCE: OnceLock<RwLock<Arc<dyn GainSource>>> = OnceLock::new();
    SOURCE.get_or_init(|| RwLock::new(Arc::new(Unity)))
}

/// Entries made from now on play at the gain `source` chooses.
pub fn set_gain_source(source: Arc<dyn GainSource>) {
    *gain_source()
        .write()
        .unwrap_or_else(PoisonError::into_inner) = source;
}

pub fn entry(item: &QueueItem, shuffled: bool) -> QueueEntry {
    let source = gain_source().read().unwrap_or_else(PoisonError::into_inner);
    entry_with(&**source, item, shuffled)
}

fn entry_with(source: &dyn GainSource, item: &QueueItem, shuffled: bool) -> QueueEntry {
    QueueEntry {
        gain: source.gain(&item.replaygain, shuffled),
        ..QueueEntry::new(EntryId(item.slot.0), item.path.clone())
    }
}

fn entry_in(source: &dyn GainSource, queue: &Queue, id: EntryId) -> Option<QueueEntry> {
    let item = queue.items().get(queue.index_of(SlotId(id.0))?)?;
    Some(entry_with(source, item, queue.shuffle()))
}

impl PlayQueue for EngineQueue {
    fn entry(&self, id: EntryId) -> Option<QueueEntry> {
        let queue = lock_queue();
        let source = gain_source().read().unwrap_or_else(PoisonError::into_inner);
        entry_in(&**source, &queue, id)
    }

    fn next_after(&self, id: EntryId) -> Option<QueueEntry> {
        let queue = lock_queue();
        let shuffled = queue.shuffle();
        queue
            .follow_after(SlotId(id.0))
            .map(|item| entry(item, shuffled))
    }

    fn previous_before(&self, id: EntryId) -> Option<QueueEntry> {
        let queue = lock_queue();
        let shuffled = queue.shuffle();
        queue
            .skip_before(SlotId(id.0))
            .map(|item| entry(item, shuffled))
    }

    fn skip_after(&self, id: EntryId) -> Option<QueueEntry> {
        let queue = lock_queue();
        let shuffled = queue.shuffle();
        queue
            .skip_after(SlotId(id.0))
            .map(|item| entry(item, shuffled))
    }
}

#[cfg(test)]
#[path = "../../tests/services/session/queue_test.rs"]
mod tests;
