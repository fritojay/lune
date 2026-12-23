use std::io;
use std::sync::mpsc;

use super::*;

const NOW: SystemTime = SystemTime::UNIX_EPOCH;

/// Folders whose threads answer to no one: the tests answer for them.
fn folders(paths: &[&str]) -> Folders {
    let mut folders = Folders::new(
        Arc::new(|_: &Path, _| Err(lune_core::CoreError::Watch("not watched here".into()))),
        Arc::new(|folder: &Path| Ok(folder.to_path_buf())),
        mpsc::channel().0,
    );
    folders.list(paths.iter().map(PathBuf::from).collect(), NOW);
    folders
}

fn answer(id: u64, folder: &str, found: bool) -> Probe {
    Probe {
        folder: folder.into(),
        id,
        result: if found {
            Ok(format!("/real{folder}").into())
        } else {
            Err(io::ErrorKind::NotFound.into())
        },
    }
}

#[test]
fn a_folder_replaces_the_ones_inside_it_and_the_others_keep_what_is_known() {
    let mut folders = folders(&["/a/x", "/b"]);
    folders.probe(Path::new("/b"));
    folders.probed(answer(1, "/b", true));
    assert!(!folders.add("/b/inside".into(), NOW));
    assert!(folders.add("/a".into(), NOW));
    assert_eq!(folders.paths(), [Path::new("/b"), Path::new("/a")]);
    let roots = ["/b", "/real/b", "/a"].map(PathBuf::from);
    assert_eq!(folders.roots(), roots, "b is still resolved");
}

#[test]
fn an_answer_for_a_folder_removed_and_added_again_is_dropped() {
    let mut folders = folders(&["/a"]);
    let a = Path::new("/a");
    folders.probe(a);
    assert!(folders.remove(a));
    assert_eq!(folders.probed(answer(1, "/a", true)), None);
    folders.add(a.into(), NOW);
    folders.probe(a);
    assert_eq!(folders.probed(answer(1, "/a", false)), None);
    assert_eq!(folders.probed(answer(2, "/a", true)), Some(Probed::Found));
    assert!(folders.answers(a, Instant::now()));
    folders.stopped_answering(a);
    assert!(!folders.answers(a, Instant::now()));
}

#[test]
fn the_folders_are_reachable_only_once_every_probe_found_one() {
    let mut folders = folders(&["/a", "/b"]);
    let now = Instant::now();
    folders.probe(Path::new("/a"));
    folders.probe(Path::new("/b"));
    folders.probed(answer(1, "/a", true));
    assert_eq!(folders.reachable(now), Reachable::Waiting);
    let late = Instant::now() + PROBE_DEADLINE;
    assert_eq!(folders.reachable(late), Reachable::Missing("/b".into()));
    let gone = Some(Probed::Unavailable("/b".into()));
    assert_eq!(folders.probed(answer(2, "/b", false)), gone);
    assert_eq!(folders.reachable(now), Reachable::Missing("/b".into()));
    folders.probe(Path::new("/b"));
    folders.probed(answer(3, "/b", true));
    assert_eq!(folders.reachable(now), Reachable::All);
}

#[test]
fn a_folder_listed_twice_counts_once() {
    let mut folders = folders(&["/a", "/a"]);
    folders.probe(Path::new("/a"));
    folders.probed(answer(1, "/a", true));
    assert_eq!(folders.paths(), [Path::new("/a")]);
    assert_eq!(folders.reachable(Instant::now()), Reachable::All);
}

#[test]
fn a_folder_is_due_a_rescan_once_and_later_if_it_is_scanned_meanwhile() {
    let mut folders = folders(&["/a", "/b"]);
    let hour = Duration::from_secs(60 * 60);
    folders.scanned(Path::new("/b"), NOW + hour);
    assert!(
        folders
            .take_due_rescans(NOW + RESCAN_EVERY - hour)
            .is_empty()
    );
    let due = NOW + RESCAN_EVERY;
    assert_eq!(folders.take_due_rescans(due), [PathBuf::from("/a")]);
    assert!(folders.take_due_rescans(due).is_empty());
    assert_eq!(folders.take_due_rescans(due + hour), [PathBuf::from("/b")]);
}

#[test]
fn the_rescan_wait_is_capped_and_ends_at_the_due_time() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let second = Duration::from_secs(1);
    assert_eq!(rescan_wait(t + second, t), Some(second));
    assert_eq!(rescan_wait(t + 3 * MAX_WAIT, t), Some(MAX_WAIT));
    assert_eq!(rescan_wait(t, t), None);
    assert_eq!(
        rescan_wait(t, t + second),
        None,
        "overdue, e.g. after sleep"
    );
}
