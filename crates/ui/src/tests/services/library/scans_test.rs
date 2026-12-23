use super::*;
use crate::services::library::Resolve;
use crate::test_util::TempDir;

#[test]
fn the_nearest_existing_directory_inside_a_folder_is_rescanned() {
    let dir = TempDir::new();
    dir.wav("music/Artist/1.wav");
    let music = dir.path().join("music");
    let resolve: Resolve = Arc::new(|folder: &Path| std::fs::canonicalize(folder));
    let existing_ancestor = |dir: &Path, folder: &Path| existing_ancestor(dir, folder, &resolve);
    assert_eq!(
        existing_ancestor(&music.join("Artist"), &music),
        Some(music.join("Artist"))
    );
    assert_eq!(
        existing_ancestor(&music.join("Artist/Gone/Deeper"), &music),
        Some(music.join("Artist"))
    );
    assert_eq!(
        existing_ancestor(&dir.path().join("elsewhere"), &music),
        None
    );
    // The folder itself is gone: nothing to scan, so its tracks stay.
    let gone = dir.path().join("unmounted");
    assert_eq!(existing_ancestor(&gone.join("x"), &gone), None);
}

/// Scans whose threads all fail at once, as there is no library.
fn scans(stall_deadline: Duration) -> Scans {
    Scans::new(
        PathBuf::from("/no/such/library.sqlite3"),
        stall_deadline,
        Arc::new(|folder: &Path| Ok(folder.to_path_buf())),
        Writes::default(),
        mpsc::channel().0,
        Arc::new(|_| {}),
    )
}

fn scan(folder: &str, dir: &str, mode: ScanMode, watched: bool) -> Scan {
    Scan {
        dir: Path::new(folder).join(dir),
        folder: folder.into(),
        mode,
        watched,
    }
}

#[test]
fn scans_that_overlap_become_one_that_is_as_thorough_and_as_prompt_as_either() {
    use ScanMode::{Quick, Thorough};
    let inner = |mode, watched| scan("/music", "Jazz", mode, watched);
    let outer = |mode, watched| scan("/music", "", mode, watched);
    for (first, second, merged) in [
        (
            inner(Thorough, true),
            outer(Quick, false),
            outer(Thorough, false),
        ),
        (
            outer(Quick, false),
            inner(Thorough, true),
            outer(Thorough, false),
        ),
        (inner(Quick, true), outer(Quick, true), outer(Quick, true)),
        (inner(Quick, false), outer(Quick, true), outer(Quick, false)),
    ] {
        let mut scans = scans(Duration::MAX);
        scans.add(first);
        scans.add(second);
        assert_eq!(scans.take_next(|_| true), Some(merged));
        assert!(scans.is_empty());
    }
}

#[test]
fn a_folder_that_does_not_answer_holds_only_its_own_scans() {
    let mut scans = scans(Duration::MAX);
    let (a, b) = (
        Scan::whole("/a".into(), ScanMode::Quick),
        Scan::whole("/b".into(), ScanMode::Quick),
    );
    scans.add(a.clone());
    scans.add(b.clone());
    let answers = |folder: &Path| folder == Path::new("/b");
    assert_eq!(scans.take_next(answers), Some(b));
    assert_eq!(scans.take_next(answers), None);
    assert_eq!(scans.waiting_folders(), [a.folder]);
}

#[test]
fn a_stalled_scan_is_set_aside_and_holds_its_folder_until_its_thread_ends() {
    let mut scans = scans(Duration::ZERO);
    let a = Scan::whole("/a".into(), ScanMode::Quick);
    scans.start(a.clone());
    let aside = scans.take_stalled(Instant::now()).expect("stalled");
    assert_eq!(aside.scan, a);
    assert!(!scans.is_running());

    scans.add(a.clone());
    assert_eq!(scans.take_next(|_| true), None, "its thread hasn't ended");
    assert_eq!(scans.finished(aside.id), None, "its result is dropped");
    assert_eq!(scans.take_next(|_| true), Some(a));
}

#[test]
fn a_removed_folders_scans_are_dropped_and_its_running_one_set_aside() {
    let mut scans = scans(Duration::MAX);
    let whole = |folder: &str| Scan::whole(folder.into(), ScanMode::Quick);
    scans.start(whole("/a"));
    scans.add(whole("/a"));
    scans.add(whole("/b"));
    assert!(scans.keep_folders(|_| true).is_none());
    let aside = scans.keep_folders(|f| f != Path::new("/a")).unwrap();
    assert_eq!(aside.scan, whole("/a"));
    assert_eq!(scans.waiting_folders(), [PathBuf::from("/b")]);
}
