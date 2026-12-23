//! The play queue, on the UI thread. The [`QueueManager`] owns it: every edit
//! goes through it, and it passes what changed on to the engine, the saved
//! queue, and the UI. What an edit does to the queue is up to [`Queue`].

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use lune_core::{
    GainSource, Gains, Queue, QueueChange, QueueItem, Repeat, SlotId, TrackRef, Unity,
};
use lune_engine::{EntryId, Event, PlayId, QueueEntry, Upcoming};

use super::saves::{Save, save};
use super::{Change, notify, record_play};

/// Entries the engine is told of ahead: enough to fill its buffer with short
/// tracks, and to play on for long while the UI thread is busy.
const UPCOMING: usize = 32;
/// Unplayable entries skipped at most when going back.
const PREVIOUS: usize = 32;

/// The engine, as far as the queue goes.
pub trait QueuePlayer {
    fn play(&self, play: PlayId, entry: QueueEntry, position: Duration, upcoming: Upcoming);
    fn skip_to(&self, play: PlayId, entry: QueueEntry, upcoming: Upcoming);
    fn previous(&self, play: PlayId, entries: Vec<QueueEntry>);
    fn stop(&self, play: PlayId);
    fn set_upcoming(&self, upcoming: Upcoming);
}

/// Each edit changes the queue, then tells whoever needs to know. None of
/// those edits the queue in return: what the engine reports comes in through
/// [`Self::on_event`].
pub struct QueueManager {
    queue: RefCell<Rc<Queue>>,
    player: RefCell<Option<Arc<dyn QueuePlayer>>>,
    gain_source: RefCell<Arc<dyn GainSource>>,
    save: Box<dyn Fn(Save)>,
    /// Of the last thing the engine was told to play or stop. Events of
    /// earlier ones, or of an engine since closed, are out of date.
    play: Cell<PlayId>,
    /// Whether the engine was told to play and hasn't come to an end.
    active: Cell<bool>,
    /// The entry and playthrough last heard, until playback ends.
    heard: Cell<Option<(EntryId, u64)>>,
}

thread_local! {
    static QUEUE: Rc<QueueManager> = Rc::new(QueueManager::new(save));
}

static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();

/// Makes this the only thread that may use [`queue`]. Tests don't call it, as
/// each runs on a thread, and with a queue, of its own.
pub fn set_ui_thread() {
    UI_THREAD.get_or_init(|| thread::current().id());
}

/// The app's queue. Panics off the UI thread, which would get an empty queue
/// of its own and save it over the user's.
pub fn queue() -> Rc<QueueManager> {
    assert_on(UI_THREAD.get());
    QUEUE.with(Rc::clone)
}

fn assert_on(ui_thread: Option<&ThreadId>) {
    assert!(
        ui_thread.is_none_or(|&id| id == thread::current().id()),
        "the queue is used on the UI thread only"
    );
}

impl QueueManager {
    fn new(save: impl Fn(Save) + 'static) -> Self {
        Self {
            queue: RefCell::default(),
            player: RefCell::default(),
            gain_source: RefCell::new(Arc::new(Unity)),
            save: Box::new(save),
            play: Cell::default(),
            active: Cell::new(false),
            heard: Cell::new(None),
        }
    }

    /// The queue as it is now. Later edits don't change it.
    pub fn get(&self) -> Rc<Queue> {
        Rc::clone(&self.queue.borrow())
    }

    /// Starts with the saved queue. The catalog that comes with it tells the
    /// UI.
    pub fn load(&self, queue: Queue) {
        *self.queue.borrow_mut() = Rc::new(queue);
    }

    /// Plays on `player` from now on.
    pub fn connect(&self, player: Arc<dyn QueuePlayer>) {
        *self.player.borrow_mut() = Some(player);
    }

    /// Lets go of the player, which is closing.
    pub fn disconnect(&self) {
        *self.player.borrow_mut() = None;
        self.next_play(false);
        self.heard.set(None);
    }

    /// Replaces the queue with `tracks` and plays from `start`.
    pub fn play_tracks(&self, tracks: Vec<TrackRef>, start: usize) {
        self.edit(|queue| queue.replace(tracks, start));
        self.play_current(Duration::ZERO);
    }

    pub fn play_row(&self, row: usize) {
        let Some(slot) = self.get().items().get(row).map(|item| item.slot) else {
            return;
        };
        self.edit(|queue| queue.set_current(slot));
        self.play_current(Duration::ZERO);
    }

    /// Plays the current item from where it was left, or the first one.
    pub fn play(&self) {
        let (first, position) = {
            let queue = self.get();
            let first = queue.items().first().map(|item| item.slot);
            let first = first.filter(|_| queue.current().is_none());
            (first, queue.resume_position())
        };
        if let Some(first) = first {
            self.edit(|queue| queue.set_current(first));
        }
        self.play_current(position);
    }

    /// Goes on from `position` in `slot`, on a new player.
    pub fn go_on_from(&self, slot: SlotId, position: Duration, playing: bool) {
        // The old player may have gone on to it without saying so in time.
        if self.get().current_slot() != Some(slot) {
            self.edit(|queue| queue.set_current(slot));
        }
        self.set_position(slot, position);
        if playing && self.get().current_slot() == Some(slot) {
            self.play_current(position);
        }
    }

    /// Does nothing while nothing plays, like [`Self::previous`].
    pub fn next(&self) {
        let (true, Some(current)) = (self.active.get(), self.get().current_slot()) else {
            return;
        };
        let Some(next) = self.get().after(current).next().cloned() else {
            self.stop();
            return;
        };
        self.edit(|queue| queue.set_current(next.slot));
        self.tell_player(|player| {
            let upcoming = self.upcoming(next.slot);
            player.skip_to(self.next_play(true), self.entry(&next), upcoming);
        });
    }

    /// Goes to the nearest item before the current one that plays, or to the
    /// start of the current one.
    pub fn previous(&self) {
        let (true, Some(current)) = (self.active.get(), self.get().current_slot()) else {
            return;
        };
        let before: Vec<QueueEntry> = self
            .get()
            .before(current)
            .take(PREVIOUS)
            .map(|item| self.entry(item))
            .collect();
        // The likely one, so going back again starts from there. The engine
        // says if it went to another.
        if let Some(previous) = before.first() {
            self.edit(|queue| queue.set_current(SlotId(previous.id.0)));
        }
        self.tell_player(|player| player.previous(self.next_play(true), before));
    }

    pub fn stop(&self) {
        self.tell_player(|player| player.stop(self.next_play(false)));
    }

    /// Empties the queue and stops.
    pub fn clear(&self) {
        self.edit(Queue::clear);
        self.stop();
    }

    /// Inserts `tracks` after the current one.
    pub fn play_next(&self, tracks: Vec<TrackRef>) {
        self.edit(|queue| queue.play_next(tracks));
    }

    pub fn add(&self, tracks: Vec<TrackRef>) {
        self.edit(|queue| queue.add(tracks));
    }

    pub fn remove_rows(&self, rows: &[usize]) {
        let slots = slots(&self.get(), rows);
        self.edit(|queue| queue.remove(&slots));
    }

    /// Moves `rows`, keeping their order, to before the row now at `to`.
    pub fn move_rows(&self, rows: &[usize], to: usize) {
        let slots = slots(&self.get(), rows);
        self.edit(|queue| queue.move_to(&slots, to));
    }

    /// Takes out tracks deleted from the library. A playing one plays on, and
    /// the one that took its place follows.
    pub fn forget_tracks(&self, track_ids: &HashSet<i64>) {
        let slots: Vec<SlotId> = self
            .get()
            .items()
            .iter()
            .filter(|item| track_ids.contains(&item.track_id))
            .map(|item| item.slot)
            .collect();
        self.edit(|queue| queue.remove(&slots));
    }

    pub fn set_shuffle(&self, on: bool) {
        self.edit(|queue| queue.set_shuffle(on));
    }

    pub fn set_repeat(&self, repeat: Repeat) {
        self.edit(|queue| queue.set_repeat(repeat));
    }

    /// See [`Queue::refresh_gains`].
    pub fn refresh_gains(&self, gains_of: impl Fn(i64) -> Option<Gains>) {
        self.edit(|queue| queue.refresh_gains(gains_of));
    }

    /// Plays at the gains `source` chooses from now on.
    pub fn set_gain_source(&self, source: Arc<dyn GainSource>) {
        *self.gain_source.borrow_mut() = source;
        self.send_upcoming();
    }

    /// Playback has got to `position` in `slot`. Saved with the next save.
    pub fn set_position(&self, slot: SlotId, position: Duration) {
        Rc::make_mut(&mut self.queue.borrow_mut()).set_resume_position(slot, position);
    }

    /// Saves where playback has got to, before quitting.
    pub fn save_position(&self) {
        (self.save)(Save::Cursor(self.get().cursor_state()));
    }

    pub fn on_event(&self, event: Event) {
        match event {
            Event::Started {
                play,
                entry,
                playthrough,
            } if play == self.play.get() => self.started(entry, playthrough),
            Event::Ended { play } if play == self.play.get() => {
                self.active.set(false);
                if let Some((entry, _)) = self.heard.take() {
                    self.set_position(SlotId(entry.0), Duration::ZERO);
                }
            }
            Event::Started { .. } | Event::Ended { .. } => {}
            Event::NeedsMore { after } => {
                let upcoming = self.upcoming(SlotId(after.0));
                self.tell_player(|player| player.set_upcoming(upcoming));
            }
        }
    }

    fn started(&self, entry: EntryId, playthrough: u64) {
        let slot = SlotId(entry.0);
        // The same entry with a new playthrough is a repeat, and one still in
        // the last playthrough heard went back to its start.
        let new = self.heard.replace(Some((entry, playthrough))) != Some((entry, playthrough));
        self.edit(|queue| queue.set_current(slot));
        if new && let Some(item) = self.get().current().filter(|item| item.slot == slot) {
            record_play(item.track_id);
        }
    }

    /// The one way the queue is edited.
    fn edit(&self, edit: impl FnOnce(&mut Queue) -> QueueChange) {
        let change = edit(Rc::make_mut(&mut self.queue.borrow_mut()));
        self.publish(change);
    }

    fn publish(&self, change: QueueChange) {
        if change != QueueChange::None {
            self.send_upcoming();
        }
        match change {
            QueueChange::None | QueueChange::Gains => {}
            QueueChange::Current => (self.save)(Save::TrackChanged(self.get().cursor_state())),
            // The queue is saved unshuffled, so its order hasn't changed.
            QueueChange::Modes => {
                (self.save)(Save::Cursor(self.get().cursor_state()));
                notify(Change::Queue);
            }
            QueueChange::Items => {
                (self.save)(Save::Queue(self.get().snapshot()));
                notify(Change::Queue);
            }
        }
    }

    fn send_upcoming(&self) {
        if let Some(current) = self.get().current_slot() {
            let upcoming = self.upcoming(current);
            self.tell_player(|player| player.set_upcoming(upcoming));
        }
    }

    fn play_current(&self, position: Duration) {
        let queue = self.get();
        if let Some(item) = queue.current() {
            self.tell_player(|player| {
                let upcoming = self.upcoming(item.slot);
                player.play(self.next_play(true), self.entry(item), position, upcoming);
            });
        }
    }

    fn tell_player(&self, tell: impl FnOnce(&dyn QueuePlayer)) {
        let player = self.player.borrow().clone();
        if let Some(player) = player {
            tell(&*player);
        }
    }

    fn next_play(&self, active: bool) -> PlayId {
        let play = PlayId(self.play.get().0 + 1);
        self.play.set(play);
        self.active.set(active);
        play
    }

    fn upcoming(&self, slot: SlotId) -> Upcoming {
        let queue = self.get();
        let item = queue.index_of(slot).map(|i| &queue.items()[i]);
        let entries: Vec<QueueEntry> = queue
            .after(slot)
            .take(UPCOMING)
            .map(|item| self.entry(item))
            .collect();
        Upcoming {
            after: EntryId(slot.0),
            gain: item.map(|item| self.entry(item).gain),
            repeat: queue.repeats(slot),
            complete: entries.len() < UPCOMING,
            entries,
        }
    }

    fn entry(&self, item: &QueueItem) -> QueueEntry {
        let shuffled = self.queue.borrow().shuffle();
        QueueEntry {
            gain: self.gain_source.borrow().gain(&item.replaygain, shuffled),
            ..QueueEntry::new(EntryId(item.slot.0), item.path.clone())
        }
    }
}

fn slots(queue: &Queue, rows: &[usize]) -> Vec<SlotId> {
    rows.iter()
        .filter_map(|&row| queue.items().get(row))
        .map(|item| item.slot)
        .collect()
}

#[cfg(test)]
#[path = "../../tests/services/session/queue_test.rs"]
mod tests;
