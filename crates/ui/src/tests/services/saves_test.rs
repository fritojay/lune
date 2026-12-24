use std::path::PathBuf;

use lune_core::{Gains, Queue, Repeat, TrackRef};

use super::*;
use crate::test_util::TempDir;

/// Saves are taken in bursts: what is stored is as it was at the last one.
#[test]
fn a_batch_of_saves_stores_the_last_queue_and_the_last_cursor() {
    let dir = TempDir::new();
    dir.wav("music/1.wav");
    dir.wav("music/2.wav");
    let mut library = Library::open(&dir.path().join("library.sqlite3")).unwrap();
    library
        .scan(
            &dir.path().join("music"),
            lune_core::ScanMode::Thorough,
            |_| {},
        )
        .unwrap();
    let tracks = library.track_list().unwrap();
    let track = |i: usize| TrackRef {
        id: tracks[i].id,
        path: PathBuf::new(),
        replaygain: Gains::default(),
    };
    let queue = |tracks: Vec<TrackRef>, start, repeat| {
        let mut queue = Queue::default();
        let _ = queue.replace(tracks, start);
        let _ = queue.set_repeat(repeat);
        queue
    };
    let old = queue(vec![track(0)], 0, Repeat::One);
    let new = queue(vec![track(0), track(1)], 0, Repeat::Off);
    let moved = queue(vec![track(0), track(1)], 1, Repeat::All);
    let mut saver = Saver::new(&library, Errors::default());
    let stored = |library: &Library| library.load_queue().unwrap().snapshot();

    saver.write(
        &mut library,
        &[
            Save::Queue(old.snapshot()),
            Save::Cursor(old.cursor_state()),
            Save::Queue(new.snapshot()),
        ],
    );
    assert_eq!(stored(&library), new.snapshot(), "the queue came last");
    saver.write(
        &mut library,
        &[
            Save::Queue(new.snapshot()),
            Save::TrackChanged(moved.cursor_state()),
        ],
    );
    assert_eq!(stored(&library), moved.snapshot(), "the cursor came last");
    saver.write(&mut library, &[Save::Cursor(new.cursor_state())]);
    assert_eq!(stored(&library), new.snapshot(), "only a cursor");
}

#[test]
fn only_a_first_busy_save_at_a_track_change_fails_quietly() {
    // (repeated, busy, quiet): each row follows the ones before it.
    let rows = [
        (true, true, true),
        (true, true, false),
        (true, true, false),
        (true, false, false),
    ];
    let mut failures = QueueSaveFailures::default();
    for (i, (repeated, busy, quiet)) in rows.into_iter().enumerate() {
        assert_eq!(failures.is_quiet(repeated, busy), quiet, "row {i}");
    }
    failures.saved();
    assert!(failures.is_quiet(true, true));

    let mut failures = QueueSaveFailures::default();
    assert!(!failures.is_quiet(false, true));
    assert!(!failures.is_quiet(true, true), "after another failure");
}

fn saved_playlist(id: &str, track_ids: Vec<i64>) -> Playlist {
    Playlist {
        id: id.parse().unwrap(),
        name: format!("list {id}"),
        track_ids,
    }
}

/// A library with one track, and its id.
fn library_with_a_track(dir: &TempDir) -> (Library, i64) {
    dir.wav("music/1.wav");
    let mut library = Library::open(&dir.path().join("library.sqlite3")).unwrap();
    library
        .scan(
            &dir.path().join("music"),
            lune_core::ScanMode::Thorough,
            |_| {},
        )
        .unwrap();
    let id = library.track_list().unwrap()[0].id;
    (library, id)
}

#[test]
fn a_batch_of_saves_records_every_play_and_the_last_playlists() {
    let dir = TempDir::new();
    let (mut library, track) = library_with_a_track(&dir);
    let at = |secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let mut saver = Saver::new(&library, Errors::default());
    saver.write(
        &mut library,
        &[
            Save::Playlists(vec![saved_playlist("2", vec![track])]),
            Save::Play(track, at(10)),
            Save::Playlists(vec![saved_playlist("3", vec![track, track])]),
            Save::Play(track, at(20)),
        ],
    );
    assert_eq!(
        library.playlists().unwrap(),
        [saved_playlist("3", vec![track, track])]
    );
    assert_eq!(
        library.track_list().unwrap()[0].played_ns,
        Some(20_000_000_000)
    );

    // Saved against what is stored now, so dropping the last one deletes it.
    saver.write(&mut library, &[Save::Playlists(Vec::new())]);
    assert!(library.playlists().unwrap().is_empty());
}
