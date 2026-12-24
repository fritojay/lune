use std::sync::mpsc;

use lune_core::Queue;

use super::*;

use crate::test_util::TempDir;

fn name(write: &Write) -> &'static str {
    match write {
        Write::Scan { .. } => "scan",
        Write::Folders { .. } => "folders",
        Write::Prune(_) => "prune",
        Write::RecordScan { .. } => "record",
        Write::Abandon(_) => "abandon",
        Write::ForgetMissing(_) => "forget",
        Write::Save(_) => "save",
        Write::Flush(_) => "flush",
    }
}

fn queue_save() -> Save {
    Save::Queue(Queue::default().snapshot())
}

fn cursor_save() -> Save {
    Save::Cursor(Queue::default().cursor_state())
}

fn track_change() -> Save {
    Save::TrackChanged(Queue::default().cursor_state())
}

#[test]
fn urgent_writes_go_ahead_of_bulk_ones_and_each_lane_keeps_its_order() {
    let writes = Writes::default();
    writes.send(Write::Folders {
        folders: Vec::new(),
        roots: Vec::new(),
    });
    writes.send(Write::Prune(None));
    writes.send(Write::ForgetMissing(None));
    writes.send(Write::Save(queue_save()));
    let order: Vec<&str> = (0..4).map(|_| name(&writes.next().unwrap())).collect();
    assert_eq!(order, ["forget", "save", "folders", "prune"]);
}

#[test]
fn a_burst_of_saves_is_taken_together_up_to_another_urgent_write() {
    let writes = Writes::default();
    for write in [
        Write::Save(queue_save()),
        Write::Save(cursor_save()),
        Write::Prune(None),
        Write::Save(track_change()),
        Write::ForgetMissing(None),
        Write::Save(queue_save()),
    ] {
        writes.send(write);
    }
    assert!(matches!(writes.next(), Some(Write::Save(Save::Queue(_)))));
    assert_eq!(writes.saves(), [cursor_save(), track_change()]);
    assert_eq!(name(&writes.next().unwrap()), "forget");
}

#[test]
fn closed_writes_drop_what_waits_and_what_comes_later() {
    let writes = Writes::default();
    writes.send(Write::Prune(None));
    writes.close();
    writes.send(Write::Save(queue_save()));
    assert!(writes.next().is_none());
}

#[test]
fn a_scan_saves_only_what_is_under_a_library_folder() {
    let dir = TempDir::new();
    dir.wav("a/1.wav");
    let a = dir.path().join("a");
    let db = dir.path().join("library.sqlite3");
    let library = Library::open(&db).unwrap();
    let reader = Library::open_read_only(&db).unwrap();
    let writes = Writes::default();
    let (events, _) = mpsc::channel();
    spawn(library, writes.clone(), events, Errors::default());

    let scan = |folders: Vec<PathBuf>| {
        let roots = folders
            .iter()
            .flat_map(|folder| [Some(folder.clone()), std::fs::canonicalize(folder).ok()])
            .flatten()
            .collect();
        writes.send(Write::Folders { folders, roots });
        reader
            .scan_to(
                &a,
                ScanMode::Thorough,
                |_| {},
                || false,
                |write| {
                    let (reply, replied) = mpsc::channel();
                    writes.send(Write::Scan {
                        scan: 1,
                        write,
                        reply,
                    });
                    replied.recv().unwrap()
                },
            )
            .unwrap()
    };
    assert_eq!(scan(Vec::new()).added, 0);
    assert_eq!(scan(vec![dir.path().join("b")]).added, 0);
    assert!(reader.track_list().unwrap().is_empty());
    assert_eq!(scan(vec![a.clone()]).added, 1);
    assert_eq!(reader.track_list().unwrap().len(), 1);
}

#[test]
fn an_abandoned_scan_saves_nothing_from_then_on() {
    let dir = TempDir::new();
    dir.wav("a/1.wav");
    let a = dir.path().join("a");
    let db = dir.path().join("library.sqlite3");
    let library = Library::open(&db).unwrap();
    let reader = Library::open_read_only(&db).unwrap();
    let writes = Writes::default();
    let (events, answers) = mpsc::channel();
    spawn(library, writes.clone(), events, Errors::default());
    writes.send(Write::Folders {
        folders: vec![a.clone()],
        roots: vec![a.clone(), std::fs::canonicalize(&a).unwrap()],
    });
    writes.send(Write::Abandon(1));
    assert!(matches!(answers.recv().unwrap(), Event::Abandoned));

    let scan = |id| {
        reader.scan_to(
            &a,
            ScanMode::Thorough,
            |_| {},
            || false,
            |write| {
                let (reply, replied) = mpsc::channel();
                writes.send(Write::Scan {
                    scan: id,
                    write,
                    reply,
                });
                replied.recv().unwrap()
            },
        )
    };
    assert!(matches!(scan(1), Err(CoreError::Closed)));
    assert!(reader.track_list().unwrap().is_empty());
    assert_eq!(scan(2).unwrap().added, 1);
}

#[test]
fn a_flush_returns_once_the_saves_sent_before_it_are_written() {
    let dir = TempDir::new();
    let db = dir.path().join("library.sqlite3");
    let library = Library::open(&db).unwrap();
    let reader = Library::open_read_only(&db).unwrap();
    let writes = Writes::default();
    let (events, _) = mpsc::channel();
    spawn(library, writes.clone(), events, Errors::default());
    let playlist = lune_core::Playlist {
        id: "2".parse().unwrap(),
        name: "list".to_owned(),
        track_ids: Vec::new(),
    };
    writes.send(Write::Save(Save::Playlists(vec![playlist.clone()])));
    writes.flush();
    assert_eq!(reader.playlists().unwrap(), [playlist]);
}

#[test]
fn a_writer_that_ends_by_panicking_says_so_and_releases_a_flush() {
    let writes = Writes::default();
    let (events, sent) = mpsc::channel();
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _closed = CloseOnExit {
            writes: writes.clone(),
            events,
        };
        panic!("the writer failed");
    }));
    assert!(ended.is_err());
    assert!(matches!(sent.try_recv(), Ok(Event::WriterClosed)));
    let (flushed, returned) = mpsc::channel();
    std::thread::spawn(move || {
        writes.flush();
        let _ = flushed.send(());
    });
    returned
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the flush is still waiting");
}
