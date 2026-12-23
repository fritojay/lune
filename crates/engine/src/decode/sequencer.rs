//! Decides which track is decoded next: it follows the [`Upcoming`] list,
//! and skips the tracks that can't be opened.

use std::collections::HashSet;

use super::source::Source;
use crate::queue::{EntryId, QueueEntry, Upcoming};

pub(super) const MAX_OPEN_ATTEMPTS: usize = 32;

pub(super) struct Sequencer {
    upcoming: Upcoming,
    /// Index in the upcoming entries of the next one to open.
    next: usize,
    /// The entry to go on from after [`Opening::Unfinished`].
    unopened: Option<QueueEntry>,
    /// The entry whose upcoming list was asked for.
    asked: Option<EntryId>,
    /// The first of the unplayable entries skipped since one had audio, so a
    /// repeating queue of them stops after one lap instead of going round
    /// forever.
    first_failed: Option<EntryId>,
    /// The upcoming entries that were unplayable: the track after one is
    /// still the right one to have buffered.
    failed: HashSet<EntryId>,
}

pub(super) enum Opening {
    Opened(QueueEntry, Source),
    /// [`MAX_OPEN_ATTEMPTS`] entries in a row were unplayable;
    /// [`Sequencer::resume`] tries the ones after them.
    Unfinished,
    /// The list ran out: the one after this entry is needed to go on.
    NeedsMore(EntryId),
    /// No entry is left, or every one is unplayable.
    NoneLeft,
}

/// How the buffered tracks compare to the upcoming ones.
pub(super) struct Checked {
    /// The last track, from the playing one on, that is still right.
    pub(super) last: QueueEntry,
    /// The timeline frame where the first wrong one starts.
    pub(super) wrong_from: Option<u64>,
}

impl Sequencer {
    pub(super) fn new() -> Self {
        Self {
            upcoming: unknown_after(EntryId(0)),
            next: 0,
            unopened: None,
            asked: None,
            first_failed: None,
            failed: HashSet::new(),
        }
    }

    /// Follows `upcoming` from its start.
    pub(super) fn follow(&mut self, upcoming: Upcoming) {
        self.failed
            .retain(|id| upcoming.entries.iter().any(|entry| entry.id == *id));
        self.upcoming = upcoming;
        self.next = 0;
    }

    /// Goes back to what follows `playing`, as what was buffered after it is
    /// discarded. Asks for the list again if it doesn't say.
    pub(super) fn rewind(&mut self, playing: EntryId) {
        if self.upcoming.after == playing {
            self.next = 0;
        } else if let Some(i) = self.upcoming.entries.iter().position(|e| e.id == playing) {
            self.next = i + 1;
        } else {
            self.follow(unknown_after(playing));
        }
    }

    /// Forgets the entries it was trying to open.
    pub(super) fn reset(&mut self) {
        self.unopened = None;
        self.asked = None;
        self.first_failed = None;
    }

    /// Whether [`Self::resume`] has entries to try.
    pub(super) fn is_unfinished(&self) -> bool {
        self.unopened.is_some()
    }

    /// Whether the list after `id` was asked for.
    pub(super) fn asked_for(&self, id: EntryId) -> bool {
        self.asked == Some(id)
    }

    /// The lap's first unplayable entry may have been removed, and a lap
    /// that waits for it would never end.
    pub(super) fn restart_lap(&mut self) {
        self.first_failed = None;
    }

    /// The entry couldn't be opened, or had no audio to play.
    pub(super) fn unplayable(&mut self, id: EntryId) {
        self.first_failed.get_or_insert(id);
        self.failed.insert(id);
    }

    /// The entry has audio. That it opened doesn't say so.
    pub(super) fn playable(&mut self, id: EntryId) {
        self.first_failed = None;
        self.failed.remove(&id);
    }

    /// Goes on after [`Opening::Unfinished`]; `None` if there is nothing to
    /// go on from.
    pub(super) fn resume(&mut self) -> Option<Opening> {
        let entry = self.unopened.take()?;
        Some(self.open(entry))
    }

    /// Opens what plays once `ended` has ended: itself to repeat it, unless
    /// it is unplayable.
    pub(super) fn open_after(&mut self, ended: &QueueEntry) -> Opening {
        if self.repeats(ended.id) {
            self.open(ended.clone())
        } else {
            self.open_next()
        }
    }

    pub(super) fn open(&mut self, entry: QueueEntry) -> Opening {
        self.open_from(Some(entry))
    }

    pub(super) fn open_next(&mut self) -> Opening {
        self.open_from(None)
    }

    /// Opens `entry`, or the first playable one upcoming. Gives up after
    /// [`MAX_OPEN_ATTEMPTS`] and leaves the rest to [`Self::resume`], so a
    /// queue of missing files (e.g. on an unmounted drive) can't stall
    /// command handling.
    fn open_from(&mut self, mut entry: Option<QueueEntry>) -> Opening {
        self.unopened = None;
        self.asked = None;
        let mut attempts = 0;
        loop {
            let Some(e) = entry.take().or_else(|| self.take_next()) else {
                if self.upcoming.complete {
                    break;
                }
                let entries = &self.upcoming.entries;
                let last = entries.last().map_or(self.upcoming.after, |e| e.id);
                self.asked = Some(last);
                return Opening::NeedsMore(last);
            };
            if self.first_failed == Some(e.id) {
                break;
            }
            if attempts == MAX_OPEN_ATTEMPTS {
                self.unopened = Some(e);
                return Opening::Unfinished;
            }
            attempts += 1;
            match Source::open(&e.path) {
                Ok(source) => return Opening::Opened(e, source),
                Err(err) => {
                    tracing::warn!(err = %err, "skipping unplayable track");
                    self.unplayable(e.id);
                }
            }
        }
        self.first_failed = None;
        Opening::NoneLeft
    }

    /// Compares the tracks `buffered` after `playing`, each with the timeline
    /// frame it starts at, to the upcoming ones. Whole entries are compared,
    /// so one whose gain changed is wrong too. The next one opened follows
    /// the last right one.
    pub(super) fn check(
        &mut self,
        playing: QueueEntry,
        buffered: impl IntoIterator<Item = (u64, QueueEntry)>,
    ) -> Checked {
        let mut last = playing;
        for (start, entry) in buffered {
            if !self.goes_on_with(&last, &entry) {
                return Checked {
                    last,
                    wrong_from: Some(start),
                };
            }
            last = entry;
        }
        Checked {
            last,
            wrong_from: None,
        }
    }

    /// Whether `entry` is what plays after `last`, past any that were
    /// unplayable. If so, the one after `entry` is next.
    pub(super) fn goes_on_with(&mut self, last: &QueueEntry, entry: &QueueEntry) -> bool {
        if self.repeats(last.id) {
            return last == entry;
        }
        let ahead = self.upcoming.entries.iter().enumerate().skip(self.next);
        for (i, upcoming) in ahead {
            if upcoming == entry {
                self.next = i + 1;
                return true;
            }
            if !self.failed.contains(&upcoming.id) {
                return false;
            }
        }
        false
    }

    fn repeats(&self, id: EntryId) -> bool {
        self.upcoming.repeat && self.upcoming.after == id && !self.failed.contains(&id)
    }

    fn take_next(&mut self) -> Option<QueueEntry> {
        let entry = self.upcoming.entries.get(self.next)?.clone();
        self.next += 1;
        Some(entry)
    }
}

/// The first of `entries` that can be opened.
pub(super) fn open_first(entries: Vec<QueueEntry>) -> Option<(QueueEntry, Source)> {
    entries
        .into_iter()
        .find_map(|entry| match Source::open(&entry.path) {
            Ok(source) => Some((entry, source)),
            Err(err) => {
                tracing::warn!(err = %err, "skipping unplayable track");
                None
            }
        })
}

fn unknown_after(after: EntryId) -> Upcoming {
    Upcoming {
        after,
        gain: None,
        repeat: false,
        entries: Vec::new(),
        complete: false,
    }
}

#[cfg(test)]
#[path = "../tests/decode/sequencer_test.rs"]
mod tests;
