use super::*;
use lune_core::{FolderScan, Gains, ListTrack, Queue, TrackRef};

use crate::state::player::Player;
use crate::test_util::{TempDir, list_track};

#[test]
fn scan_times_name_each_timed_mode_and_a_missing_thorough_scan() {
    let thorough_at = Some(1);
    for (thorough_ns, quick, thorough, shown) in [
        (None, None, None, None),
        (thorough_at, None, None, None),
        (
            None,
            Some(2_340),
            None,
            Some("Quick scan 2.3 s · No thorough scan yet"),
        ),
        (thorough_at, Some(2_340), None, Some("Quick scan 2.3 s")),
        (thorough_at, None, Some(41_000), Some("Thorough scan 41 s")),
        (
            thorough_at,
            Some(72_000),
            Some(41_000),
            Some("Quick scan 1 min 12 s · Thorough scan 41 s"),
        ),
        (None, Some(-1), None, None),
    ] {
        let scan = FolderScan {
            scanned_ns: 1,
            thorough_ns,
            quick_took_ms: quick,
            thorough_took_ms: thorough,
        };
        assert_eq!(scan_times(&scan).as_deref(), shown, "{scan:?}");
    }
}

#[test]
fn a_removed_folder_deletes_its_tracks_present_and_missing_unless_another_folder_holds_them() {
    let dir = TempDir::new();
    for folder in ["a/inner", "b"] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let track = |id: i64, path: &str| ListTrack {
        path: root.join(path),
        ..list_track(id, 1, None)
    };
    let catalog = Catalog::new(vec![
        track(1, "a/1.flac"),
        track(2, "a/inner/2.flac"),
        track(3, "b/3.flac"),
    ]);
    let missing = [MissingTrack {
        id: 4,
        path: root.join("a/gone.flac"),
        title: "gone".to_owned(),
        artist: None,
        album: String::new(),
        missing_ns: 0,
    }];
    let (a, b, inner) = (root.join("a"), root.join("b"), root.join("a/inner"));

    let mut removed = removed_with_folder(&a, &[a.clone(), b.clone()], Some(&catalog), &missing);
    removed.sort_unstable();
    assert_eq!(removed, [1, 2, 4]);
    // As in prune: what a folder still listed holds stays, and all else goes.
    let mut removed =
        removed_with_folder(&a, &[a.clone(), inner.clone()], Some(&catalog), &missing);
    removed.sort_unstable();
    assert_eq!(removed, [1, 3, 4]);
    assert!(removed_with_folder(&b, &[a.clone(), b.clone()], None, &[]).is_empty());
    // A folder left that can't be resolved means prune removes nothing.
    let unmounted = root.join("unmounted");
    assert!(removed_with_folder(&a, &[a.clone(), unmounted], Some(&catalog), &missing).is_empty());
}

#[test]
fn the_library_loads_and_edits_the_queue_the_player_plays() {
    let queue = Rc::default();
    let player = Player::new(Rc::clone(&queue));
    let mut library = Library::new(queue);
    let queued = || -> Vec<i64> {
        let queue = player.queue();
        queue.items().iter().map(|item| item.track_id).collect()
    };
    let mut saved = Queue::default();
    let _ = saved.add([1, 2, 3].map(|id| TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains::default(),
    }));

    library.apply(Update::Loaded(Catalog::new(Vec::new()), saved, None));
    assert_eq!(queued(), [1, 2, 3]);
    assert!(library.missing_is_listed(2));

    library.apply(Update::Deleted(vec![2]));
    assert_eq!(queued(), [1, 3]);
    assert!(!library.missing_is_listed(2));
    assert_eq!(library.listed_missing(2), "");
}
