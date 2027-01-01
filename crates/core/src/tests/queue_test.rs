#![expect(
    unused_must_use,
    reason = "each edit is checked against the model, not by what it says changed"
)]

use proptest::prelude::*;
use proptest::sample::Index;

use super::*;
use crate::db;
use crate::test_util::library_with_tracks;

fn tracks(ids: impl IntoIterator<Item = i64>) -> Vec<TrackRef> {
    ids.into_iter()
        .map(|id| TrackRef {
            id,
            path: PathBuf::from(format!("{id}.mp3")),
            replaygain: Gains::default(),
        })
        .collect()
}

fn ids(queue: &Queue) -> Vec<i64> {
    queue.items().iter().map(|item| item.track_id).collect()
}

fn queue_of(ids: impl IntoIterator<Item = i64>, start: usize) -> Queue {
    let mut queue = Queue::default();
    queue.replace(tracks(ids), start);
    queue
}

#[test]
fn shuffle_is_a_permutation_with_the_current_track_first() {
    let list: Vec<i64> = (1..=50).collect();
    let mut queue = queue_of(list.clone(), 20);
    queue.set_shuffle(true);
    assert!(queue.shuffle());
    assert_eq!(queue.items()[0].track_id, 21);
    assert_eq!(queue.current().unwrap().track_id, 21);
    let mut shuffled = ids(&queue);
    assert_ne!(shuffled, list, "50 tracks came back in order");
    shuffled.sort_unstable();
    assert_eq!(shuffled, list);
}

#[test]
fn an_empty_database_loads_an_empty_queue() {
    let conn = db::open_in_memory().unwrap();
    let queue = load(&conn).unwrap();
    assert!(queue.is_empty());
    assert!(!queue.shuffle());
}

#[test]
fn tracks_deleted_from_the_library_are_dropped_on_load() {
    let mut conn = db::open_in_memory().unwrap();
    library_with_tracks(&conn, &[1, 2, 3, 4]);
    let mut queue = queue_of([1, 2, 3, 4], 3);
    queue.set_shuffle(true);
    queue.set_shuffle(false);
    queue.set_shuffle(true);
    save(&mut conn, &queue.snapshot()).unwrap();
    conn.execute("DELETE FROM tracks WHERE id IN (1, 3)", [])
        .unwrap();

    let mut loaded = load(&conn).unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded.current().unwrap().track_id, 4);
    loaded.set_shuffle(false);
    assert_eq!(ids(&loaded), [2, 4]);
}

#[test]
fn a_deleted_current_track_loads_with_nothing_current() {
    let mut conn = db::open_in_memory().unwrap();
    library_with_tracks(&conn, &[1, 2]);
    save(&mut conn, &queue_of([1, 2], 1).snapshot()).unwrap();
    conn.execute("DELETE FROM tracks WHERE id = 2", []).unwrap();
    let loaded = load(&conn).unwrap();
    assert_eq!(ids(&loaded), [1]);
    assert!(loaded.current().is_none());
}

#[test]
fn missing_tracks_stay_in_the_loaded_queue() {
    let mut conn = db::open_in_memory().unwrap();
    library_with_tracks(&conn, &[1, 2, 3]);
    save(&mut conn, &queue_of([1, 2, 3], 1).snapshot()).unwrap();
    conn.execute("UPDATE tracks SET missing_ns = 1 WHERE id = 2", [])
        .unwrap();
    let queue = load(&conn).unwrap();
    assert_eq!(ids(&queue), [1, 2, 3]);
    assert_eq!(queue.current_index(), Some(1), "the cursor stays on it");
}

#[test]
fn a_loaded_queue_carries_each_tracks_replaygain_as_the_library_holds_it() {
    let mut conn = db::open_in_memory().unwrap();
    library_with_tracks(&conn, &[1, 2]);
    save(&mut conn, &queue_of([1, 2, 1], 0).snapshot()).unwrap();
    conn.execute(
        "UPDATE tracks SET rg_track_gain = -6.5, rg_track_peak = 0.75, rg_album_gain = -7.0,
                           rg_album_peak = 1.25
         WHERE id = 1",
        [],
    )
    .unwrap();

    let queue = load(&conn).unwrap();
    let gains: Vec<Gains> = queue.items().iter().map(|item| item.replaygain).collect();
    let tagged = Gains {
        track_gain: Some(-6.5),
        track_peak: Some(0.75),
        album_gain: Some(-7.0),
        album_peak: Some(1.25),
    };
    assert_eq!(gains, [tagged, Gains::default(), tagged]);
}

#[test]
fn refreshed_gains_reach_every_queued_slot_of_a_track_the_library_still_lists() {
    let mut queue = queue_of([1, 2, 1, 3], 0);
    let tagged = Gains {
        track_gain: Some(-6.0),
        ..Gains::default()
    };
    let lookup = |id| match id {
        1 => Some(tagged),
        2 => Some(Gains::default()),
        _ => None,
    };
    assert_eq!(queue.refresh_gains(lookup), QueueChange::Gains);
    let gains: Vec<Gains> = queue.items().iter().map(|item| item.replaygain).collect();
    assert_eq!(gains, [tagged, Gains::default(), tagged, Gains::default()]);
    assert_eq!(
        queue.refresh_gains(lookup),
        QueueChange::None,
        "nothing changed the second time"
    );
    assert_eq!(ids(&queue), [1, 2, 1, 3]);
}

#[derive(Debug, Clone)]
enum Op {
    Replace(Vec<i64>, usize),
    PlayNext(Vec<i64>),
    Add(Vec<i64>),
    Remove(Vec<Index>),
    Insert(Vec<i64>, usize),
    MoveTo(Vec<Index>, usize),
    SetCurrent(Index),
    SetResume(Index, Duration),
    Clear,
    Shuffle(bool),
    SetRepeat(Repeat),
}

fn arb_track_ids() -> impl Strategy<Value = Vec<i64>> {
    prop::collection::vec(1..=5i64, 0..5)
}

fn arb_op() -> impl Strategy<Value = Op> {
    let picks = || prop::collection::vec(any::<Index>(), 0..3);
    prop_oneof![
        (arb_track_ids(), 0..6usize).prop_map(|(ids, start)| Op::Replace(ids, start)),
        arb_track_ids().prop_map(Op::PlayNext),
        arb_track_ids().prop_map(Op::Add),
        (arb_track_ids(), 0..8usize).prop_map(|(ids, to)| Op::Insert(ids, to)),
        picks().prop_map(Op::Remove),
        (picks(), 0..8usize).prop_map(|(picks, to)| Op::MoveTo(picks, to)),
        any::<Index>().prop_map(Op::SetCurrent),
        (any::<Index>(), any::<u32>())
            .prop_map(|(pick, ms)| Op::SetResume(pick, Duration::from_millis(ms.into()))),
        Just(Op::Clear),
        any::<bool>().prop_map(Op::Shuffle),
        prop::sample::select(&Repeat::ALL[..]).prop_map(Op::SetRepeat),
    ]
}

/// The queue as plain lists: what plays in order, the order to restore when
/// shuffle goes off, and where the current item is (or was, once removed).
#[derive(Default)]
struct Model {
    items: Vec<(SlotId, i64)>,
    original: Option<Vec<SlotId>>,
    current: Option<SlotId>,
    place: usize,
    resume: Option<(SlotId, Duration)>,
    repeat: Repeat,
}

impl Model {
    /// The track ids in the order shuffle off puts them, as a save stores them.
    fn unshuffled_ids(&self) -> Vec<i64> {
        let id = |slot: &SlotId| {
            self.items
                .iter()
                .find(|(s, _)| s == slot)
                .map(|&(_, id)| id)
        };
        match &self.original {
            None => self.items.iter().map(|&(_, id)| id).collect(),
            Some(original) => original.iter().filter_map(id).collect(),
        }
    }

    fn position(&self, slot: SlotId) -> Option<usize> {
        self.items.iter().position(|&(s, _)| s == slot)
    }

    fn current_index(&self) -> Option<usize> {
        self.current.and_then(|c| self.position(c))
    }

    fn slots(&self, picks: &[Index]) -> Vec<SlotId> {
        if self.items.is_empty() {
            return Vec::new();
        }
        picks
            .iter()
            .map(|pick| self.items[pick.index(self.items.len())].0)
            .collect()
    }

    /// Takes the order `queue` shuffled into, after checking it is a
    /// permutation with the current item first.
    fn adopt_shuffle(&mut self, queue: &Queue) {
        let shuffled: Vec<(SlotId, i64)> =
            queue.items().iter().map(|i| (i.slot, i.track_id)).collect();
        let (mut a, mut b) = (shuffled.clone(), self.items.clone());
        a.sort_by_key(|&(s, _)| s.0);
        b.sort_by_key(|&(s, _)| s.0);
        assert_eq!(a, b, "shuffling keeps every item");
        if self.current_index().is_some() {
            assert_eq!(
                Some(shuffled[0].0),
                self.current,
                "the current item goes first"
            );
            self.place = 0;
        }
        self.items = shuffled;
    }

    fn apply(&mut self, op: &Op, queue: &mut Queue) {
        let new = |queue: &Queue, from: usize| -> Vec<(SlotId, i64)> {
            queue.items()[from..]
                .iter()
                .map(|i| (i.slot, i.track_id))
                .collect()
        };
        match op {
            Op::Replace(ids, start) => {
                queue.replace(tracks(ids.clone()), *start);
                let started = queue.current().map(|i| i.track_id);
                assert_eq!(started, ids.get(*start).copied());
                let mut items = queue.items().to_vec();
                // Shuffle may have reordered them; slots count up as items are added.
                items.sort_by_key(|i| i.slot.0);
                self.items = items.iter().map(|i| (i.slot, i.track_id)).collect();
                assert_eq!(self.items.iter().map(|&(_, t)| t).collect::<Vec<_>>(), *ids);
                self.current = self.items.get(*start).map(|&(s, _)| s);
                self.place = if self.current.is_some() { *start } else { 0 };
                if self.original.is_some() {
                    self.original = Some(self.items.iter().map(|&(s, _)| s).collect());
                    self.adopt_shuffle(queue);
                }
            }
            Op::PlayNext(ids) => {
                let at = match self.current_index() {
                    Some(i) => i + 1,
                    None if self.current.is_some() => self.place.min(self.items.len()),
                    None => 0,
                };
                queue.play_next(tracks(ids.clone()));
                let added: Vec<(SlotId, i64)> =
                    new(queue, at).into_iter().take(ids.len()).collect();
                assert_eq!(added.iter().map(|&(_, t)| t).collect::<Vec<_>>(), *ids);
                if let Some(original) = &mut self.original {
                    let after = self
                        .current
                        .and_then(|c| original.iter().position(|&s| s == c));
                    let o = after.map_or(0, |i| i + 1);
                    original.splice(o..o, added.iter().map(|&(s, _)| s));
                }
                self.items.splice(at..at, added);
            }
            Op::Add(ids) => {
                let from = self.items.len();
                queue.add(tracks(ids.clone()));
                let added = new(queue, from);
                assert_eq!(added.iter().map(|&(_, t)| t).collect::<Vec<_>>(), *ids);
                if let Some(original) = &mut self.original {
                    original.extend(added.iter().map(|&(s, _)| s));
                }
                self.items.extend(added);
            }
            Op::Insert(ids, to) => {
                let to = (*to).min(self.items.len());
                queue.insert(tracks(ids.clone()), to);
                let added: Vec<(SlotId, i64)> =
                    new(queue, to).into_iter().take(ids.len()).collect();
                assert_eq!(added.iter().map(|&(_, t)| t).collect::<Vec<_>>(), *ids);
                if let Some(original) = &mut self.original {
                    original.extend(added.iter().map(|&(s, _)| s));
                }
                if to < self.place {
                    self.place += added.len();
                }
                self.items.splice(to..to, added);
                if let Some(i) = self.current_index() {
                    self.place = i;
                }
            }
            Op::Remove(picks) => {
                let slots = self.slots(picks);
                queue.remove(&slots);
                let gone = |s: &SlotId| slots.contains(s);
                self.place -= self.items[..self.place.min(self.items.len())]
                    .iter()
                    .filter(|(s, _)| gone(s))
                    .count();
                self.items.retain(|(s, _)| !gone(s));
                if let Some(original) = &mut self.original {
                    original.retain(|s| !gone(s));
                }
            }
            Op::MoveTo(picks, to) => {
                let slots = self.slots(picks);
                queue.move_to(&slots, *to);
                let to = (*to).min(self.items.len());
                let (moved, mut rest): (Vec<_>, Vec<_>) =
                    self.items.iter().partition(|(s, _)| slots.contains(s));
                let at = to
                    - self.items[..to]
                        .iter()
                        .filter(|(s, _)| slots.contains(s))
                        .count();
                rest.splice(at..at, moved);
                self.items = rest;
                if let Some(i) = self.current_index() {
                    self.place = i;
                }
            }
            Op::SetCurrent(pick) => {
                if let Some(&slot) = self.slots(&[*pick]).first() {
                    queue.set_current(slot);
                    self.current = Some(slot);
                    self.place = self.position(slot).unwrap();
                    self.resume = None;
                }
            }
            Op::SetResume(pick, position) => {
                if let Some(&slot) = self.slots(&[*pick]).first() {
                    queue.set_resume_position(slot, *position);
                    self.resume = Some((slot, *position));
                }
            }
            Op::Clear => {
                queue.clear();
                *self = Model {
                    original: self.original.as_ref().map(|_| Vec::new()),
                    repeat: self.repeat,
                    ..Model::default()
                };
            }
            Op::SetRepeat(repeat) => {
                queue.set_repeat(*repeat);
                self.repeat = *repeat;
            }
            Op::Shuffle(on) => {
                queue.set_shuffle(*on);
                match (*on, self.original.take()) {
                    (true, None) => {
                        self.original = Some(self.items.iter().map(|&(s, _)| s).collect());
                        self.adopt_shuffle(queue);
                    }
                    (false, Some(original)) => {
                        let track = |slot| self.items.iter().find(|&&(s, _)| s == slot).unwrap().1;
                        self.items = original.iter().map(|&s| (s, track(s))).collect();
                        if let Some(i) = self.current_index() {
                            self.place = i;
                        }
                    }
                    (_, original) => self.original = original,
                }
            }
        }
    }

    fn check(&self, queue: &Queue) {
        let items: Vec<(SlotId, i64)> =
            queue.items().iter().map(|i| (i.slot, i.track_id)).collect();
        assert_eq!(items, self.items);
        for item in queue.items() {
            assert_eq!(item.path, PathBuf::from(format!("{}.mp3", item.track_id)));
        }
        let slots: HashSet<SlotId> = items.iter().map(|&(s, _)| s).collect();
        assert_eq!(slots.len(), items.len(), "every item has its own slot");
        assert_eq!(queue.shuffle(), self.original.is_some());
        assert_eq!(queue.current_index(), self.current_index());
        let resume = match self.resume {
            Some((slot, position))
                if self.current_index().is_some() && self.current == Some(slot) =>
            {
                position
            }
            _ => Duration::ZERO,
        };
        assert_eq!(queue.resume_position(), resume);
        let never_handed_out = SlotId(u64::MAX);
        assert!(queue.after(never_handed_out).next().is_none());
        assert!(queue.before(never_handed_out).next().is_none());
        assert!(!queue.repeats(never_handed_out));
        assert_eq!(queue.repeat(), self.repeat);
        assert_eq!(queue.current_slot(), self.current);
        self.check_repeat(queue);
    }
}

impl Model {
    /// What a skip either way reaches from each item, and from the current
    /// one once removed, as the repeat mode has it, for longer than a lap.
    fn check_repeat(&self, queue: &Queue) {
        let removed_current = self
            .current
            .filter(|_| self.current_index().is_none())
            .map(|slot| (slot, None));
        let present = self
            .items
            .iter()
            .enumerate()
            .map(|(i, &(s, _))| (s, Some(i)));
        for (slot, index) in present.chain(removed_current) {
            let slots = || self.items.iter().map(|&(s, _)| s);
            // A removed current item's neighbours are those around its place.
            let (next, place) = match index {
                Some(i) => (i + 1, i),
                None => (self.place, self.place),
            };
            let laps = if self.repeat == Repeat::Off { 0 } else { 3 };
            let mut after: Vec<SlotId> = slots().skip(next).collect();
            let mut before: Vec<SlotId> = slots().take(place).collect();
            before.reverse();
            for _ in 0..laps {
                after.extend(slots());
                before.extend(slots().rev());
            }
            // One more than a queue without repeat has.
            let most = self.items.len() * 2 + 1;
            after.truncate(most);
            before.truncate(most);
            let found = |items: &mut dyn Iterator<Item = &QueueItem>| -> Vec<SlotId> {
                items.take(most).map(|item| item.slot).collect()
            };
            assert_eq!(found(&mut queue.after(slot)), after, "after {slot:?}");
            assert_eq!(found(&mut queue.before(slot)), before, "before {slot:?}");
            assert_eq!(
                queue.repeats(slot),
                self.repeat == Repeat::One && index.is_some()
            );
        }
    }
}

/// What `op` says it changed covers what it did change.
fn check_change(op: &Op, change: QueueChange, before: &Queue, after: &Queue) {
    let order = |queue: &Queue| (queue.items().to_vec(), queue.unshuffled_track_ids());
    let modes = |queue: &Queue| (queue.shuffle(), queue.repeat());
    let current = |queue: &Queue| (queue.current_slot(), queue.resume_position());
    if change == QueueChange::Items {
        return;
    }
    assert_eq!(
        before.unshuffled_track_ids(),
        after.unshuffled_track_ids(),
        "{op:?}"
    );
    if change == QueueChange::Modes {
        return;
    }
    assert_eq!(order(before), order(after), "{op:?}");
    assert_eq!(modes(before), modes(after), "{op:?}");
    if change != QueueChange::Current {
        assert_eq!(current(before), current(after), "{op:?}");
    }
}

proptest! {
    #[test]
    fn an_edit_says_what_it_changed(ops in prop::collection::vec(arb_op(), 0..30)) {
        let mut queue = Queue::default();
        for op in &ops {
            let before = queue.clone();
            let slots = |picks: &[Index]| -> Vec<SlotId> {
                let items = before.items();
                let pick = |p: &Index| items[p.index(items.len())].slot;
                if items.is_empty() { Vec::new() } else { picks.iter().map(pick).collect() }
            };
            let change = match op {
                Op::Replace(ids, start) => queue.replace(tracks(ids.clone()), *start),
                Op::PlayNext(ids) => queue.play_next(tracks(ids.clone())),
                Op::Add(ids) => queue.add(tracks(ids.clone())),
                Op::Insert(ids, to) => queue.insert(tracks(ids.clone()), *to),
                Op::Remove(picks) => queue.remove(&slots(picks)),
                Op::MoveTo(picks, to) => queue.move_to(&slots(picks), *to),
                Op::SetCurrent(pick) => match slots(&[*pick]).first() {
                    Some(&slot) => queue.set_current(slot),
                    None => continue,
                },
                Op::Clear => queue.clear(),
                Op::Shuffle(on) => queue.set_shuffle(*on),
                Op::SetRepeat(repeat) => queue.set_repeat(*repeat),
                Op::SetResume(..) => continue,
            };
            check_change(op, change, &before, &queue);
        }
    }
}

#[test]
fn a_repeat_mode_this_version_lacks_reads_as_off() {
    for (index, repeat) in [
        (0, Repeat::Off),
        (1, Repeat::All),
        (2, Repeat::One),
        (3, Repeat::Off),
        (-1, Repeat::Off),
    ] {
        assert_eq!(Repeat::from_index(index), repeat, "{index}");
    }
    for repeat in Repeat::ALL {
        assert_eq!(Repeat::from_index(repeat.index() as i64), repeat);
    }
}

#[test]
fn the_repeat_button_steps_through_every_mode() {
    let mut repeat = Repeat::Off;
    let mut seen = Vec::new();
    for _ in Repeat::ALL {
        seen.push(repeat);
        repeat = repeat.next();
    }
    assert_eq!(repeat, Repeat::Off);
    assert_eq!(seen, Repeat::ALL);
}

proptest! {
    #[test]
    fn every_edit_matches_the_list_model(ops in prop::collection::vec(arb_op(), 0..30)) {
        let mut queue = Queue::default();
        let mut model = Model::default();
        for op in &ops {
            model.apply(op, &mut queue);
            model.check(&queue);
        }
        model.apply(&Op::Shuffle(false), &mut queue);
        model.check(&queue);
    }

    #[test]
    fn the_queue_and_its_cursor_survive_a_save_after_every_edit_and_a_load(
        ops in prop::collection::vec(arb_op(), 0..30),
        shuffle: Option<bool>,
        repeat in prop::sample::select(&Repeat::ALL[..]),
        cursor: Index,
        resume_ms: u32,
    ) {
        let mut conn = db::open_in_memory().unwrap();
        library_with_tracks(&conn, &[1, 2, 3, 4, 5]);
        let mut queue = Queue::default();
        let mut model = Model::default();
        for op in &ops {
            model.apply(op, &mut queue);
            // Each save writes only what changed since the one before.
            save(&mut conn, &queue.snapshot()).unwrap();
            let stored: Vec<i64> = lists::load_items(&conn, ListId::QUEUE)
                .unwrap()
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            prop_assert_eq!(stored, model.unshuffled_ids(), "after {:?}", op);
        }
        if let Some(on) = shuffle {
            model.apply(&Op::Shuffle(on), &mut queue);
        }
        model.apply(&Op::SetCurrent(cursor), &mut queue);
        model.apply(&Op::SetResume(cursor, Duration::from_millis(resume_ms.into())), &mut queue);
        model.apply(&Op::SetRepeat(repeat), &mut queue);
        save_cursor(&conn, &queue.cursor_state()).unwrap();
        let mut loaded = load(&conn).unwrap();
        let entries = |queue: &Queue| -> Vec<(i64, PathBuf)> {
            queue.items().iter().map(|i| (i.track_id, i.path.clone())).collect()
        };
        let current = |queue: &Queue| queue.current().map(|item| item.track_id);
        prop_assert_eq!(current(&loaded), current(&queue));
        prop_assert_eq!(loaded.cursor_state(), queue.cursor_state());
        if queue.shuffle() && queue.current().is_some() {
            prop_assert_eq!(loaded.current_index(), Some(0));
        }
        let sorted = |queue: &Queue| {
            let mut ids = ids(queue);
            ids.sort_unstable();
            ids
        };
        prop_assert_eq!(sorted(&loaded), sorted(&queue));
        queue.set_shuffle(false);
        loaded.set_shuffle(false);
        prop_assert_eq!(entries(&loaded), entries(&queue));
        prop_assert_eq!(loaded.current_index(), queue.current_index());
    }
}
