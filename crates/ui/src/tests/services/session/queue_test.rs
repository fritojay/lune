use std::path::PathBuf;

use lune_core::{Gains, TrackRef};

use super::*;

/// Plays at the track gain as is, plus 100 while shuffled.
struct Echo;

impl GainSource for Echo {
    fn gain(&self, gains: &Gains, shuffled: bool) -> f32 {
        gains.track_gain.unwrap_or(0.0) + if shuffled { 100.0 } else { 0.0 }
    }
}

#[test]
fn an_entry_plays_at_the_gain_its_source_chooses_from_the_items_tags() {
    let item = QueueItem {
        slot: SlotId(7),
        track_id: 3,
        path: PathBuf::from("3.flac"),
        replaygain: Gains {
            track_gain: Some(0.25),
            ..Gains::default()
        },
    };
    for (shuffled, gain) in [(false, 0.25), (true, 100.25)] {
        assert_eq!(
            entry_with(&Echo, &item, shuffled),
            QueueEntry {
                gain,
                ..QueueEntry::new(EntryId(7), PathBuf::from("3.flac"))
            }
        );
    }
    assert_eq!(entry_with(&Unity, &item, true).gain, 1.0);
}

#[test]
fn the_engine_finds_a_slots_entry_as_the_queue_makes_it_now() {
    let mut queue = Queue::default();
    queue.add([1, 2].map(|id| TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains {
            track_gain: Some(id as f32),
            ..Gains::default()
        },
    }));
    let slots: Vec<SlotId> = queue.items().iter().map(|item| item.slot).collect();
    let gain = |queue: &Queue, slot: SlotId| {
        entry_in(&Echo, queue, EntryId(slot.0)).map(|entry| entry.gain)
    };
    assert_eq!(gain(&queue, slots[1]), Some(2.0));
    queue.set_shuffle(true);
    assert_eq!(gain(&queue, slots[1]), Some(102.0), "shuffled");
    queue.refresh_gains(|_| Some(Gains::default()));
    assert_eq!(gain(&queue, slots[1]), Some(100.0), "refreshed");
    queue.remove(&[slots[1]]);
    assert_eq!(gain(&queue, slots[1]), None, "removed");
    assert_eq!(gain(&queue, slots[0]), Some(100.0));
}
