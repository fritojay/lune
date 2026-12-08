use std::path::PathBuf;

use super::*;

#[test]
fn progress_names_the_folder_and_the_step() {
    let at = |p| progress_status("/music", p);
    assert_eq!(
        at(ScanProgress::Listing { dirs: 1, files: 0 }),
        "Scanning /music (1/2): checking folders, 1 so far, 0 new or changed files"
    );
    assert_eq!(
        at(ScanProgress::Listing {
            dirs: 1203,
            files: 1
        }),
        "Scanning /music (1/2): checking folders, 1203 so far, 1 new or changed file"
    );
    assert_eq!(
        at(ScanProgress::Reading {
            done: 1240,
            total: 5000
        }),
        "Scanning /music (2/2): reading tags, 1240 of 5000"
    );
    assert_eq!(
        watch_status(Path::new("/music")),
        "Preparing to watch /music for changes"
    );
}

fn left(path: &str, reason: LeftOutReason) -> LeftOut {
    LeftOut {
        path: PathBuf::from(path),
        reason,
    }
}

#[test]
fn what_was_left_out_is_summed_up_by_why() {
    let tags = || left("t.mp3", LeftOutReason::Tags("bad".into()));
    let link = || left("l.mp3", LeftOutReason::Link);
    let name = || left("n.mp3", LeftOutReason::NonUtf8Name);
    let unreadable = || left("u", LeftOutReason::Unreadable("denied".into()));
    let codec = || left("o.ogg", LeftOutReason::UnsupportedCodec("opus".into()));
    for (files, message) in [
        (vec![], None),
        (
            vec![link(), link()],
            Some("Not added: 2 linked files (links aren't followed)."),
        ),
        (
            vec![name()],
            Some("Not added: 1 file whose name isn't valid UTF-8."),
        ),
        (
            vec![name(), link(), name(), name()],
            Some(
                "Not added: 1 linked file (links aren't followed) and 3 files whose names aren't valid UTF-8.",
            ),
        ),
        (
            vec![unreadable(), tags(), tags(), link()],
            Some(
                "Not added: 2 files whose tags couldn't be read, 1 linked file (links aren't followed), and 1 file or folder that couldn't be opened.",
            ),
        ),
        (
            vec![codec(), codec()],
            Some("Not added: 2 files in formats that can't be played."),
        ),
        (
            vec![tags(), link(), name(), unreadable(), unreadable()],
            Some(
                "Not added: 1 file whose tags couldn't be read, 1 linked file (links aren't followed), 1 file whose name isn't valid UTF-8, and 2 files or folders that couldn't be opened.",
            ),
        ),
    ] {
        assert_eq!(left_out_summary(&files).as_deref(), message);
    }
}

fn report(root: &str, left_out: Vec<LeftOut>, dirs_skipped: &[&str]) -> ScanReport {
    ScanReport {
        root: PathBuf::from(root),
        left_out,
        dirs_skipped: dirs_skipped.iter().map(PathBuf::from).collect(),
        ..ScanReport::default()
    }
}

#[test]
fn a_scan_replaces_what_was_left_out_under_its_root_only() {
    let mut left_out = Arc::new(vec![
        left("/m/a/x.mp3", LeftOutReason::Link),
        left("/m/b/y.mp3", LeftOutReason::Tags("bad".into())),
    ]);
    let found = vec![left("/m/a/z.mp3", LeftOutReason::NonUtf8Name)];
    assert!(merge_left_out(&mut left_out, report("/m/a", found, &[])));
    assert_eq!(
        *left_out,
        [
            left("/m/a/z.mp3", LeftOutReason::NonUtf8Name),
            left("/m/b/y.mp3", LeftOutReason::Tags("bad".into())),
        ]
    );
    // Found again as it was, nothing changed, and the list is still shared.
    let shared = Arc::clone(&left_out);
    let found = vec![left("/m/a/z.mp3", LeftOutReason::NonUtf8Name)];
    assert!(!merge_left_out(&mut left_out, report("/m/a", found, &[])));
    assert!(Arc::ptr_eq(&left_out, &shared));
    // `/m/ab` only shares a prefix with `/m/a`.
    let mut left_out = Arc::new(vec![left("/m/ab/x.mp3", LeftOutReason::Link)]);
    assert!(!merge_left_out(&mut left_out, report("/m/a", vec![], &[])));
}

#[test]
fn a_quick_scan_keeps_the_links_names_and_unplayable_files_of_directories_it_skipped() {
    let tags = || LeftOutReason::Tags("bad".into());
    let codec = || LeftOutReason::UnsupportedCodec("opus".into());
    let mut left_out = Arc::new(vec![
        left("/m/kept/link.mp3", LeftOutReason::Link),
        left("/m/kept/name.mp3", LeftOutReason::NonUtf8Name),
        left("/m/kept/opus.ogg", codec()),
        left("/m/kept/sub/link.mp3", LeftOutReason::Link),
        left("/m/listed/link.mp3", LeftOutReason::Link),
        left("/m/listed/opus.ogg", codec()),
        // Such directories are never skipped, so these were found again or are gone.
        left("/m/kept/bad.mp3", tags()),
        left("/m/kept/locked", LeftOutReason::Unreadable("denied".into())),
    ]);
    let found = vec![left("/m/listed/new.mp3", LeftOutReason::Link)];
    merge_left_out(&mut left_out, report("/m", found, &["/m/kept"]));
    assert_eq!(
        *left_out,
        [
            left("/m/kept/link.mp3", LeftOutReason::Link),
            left("/m/kept/name.mp3", LeftOutReason::NonUtf8Name),
            left("/m/kept/opus.ogg", codec()),
            left("/m/listed/new.mp3", LeftOutReason::Link),
        ]
    );
}

// Linux takes any bytes in a name; macOS refuses ones that aren't UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn a_quick_scan_keeps_what_is_in_non_utf8_directories_under_one_it_skipped() {
    use std::os::unix::ffi::OsStrExt;
    let path = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
    let left = |bytes: &[u8], reason| LeftOut {
        path: path(bytes),
        reason,
    };
    let unreadable = || LeftOutReason::Unreadable("denied".into());
    let mut left_out = Arc::new(vec![
        left(b"/m/kept/\xff/1.mp3", LeftOutReason::NonUtf8Name),
        left(b"/m/kept/\xff/locked", unreadable()),
        left(b"/m/kept/\xff/sub/link.mp3", LeftOutReason::Link),
        left(b"/m/listed/\xff/2.mp3", LeftOutReason::NonUtf8Name),
    ]);
    let kept = left_out[..3].to_vec();
    merge_left_out(&mut left_out, report("/m", vec![], &["/m/kept"]));
    assert_eq!(*left_out, kept);
}

// A thorough scan then a quick one, as at launch and a day later. Creating
// the link needs `std::os::unix`.
#[cfg(unix)]
#[test]
fn a_quick_scan_keeps_what_a_full_scan_left_out() {
    use lune_core::{Library, ScanMode};

    use crate::test_util::TempDir;

    let dir = TempDir::new();
    let song = dir.wav("music/kept/1.wav");
    std::os::unix::fs::symlink(&song, dir.path().join("music/kept/link.wav")).unwrap();
    dir.write("music/failed/bad.mp3", b"not an mp3");
    for rel in ["music", "music/kept", "music/failed"] {
        dir.age(rel);
    }
    let music = std::fs::canonicalize(dir.path().join("music")).unwrap();
    let mut library = Library::open_in_memory().unwrap();
    let mut scan = |mode| library.scan(&music, mode, |_| {}).unwrap();
    let mut left_out = Arc::default();
    assert!(merge_left_out(&mut left_out, scan(ScanMode::Thorough)));
    let found: Vec<(PathBuf, bool)> = left_out
        .iter()
        .map(|f| (f.path.clone(), f.reason == LeftOutReason::Link))
        .collect();
    assert_eq!(
        found,
        [
            (music.join("failed/bad.mp3"), false),
            (music.join("kept/link.wav"), true),
        ]
    );

    let report = scan(ScanMode::Quick);
    assert!(
        report.dirs_skipped.contains(&music.join("kept"))
            && !report.dirs_skipped.contains(&music.join("failed")),
        "{report:?}"
    );
    assert!(!merge_left_out(&mut left_out, report), "{left_out:?}");
}
