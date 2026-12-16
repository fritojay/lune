use super::*;
use lune_core::{FolderScan, ListTrack};

use crate::test_util::{TempDir, list_track};

#[test]
fn a_scanned_folder_entry_has_its_path_time_in_ms_and_scan_times() {
    let entry = folder_entry(&Folder {
        path: PathBuf::from("/music/a"),
        scan: Some(FolderScan {
            scanned_ns: 1_700_000_000_123_456_789,
            thorough_ns: None,
            quick_took_ms: Some(2_340),
            thorough_took_ms: None,
        }),
    });
    assert_eq!(entry["path"], "/music/a");
    assert_eq!(entry["lastScanned"], 1_700_000_000_123.0);
    assert_eq!(
        entry["scanTimes"],
        "Quick scan 2.3 s · No thorough scan yet"
    );
}

#[test]
fn a_never_scanned_folder_entry_has_no_time() {
    let entry = folder_entry(&Folder {
        path: PathBuf::from("/music/a"),
        scan: None,
    });
    assert!(entry.get("lastScanned").is_none());
    assert!(entry.get("scanTimes").is_none());
}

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
fn a_folder_is_found_by_its_shown_path_wherever_it_moved_in_the_list() {
    let before = [PathBuf::from("/m/a"), PathBuf::from("/b")];
    let after = [PathBuf::from("/b"), PathBuf::from("/m")];
    for folders in [&before[..], &after[..]] {
        assert_eq!(shown_folder(folders, "/b"), Some(&PathBuf::from("/b")));
    }
    assert_eq!(shown_folder(&after, "/m/a"), None);
    assert_eq!(shown_folder(&[], "/b"), None);
}

#[cfg(unix)]
#[test]
fn folders_that_show_the_same_are_not_removed_by_name() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let folders = [
        PathBuf::from(OsStr::from_bytes(b"/m/\xff")),
        PathBuf::from(OsStr::from_bytes(b"/m/\xfe")),
    ];
    let shown = shown_path(&folders[0]);
    assert_eq!(shown, shown_path(&folders[1]));
    assert_eq!(shown_folder(&folders, &shown), None);
    assert_eq!(shown_folder(&folders[..1], &shown), Some(&folders[0]));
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
