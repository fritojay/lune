//! The play queue: a snapshot of tracks, separate from every view, so filter
//! changes and rescans never alter it.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, named_params};

use crate::lists::{self, ListId};
use crate::{Gains, Result};

/// One slot in the queue. The same track can be queued more than once, each
/// time in its own slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotId(pub u64);

#[derive(Debug, Clone, PartialEq)]
pub struct TrackRef {
    pub id: i64,
    pub path: PathBuf,
    pub replaygain: Gains,
}

/// What plays after the end of a track.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Repeat {
    /// The next item; playback stops after the last.
    #[default]
    Off,
    /// The next item; after the last, the first.
    All,
    /// The same item again. Skipping goes on as with [`Repeat::All`].
    One,
}

impl Repeat {
    pub const ALL: [Self; 3] = [Self::Off, Self::All, Self::One];

    /// The one after this, for a button that steps through them.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::All => 1,
            Self::One => 2,
        }
    }

    /// [`Repeat::Off`] for one this version doesn't have.
    pub fn from_index(index: i64) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub slot: SlotId,
    pub track_id: i64,
    pub path: PathBuf,
    /// As the library held it when the track was queued, or at its last
    /// [`Queue::refresh_gains`].
    pub replaygain: Gains,
}

#[derive(Debug, Clone)]
pub struct Queue {
    /// In play order (shuffled while shuffle is on).
    items: Vec<QueueItem>,
    /// While shuffle is on: every slot in the order it had before shuffling,
    /// with later additions placed as if shuffle were off.
    original: Option<Vec<SlotId>>,
    current: Option<SlotId>,
    /// Index of `current` in `items`. When the current item is removed, it
    /// stays where the item was, so playback continues with whatever took
    /// its place.
    cursor: usize,
    /// How far into this slot playback had got, to continue from there.
    resume: Option<(SlotId, Duration)>,
    repeat: Repeat,
    next_slot: u64,
    rng: u64,
}

/// What a cursor save stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueCursor {
    /// In the unshuffled order, as the queue is saved.
    current: Option<usize>,
    shuffle: bool,
    repeat: Repeat,
    resume: Duration,
}

/// What a queue save stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSnapshot {
    /// In the unshuffled order, as the queue is saved.
    track_ids: Vec<i64>,
    cursor: QueueCursor,
}

/// What an edit of the [`Queue`] changed, for its owner to pass on.
#[must_use = "the engine, the saved queue, and the UI need to know"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueChange {
    None,
    /// Which item is current, or that it is from its start again.
    Current,
    /// Shuffle or repeat, and so what plays next.
    Modes,
    /// Only the gains of items.
    Gains,
    /// Which items there are, or their order.
    Items,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            original: None,
            current: None,
            cursor: 0,
            resume: None,
            repeat: Repeat::Off,
            next_slot: 0,
            // Odd and nonzero, as xorshift needs.
            rng: RandomState::new().hash_one(0u8) | 1,
        }
    }
}

impl Queue {
    pub fn items(&self) -> &[QueueItem] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn shuffle(&self) -> bool {
        self.original.is_some()
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn set_repeat(&mut self, repeat: Repeat) -> QueueChange {
        if repeat == self.repeat {
            return QueueChange::None;
        }
        self.repeat = repeat;
        QueueChange::Modes
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.current_index().map(|i| &self.items[i])
    }

    /// The current item's slot, even once it is removed: it may play on.
    pub fn current_slot(&self) -> Option<SlotId> {
        self.current
    }

    /// The current item's index, if it is still in the queue.
    pub fn current_index(&self) -> Option<usize> {
        let current = self.current?;
        match self.items.get(self.cursor) {
            Some(item) if item.slot == current => Some(self.cursor),
            _ => None,
        }
    }

    /// Marks `slot` as the one playing (the engine reports it), from its start.
    pub fn set_current(&mut self, slot: SlotId) -> QueueChange {
        let Some(i) = self.index_of(slot) else {
            return QueueChange::None;
        };
        self.current = Some(slot);
        self.cursor = i;
        self.resume = None;
        QueueChange::Current
    }

    /// Where to start the current item when playback starts again.
    pub fn resume_position(&self) -> Duration {
        match (self.current(), self.resume) {
            (Some(item), Some((slot, position))) if item.slot == slot => position,
            _ => Duration::ZERO,
        }
    }

    /// Takes each item's gains from `gains_of` its track id, which is `None`
    /// for a track the library no longer lists.
    pub fn refresh_gains(&mut self, gains_of: impl Fn(i64) -> Option<Gains>) -> QueueChange {
        let mut change = QueueChange::None;
        for item in &mut self.items {
            if let Some(gains) = gains_of(item.track_id)
                && gains != item.replaygain
            {
                item.replaygain = gains;
                change = QueueChange::Gains;
            }
        }
        change
    }

    pub fn set_resume_position(&mut self, slot: SlotId, position: Duration) {
        self.resume = Some((slot, position));
    }

    pub fn cursor_state(&self) -> QueueCursor {
        QueueCursor {
            current: self.unshuffled_current_index(),
            shuffle: self.shuffle(),
            repeat: self.repeat,
            resume: self.resume_position(),
        }
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            track_ids: self.unshuffled_track_ids(),
            cursor: self.cursor_state(),
        }
    }

    /// Replaces the whole queue with `tracks` and makes `tracks[start]`
    /// current. With shuffle on, the new queue is shuffled with that track
    /// first.
    pub fn replace(
        &mut self,
        tracks: impl IntoIterator<Item = TrackRef>,
        start: usize,
    ) -> QueueChange {
        self.items = self.new_items(tracks);
        let start = self.items.get(start).map(|item| item.slot);
        self.current = start;
        self.cursor = 0;
        if let Some(slot) = start {
            self.cursor = self.index_of(slot).unwrap_or(0);
        }
        if self.shuffle() {
            self.original = Some(self.slots());
            self.shuffle_around_current();
        }
        QueueChange::Items
    }

    /// Inserts `tracks` right after the current item (at the front when
    /// nothing is current).
    pub fn play_next(&mut self, tracks: impl IntoIterator<Item = TrackRef>) -> QueueChange {
        let new = self.new_items(tracks);
        if new.is_empty() {
            return QueueChange::None;
        }
        let at = self.insertion_point();
        if let Some(original) = &mut self.original {
            let at = self
                .current
                .and_then(|c| original.iter().position(|&s| s == c))
                .map_or(0, |i| i + 1);
            original.splice(at..at, new.iter().map(|item| item.slot));
        }
        self.items.splice(at..at, new);
        QueueChange::Items
    }

    pub fn add(&mut self, tracks: impl IntoIterator<Item = TrackRef>) -> QueueChange {
        let new = self.new_items(tracks);
        if new.is_empty() {
            return QueueChange::None;
        }
        if let Some(original) = &mut self.original {
            original.extend(new.iter().map(|item| item.slot));
        }
        self.items.extend(new);
        QueueChange::Items
    }

    pub fn remove(&mut self, slots: &[SlotId]) -> QueueChange {
        let before = self.items.len();
        let remove: HashSet<SlotId> = slots.iter().copied().collect();
        let before_cursor = self.items[..self.cursor.min(self.items.len())]
            .iter()
            .filter(|item| remove.contains(&item.slot))
            .count();
        self.cursor -= before_cursor;
        self.items.retain(|item| !remove.contains(&item.slot));
        if let Some(original) = &mut self.original {
            original.retain(|slot| !remove.contains(slot));
        }
        if self.items.len() == before {
            QueueChange::None
        } else {
            QueueChange::Items
        }
    }

    /// Moves `slots` (kept in their queue order) so they sit before the item
    /// that was at index `to`, or at the end when `to` is past the end.
    pub fn move_to(&mut self, slots: &[SlotId], to: usize) -> QueueChange {
        let before = self.slots();
        let moving: HashSet<SlotId> = slots.iter().copied().collect();
        lists::move_picked(&mut self.items, |_, item| moving.contains(&item.slot), to);
        self.relocate_cursor();
        if self.slots() == before {
            QueueChange::None
        } else {
            QueueChange::Items
        }
    }

    pub fn clear(&mut self) -> QueueChange {
        if self.items.is_empty() && self.current.is_none() {
            return QueueChange::None;
        }
        self.items.clear();
        if let Some(original) = &mut self.original {
            original.clear();
        }
        self.current = None;
        self.cursor = 0;
        QueueChange::Items
    }

    /// Turning shuffle on puts the current item first and shuffles the rest.
    /// Turning it off restores the order from before, including later edits.
    pub fn set_shuffle(&mut self, on: bool) -> QueueChange {
        if on == self.shuffle() {
            return QueueChange::None;
        }
        if on {
            self.original = Some(self.slots());
            self.shuffle_around_current();
        } else if let Some(original) = self.original.take() {
            let mut by_slot: std::collections::HashMap<SlotId, QueueItem> =
                self.items.drain(..).map(|item| (item.slot, item)).collect();
            self.items = original
                .iter()
                .filter_map(|slot| by_slot.remove(slot))
                .collect();
            self.relocate_cursor();
        }
        QueueChange::Modes
    }

    /// Whether `slot` plays again when it ends.
    pub fn repeats(&self, slot: SlotId) -> bool {
        self.repeat == Repeat::One && self.index_of(slot).is_some()
    }

    /// The items after `slot`, where skipping forward goes: past the last to
    /// the first, without end, while any repeat is on. If `slot` was the
    /// current item and has been removed, the first is the one that took its
    /// place.
    pub fn after(&self, slot: SlotId) -> impl Iterator<Item = &QueueItem> {
        let start = match self.index_of(slot) {
            Some(i) => Some(i + 1),
            None => self.place_of(slot),
        };
        let rest = start.and_then(|i| self.items.get(i..)).unwrap_or_default();
        let again = match self.repeat {
            Repeat::All | Repeat::One if start.is_some() => &self.items[..],
            _ => &[],
        };
        rest.iter().chain(again.iter().cycle())
    }

    /// The items before `slot`, nearest first, where skipping back goes: past
    /// the first to the last, without end, while any repeat is on.
    pub fn before(&self, slot: SlotId) -> impl Iterator<Item = &QueueItem> {
        let place = self.place_of(slot);
        let rest = place.and_then(|i| self.items.get(..i)).unwrap_or_default();
        let again = match self.repeat {
            Repeat::All | Repeat::One if place.is_some() => &self.items[..],
            _ => &[],
        };
        rest.iter().rev().chain(again.iter().rev().cycle())
    }

    /// Where `slot` is, or for the current item since removed, where it was.
    fn place_of(&self, slot: SlotId) -> Option<usize> {
        match self.index_of(slot) {
            Some(i) => Some(i),
            None if self.current == Some(slot) => Some(self.cursor),
            None => None,
        }
    }

    pub fn index_of(&self, slot: SlotId) -> Option<usize> {
        // The cursor is the common case (the engine asks about the playing item).
        if self.items.get(self.cursor).is_some_and(|i| i.slot == slot) {
            return Some(self.cursor);
        }
        self.items.iter().position(|item| item.slot == slot)
    }

    /// Rebuilds a queue loaded from the database, from its unshuffled order.
    /// A shuffled queue is shuffled anew, with the current item first.
    pub(crate) fn restore(
        tracks: Vec<TrackRef>,
        shuffle: bool,
        repeat: Repeat,
        cursor: Option<usize>,
        resume: Duration,
    ) -> Self {
        let mut queue = Self {
            repeat,
            ..Self::default()
        };
        queue.items = queue.new_items(tracks);
        if let Some(item) = cursor.and_then(|c| queue.items.get(c)) {
            queue.current = Some(item.slot);
            queue.cursor = cursor.unwrap_or(0);
            queue.resume = Some((item.slot, resume));
        }
        let _ = queue.set_shuffle(shuffle);
        queue
    }

    /// The track ids in the order shuffle off would put them.
    pub(crate) fn unshuffled_track_ids(&self) -> Vec<i64> {
        match &self.original {
            None => self.items.iter().map(|item| item.track_id).collect(),
            Some(original) => {
                let track_id: HashMap<SlotId, i64> = self
                    .items
                    .iter()
                    .map(|item| (item.slot, item.track_id))
                    .collect();
                original
                    .iter()
                    .filter_map(|slot| track_id.get(slot).copied())
                    .collect()
            }
        }
    }

    /// The current item's index in [`Queue::unshuffled_track_ids`].
    pub(crate) fn unshuffled_current_index(&self) -> Option<usize> {
        let i = self.current_index()?;
        match &self.original {
            None => Some(i),
            Some(original) => original.iter().position(|&slot| slot == self.items[i].slot),
        }
    }

    fn new_items(&mut self, tracks: impl IntoIterator<Item = TrackRef>) -> Vec<QueueItem> {
        tracks
            .into_iter()
            .map(
                |TrackRef {
                     id,
                     path,
                     replaygain,
                 }| {
                    let slot = SlotId(self.next_slot);
                    self.next_slot += 1;
                    QueueItem {
                        slot,
                        track_id: id,
                        path,
                        replaygain,
                    }
                },
            )
            .collect()
    }

    fn slots(&self) -> Vec<SlotId> {
        self.items.iter().map(|item| item.slot).collect()
    }

    fn insertion_point(&self) -> usize {
        match self.current_index() {
            Some(i) => i + 1,
            // The current item was removed: insert where it was.
            None if self.current.is_some() => self.cursor.min(self.items.len()),
            None => 0,
        }
    }

    fn relocate_cursor(&mut self) {
        if let Some(i) = self.current.and_then(|c| self.index_of(c)) {
            self.cursor = i;
        }
    }

    fn shuffle_around_current(&mut self) {
        let first = match self.current_index() {
            Some(i) => {
                self.items.swap(0, i);
                1
            }
            None => 0,
        };
        // Fisher-Yates over everything after the current item.
        for i in (first + 1..self.items.len()).rev() {
            let j = first + (self.next_random() % (i - first + 1) as u64) as usize;
            self.items.swap(i, j);
        }
        self.relocate_cursor();
    }

    fn next_random(&mut self) -> u64 {
        // xorshift64*: plenty for shuffling, and needs no extra crate.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Replaces the saved queue with `queue`, in one transaction. The queue is
/// saved unshuffled: a shuffled order lasts only until the app quits.
pub(crate) fn save(conn: &mut Connection, snapshot: &QueueSnapshot) -> Result<()> {
    // Immediate, as it reads what is stored before writing: a read that is
    // then upgraded fails at once if another connection wrote meanwhile.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    lists::save_items(&tx, ListId::QUEUE, &snapshot.track_ids)?;
    save_cursor(&tx, &snapshot.cursor)?;
    tx.commit()?;
    Ok(())
}

/// Saves only which item is current, where to resume it, and the shuffle and
/// repeat modes: cheap enough to run on every track change.
pub(crate) fn save_cursor(conn: &Connection, cursor: &QueueCursor) -> Result<()> {
    conn.execute(
        "INSERT INTO queue_state (id, cursor, shuffle, repeat, resume_ms)
             VALUES (1, :cursor, :shuffle, :repeat, :resume_ms)
         ON CONFLICT (id) DO UPDATE SET cursor = excluded.cursor, shuffle = excluded.shuffle,
             repeat = excluded.repeat, resume_ms = excluded.resume_ms",
        named_params! {
            ":cursor": cursor.current.map(|i| i as i64),
            ":shuffle": cursor.shuffle,
            ":repeat": cursor.repeat.index() as i64,
            ":resume_ms": i64::try_from(cursor.resume.as_millis()).unwrap_or(i64::MAX),
        },
    )?;
    Ok(())
}

/// Loads the saved queue. Tracks deleted from the library since are dropped;
/// missing ones stay, as their files may come back (playback skips them).
pub(crate) fn load(conn: &Connection) -> Result<Queue> {
    let (cursor, shuffle, repeat, resume_ms): (Option<i64>, bool, i64, i64) = conn
        .query_row(
            "SELECT cursor, shuffle, repeat, resume_ms FROM queue_state WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get("cursor")?,
                    row.get("shuffle")?,
                    row.get("repeat")?,
                    row.get("resume_ms")?,
                ))
            },
        )
        .optional()?
        .unwrap_or((None, false, 0, 0));
    let mut tracks = Vec::new();
    let mut new_cursor = None;
    for (position, (_, track)) in lists::load_items(conn, ListId::QUEUE)?
        .into_iter()
        .enumerate()
    {
        let Some(track) = track else { continue };
        if Some(position as i64) == cursor {
            new_cursor = Some(tracks.len());
        }
        tracks.push(track);
    }
    let resume = Duration::from_millis(u64::try_from(resume_ms).unwrap_or(0));
    Ok(Queue::restore(
        tracks,
        shuffle,
        Repeat::from_index(repeat),
        new_cursor,
        resume,
    ))
}

#[cfg(test)]
#[path = "tests/queue_test.rs"]
mod tests;
