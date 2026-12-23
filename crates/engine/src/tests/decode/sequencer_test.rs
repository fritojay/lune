use std::path::PathBuf;

use super::*;
use crate::test_util::{TempDir, VecQueue, write_wav};

/// `count` entries that can't be opened, repeating as a whole.
struct Unplayable {
    count: u64,
}

impl PlayQueue for Unplayable {
    fn entry(&self, id: EntryId) -> Option<QueueEntry> {
        let path = PathBuf::from(format!("/no/such/{}.wav", id.0));
        Some(QueueEntry::new(id, path))
    }

    fn next_after(&self, id: EntryId) -> Option<QueueEntry> {
        self.entry(EntryId((id.0 + 1) % self.count))
    }

    fn previous_before(&self, _: EntryId) -> Option<QueueEntry> {
        None
    }
}

#[test]
fn a_long_run_of_unplayable_entries_is_tried_in_parts() {
    let dir = TempDir::new();
    let good = dir.join("good.wav");
    write_wav(&good, 48_000, 2, 0, 100);
    let mut paths: Vec<_> = (0..MAX_OPEN_ATTEMPTS)
        .map(|i| dir.join(&format!("missing-{i}.wav")))
        .collect();
    paths.push(good.clone());
    let queue = Arc::new(VecQueue::from_paths(paths));
    let mut sequencer = Sequencer::new(queue.clone());
    assert!(matches!(sequencer.open(queue.first()), Opening::Unfinished));
    let Some(Opening::Opened(entry, _)) = sequencer.resume() else {
        panic!("the playable entry wasn't opened");
    };
    assert_eq!(entry.path, good);
    assert!(sequencer.resume().is_none());
}

#[test]
fn a_repeating_queue_of_unplayable_entries_is_tried_once() {
    let count = MAX_OPEN_ATTEMPTS as u64 + 1;
    let queue = Arc::new(Unplayable { count });
    let mut sequencer = Sequencer::new(queue.clone());
    assert!(matches!(
        sequencer.open(queue.entry(EntryId(5))),
        Opening::Unfinished
    ));
    assert!(matches!(sequencer.resume(), Some(Opening::NoneLeft)));
}

#[test]
fn the_first_buffered_track_that_is_no_longer_next_is_the_mismatch() {
    let entry = |id: u64| QueueEntry::new(EntryId(id), PathBuf::from(format!("{id}.wav")));
    let queue = Arc::new(VecQueue::new(vec![entry(0), entry(1), entry(2), entry(3)]));
    let sequencer = Sequencer::new(queue.clone());
    let buffered = [(100, entry(1)), (200, entry(2))];
    assert!(sequencer.mismatch(EntryId(0), &buffered).is_none());

    queue.set(vec![entry(0), entry(1), entry(3)]);
    let mismatch = sequencer.mismatch(EntryId(0), &buffered).unwrap();
    assert_eq!((mismatch.from, mismatch.next), (200, Some(entry(3))));

    let louder = QueueEntry {
        gain: 2.0,
        ..entry(1)
    };
    queue.set(vec![entry(0), louder.clone(), entry(2)]);
    let mismatch = sequencer.mismatch(EntryId(0), &buffered).unwrap();
    assert_eq!((mismatch.from, mismatch.next), (100, Some(louder)));
}
