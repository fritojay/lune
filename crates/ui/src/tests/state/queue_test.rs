use super::*;

use crate::test_util::list_track as track;

fn missing_track(id: i64) -> MissingTrack {
    MissingTrack {
        id,
        path: format!("{id}.flac").into(),
        title: format!("Track {id}"),
        artist: None,
        album: "Album".to_owned(),
        missing_ns: 0,
    }
}

#[test]
fn queued_missing_keeps_only_the_queued_tracks() {
    let missing = [missing_track(1), missing_track(2), missing_track(3)];
    let queued = queued_missing(&missing, &[3, 9, 1, 3]);
    let mut ids: Vec<i64> = queued.keys().copied().collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 3]);
    assert_eq!(queued[&3].title, "Track 3");
}

#[test]
fn queued_missing_of_an_empty_queue_or_list_is_empty() {
    assert!(queued_missing(&[missing_track(1)], &[]).is_empty());
    assert!(queued_missing(&[], &[1]).is_empty());
}

#[test]
fn each_row_shows_a_listed_a_missing_or_a_removed_track() {
    let catalog = Catalog::new(vec![track(1, 1, Some(7))]);
    let list = QueueList {
        track_ids: vec![1, 2, 3],
        catalog: Some(Rc::new(catalog)),
        missing: queued_missing(&[missing_track(2)], &[1, 2, 3]),
        ..QueueList::default()
    };
    let rows: Vec<_> = (0..list.len())
        .map(|row| {
            let q = list.get(row).unwrap();
            (
                q.art_id(),
                q.duration().is_some(),
                q.artist().is_some(),
                q.is_missing(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (Some(7), true, true, false),
            (None, false, true, true),
            (None, false, false, false),
        ]
    );
    assert_eq!(list.get(1).unwrap().title(), "Track 2");
    assert_eq!(list.get(2).unwrap().title(), "(missing)");
    assert!(list.get(3).is_none());
}
