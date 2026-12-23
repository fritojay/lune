use std::path::PathBuf;

use super::*;
use crate::test_util::{TempDir, write_wav};

fn missing(id: u64) -> QueueEntry {
    QueueEntry::new(EntryId(id), PathBuf::from(format!("/no/such/{id}.wav")))
}

fn upcoming(after: u64, entries: Vec<QueueEntry>, complete: bool) -> Upcoming {
    Upcoming {
        entries,
        complete,
        ..unknown_after(EntryId(after))
    }
}

fn following(upcoming: Upcoming) -> Sequencer {
    let mut sequencer = Sequencer::new();
    sequencer.follow(upcoming);
    sequencer
}

#[test]
fn a_long_run_of_unplayable_entries_is_tried_in_parts() {
    let dir = TempDir::new();
    let path = dir.join("good.wav");
    write_wav(&path, 48_000, 2, 0, 100);
    let good = QueueEntry::new(EntryId(1_000), path);
    let mut entries: Vec<_> = (1..=MAX_OPEN_ATTEMPTS as u64).map(missing).collect();
    entries.push(good.clone());
    let mut sequencer = following(upcoming(0, entries, true));
    assert!(matches!(sequencer.open_next(), Opening::Unfinished));
    let Some(Opening::Opened(entry, _)) = sequencer.resume() else {
        panic!("the playable entry wasn't opened");
    };
    assert_eq!(entry, good);
    assert!(sequencer.resume().is_none());
}

#[test]
fn a_repeating_queue_of_unplayable_entries_is_tried_once_across_lists() {
    let mut sequencer = following(upcoming(0, vec![missing(1), missing(2)], false));
    let opening = sequencer.open(missing(0));
    assert!(matches!(opening, Opening::NeedsMore(EntryId(2))));
    assert!(sequencer.asked_for(EntryId(2)));
    sequencer.follow(upcoming(2, vec![missing(0), missing(1)], false));
    assert!(matches!(sequencer.open_next(), Opening::NoneLeft));
}

#[test]
fn the_first_buffered_track_that_is_not_upcoming_is_wrong() {
    let list = |ids: &[u64]| upcoming(0, ids.iter().copied().map(missing).collect(), true);
    let buffered = [(100, missing(1)), (200, missing(2))];
    let check = |sequencer: &mut Sequencer| {
        let checked = sequencer.check(missing(0), buffered.clone());
        (checked.last.id.0, checked.wrong_from)
    };
    assert_eq!(check(&mut following(list(&[1, 2, 3]))), (2, None));
    assert_eq!(check(&mut following(list(&[1, 3]))), (1, Some(200)));
    assert_eq!(check(&mut following(list(&[]))), (0, Some(100)));

    let mut louder = list(&[1, 2]);
    louder.entries[0].gain = 2.0;
    assert_eq!(check(&mut following(louder)), (0, Some(100)));

    // Skipped while decoding, so the ones after it are right.
    let mut sequencer = following(list(&[1, 9, 2]));
    sequencer.unplayable(EntryId(9));
    assert_eq!(check(&mut sequencer), (2, None));

    let mut repeated = list(&[1, 2]);
    repeated.repeat = true;
    assert_eq!(check(&mut following(repeated)), (0, Some(100)));
}

#[test]
fn going_back_to_an_entry_goes_on_with_what_follows_it() {
    let next = |sequencer: &mut Sequencer| sequencer.take_next().map(|entry| entry.id.0);
    let mut sequencer = following(upcoming(0, vec![missing(1), missing(2)], true));
    while sequencer.take_next().is_some() {}
    sequencer.rewind(EntryId(1));
    assert_eq!(next(&mut sequencer), Some(2));
    sequencer.rewind(EntryId(0));
    assert_eq!(next(&mut sequencer), Some(1));
    sequencer.rewind(EntryId(7));
    assert!(matches!(
        sequencer.open_next(),
        Opening::NeedsMore(EntryId(7))
    ));
}
