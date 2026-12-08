use std::time::{Duration, UNIX_EPOCH};

use rusqlite::named_params;

use super::*;
use crate::db;
use crate::lists::Playlist;
use crate::query;
use crate::scan::ScanMode;
use crate::tags::TrackMeta;
use crate::test_util::{
    TempDir, art, art_hashes, meta, missing_titles, non_utf8_name, present_titles, scan_counting,
    scan_tags,
};

/// [`prune`] to `folders` as they resolve now.
fn prune_resolving(conn: &mut Connection, folders: &[PathBuf]) -> Result<Option<Vec<i64>>> {
    prune(conn, folders, roots(folders).as_deref())
}

fn scan_two_folders(conn: &mut Connection, dir: &TempDir) {
    for f in ["keep/1.mp3", "keep/2.mp3", "drop/1.mp3", "keeper/1.mp3"] {
        dir.touch(f);
    }
    scan_tags(
        conn,
        dir,
        &[
            ("keep/1.mp3", meta("A", "Kept", 1)),
            ("keep/2.mp3", meta("A", "Kept", 2)),
            ("drop/1.mp3", meta("B", "Dropped", 1)),
            ("keeper/1.mp3", meta("C", "Sibling", 1)),
        ],
    );
}

#[test]
fn prune_removes_tracks_outside_the_folders_and_their_empty_albums() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let removed = prune_resolving(&mut conn, &[dir.path().join("keep")]).unwrap();
    // "keeper" shares a prefix with "keep" but is not inside it.
    assert_eq!(removed.map(|ids| ids.len()), Some(2));
    let albums: Vec<String> = query::albums(&conn)
        .unwrap()
        .into_iter()
        .map(|a| a.title)
        .collect();
    assert_eq!(albums, ["Kept"]);
    assert!(
        query::search_ids(&conn, "dropped").unwrap().is_empty(),
        "FTS rows go too"
    );
    let stored_tags: i64 = conn
        .query_row("SELECT COUNT(*) FROM track_tags", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored_tags, 2, "stored tags go too");
}

#[test]
fn prune_removes_what_tracks_outside_names_and_takes_it_out_of_the_playlists() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let all = track_ids(&conn);
    let playlist = Playlist {
        id: "2".parse().unwrap(),
        name: "Mix".to_owned(),
        track_ids: all.iter().chain(&all).copied().collect(),
    };
    let tx = conn.transaction().unwrap();
    lists::save_playlists(&tx, &[], std::slice::from_ref(&playlist)).unwrap();
    tx.commit().unwrap();

    let stored: Vec<(i64, PathBuf)> = conn
        .prepare("SELECT id, path FROM tracks")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let paths = || stored.iter().map(|(id, path)| (*id, path.as_path()));
    let mut previewed = tracks_outside(paths(), &[dir.path().join("keep")]).unwrap();
    previewed.sort_unstable();
    let unmounted = dir.path().join("unmounted-drive");
    assert_eq!(tracks_outside(paths(), &[unmounted]), None);

    let mut removed = prune_resolving(&mut conn, &[dir.path().join("keep")])
        .unwrap()
        .unwrap();
    removed.sort_unstable();
    let kept = track_ids(&conn);
    let gone: Vec<i64> = all
        .iter()
        .copied()
        .filter(|id| !kept.contains(id))
        .collect();
    assert_eq!((removed.len(), &removed), (2, &gone));
    assert_eq!(previewed, removed, "the preview names what prune removes");
    assert_eq!(
        lists::load_playlists(&conn).unwrap(),
        [Playlist {
            track_ids: kept.iter().chain(&kept).copied().collect(),
            ..playlist
        }]
    );
}

#[test]
fn prune_with_every_folder_present_removes_nothing() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    assert_eq!(
        prune_resolving(&mut conn, &[dir.path().to_path_buf()]).unwrap(),
        Some(Vec::new())
    );
    assert_eq!(query::stats(&conn).unwrap().tracks, 4);
}

#[test]
fn prune_with_no_folders_empties_the_library() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    assert_eq!(
        prune_resolving(&mut conn, &[])
            .unwrap()
            .map(|ids| ids.len()),
        Some(4)
    );
    assert_eq!(query::stats(&conn).unwrap(), crate::LibraryStats::default());
}

#[test]
fn prune_removes_nothing_while_a_folder_is_unavailable() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let unmounted = dir.path().join("unmounted-drive");
    assert_eq!(
        prune_resolving(&mut conn, &[dir.path().join("keep"), unmounted]).unwrap(),
        None
    );
    assert_eq!(query::stats(&conn).unwrap().tracks, 4);
}

// Creating the link needs `std::os::unix`; the code under test is portable.
#[cfg(unix)]
#[test]
fn prune_matches_a_folder_given_through_a_symlink() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let link = dir.path().join("link-to-keep");
    std::os::unix::fs::symlink(dir.path().join("keep"), &link).unwrap();
    assert_eq!(
        prune_resolving(&mut conn, &[link])
            .unwrap()
            .map(|ids| ids.len()),
        Some(2)
    );
}

/// When each folder was last scanned, of any kind.
fn scanned(conn: &Connection, folders: &[PathBuf]) -> Result<Vec<Option<i64>>> {
    Ok(folder_scans(conn, folders)?
        .into_iter()
        .map(|scan| scan.map(|s| s.scanned_ns))
        .collect())
}

#[test]
fn folder_scans_are_none_until_recorded_and_keep_the_latest() {
    let conn = db::open_in_memory().unwrap();
    let (a, b) = (PathBuf::from("/music/a"), PathBuf::from("/music/b"));
    assert_eq!(scanned(&conn, &[]).unwrap(), []);
    assert_eq!(scanned(&conn, std::slice::from_ref(&a)).unwrap(), [None]);

    let first = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let second = first + Duration::from_secs(1);
    record_folder_scan(&conn, &a, first, ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(
        scanned(&conn, &[b.clone(), a.clone()]).unwrap(),
        [None, Some(1_700_000_000_000_000_000)]
    );
    record_folder_scan(&conn, &a, second, ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(
        scanned(&conn, &[a]).unwrap(),
        [Some(1_700_000_001_000_000_000)]
    );
}

#[test]
fn a_folder_scan_before_the_epoch_round_trips() {
    let conn = db::open_in_memory().unwrap();
    let folder = PathBuf::from("/music");
    let at = UNIX_EPOCH - Duration::from_secs(5);
    record_folder_scan(&conn, &folder, at, ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(scanned(&conn, &[folder]).unwrap(), [Some(-5_000_000_000)]);
}

#[test]
fn a_non_utf8_folder_scan_is_not_recorded() {
    let conn = db::open_in_memory().unwrap();
    let folder = PathBuf::from("/music").join(non_utf8_name());
    record_folder_scan(&conn, &folder, UNIX_EPOCH, ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(scanned(&conn, &[folder]).unwrap(), [None]);
}

#[test]
fn prune_forgets_the_scans_of_removed_folders_only() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let (keep, drop) = (dir.path().join("keep"), dir.path().join("drop"));
    let keeper = dir.path().join("keeper");
    for folder in [&keep, &drop, &keeper] {
        record_folder_scan(&conn, folder, UNIX_EPOCH, ScanMode::Quick, Duration::ZERO).unwrap();
    }
    prune_resolving(&mut conn, std::slice::from_ref(&keep)).unwrap();
    assert_eq!(
        scanned(&conn, &[keep, drop, keeper]).unwrap(),
        [Some(0), None, None]
    );
}

#[test]
fn prune_forgets_the_scan_of_a_removed_folder_while_another_is_unavailable() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let (keep, drop) = (dir.path().join("keep"), dir.path().join("drop"));
    let unmounted = dir.path().join("unmounted-drive");
    for folder in [&keep, &drop] {
        record_folder_scan(&conn, folder, UNIX_EPOCH, ScanMode::Quick, Duration::ZERO).unwrap();
    }
    assert_eq!(
        prune_resolving(&mut conn, &[keep.clone(), unmounted]).unwrap(),
        None
    );
    assert_eq!(scanned(&conn, &[keep, drop]).unwrap(), [Some(0), None]);
}

#[test]
fn prune_forgets_the_scan_of_a_folder_covered_by_a_new_parent() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    scan_two_folders(&mut conn, &dir);
    let keep = dir.path().join("keep");
    record_folder_scan(&conn, &keep, UNIX_EPOCH, ScanMode::Quick, Duration::ZERO).unwrap();
    prune_resolving(&mut conn, &[dir.path().to_path_buf()]).unwrap();
    assert_eq!(scanned(&conn, &[keep]).unwrap(), [None]);
}

#[test]
fn a_quick_scan_keeps_the_time_of_the_last_thorough_one() {
    let conn = db::open_in_memory().unwrap();
    let folder = PathBuf::from("/music");
    let scan = |conn: &Connection| {
        folder_scans(conn, std::slice::from_ref(&folder)).unwrap()[0]
            .map(|scan| (scan.scanned_ns, scan.thorough_ns))
    };
    let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);

    record_folder_scan(&conn, &folder, at(1), ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(scan(&conn), Some((1_000_000_000, None)));
    record_folder_scan(&conn, &folder, at(2), ScanMode::Thorough, Duration::ZERO).unwrap();
    record_folder_scan(&conn, &folder, at(3), ScanMode::Quick, Duration::ZERO).unwrap();
    assert_eq!(scan(&conn), Some((3_000_000_000, Some(2_000_000_000))));
}

#[test]
fn prune_drops_the_covers_of_the_tracks_it_removes() {
    let dir = TempDir::new();
    dir.touch("keep/1.mp3");
    dir.touch("drop/1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let with = |hash| TrackMeta {
        art: art(hash),
        ..meta("A", hash, 1)
    };
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("keep/1.mp3", with("kept")),
            ("drop/1.mp3", with("dropped")),
        ],
    );
    prune_resolving(&mut conn, &[dir.path().join("keep")]).unwrap();
    assert_eq!(art_hashes(&conn), ["kept"]);
}

fn track_id(conn: &Connection, title: &str) -> i64 {
    conn.query_row(
        "SELECT id FROM tracks WHERE title = :title",
        named_params! { ":title": title },
        |r| r.get("id"),
    )
    .unwrap()
}

fn ids(conn: &Connection, sql: &str) -> Vec<i64> {
    conn.prepare(sql)
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn track_ids(conn: &Connection) -> Vec<i64> {
    ids(conn, "SELECT id FROM tracks ORDER BY id")
}

/// The tracks whose tags are stored.
fn tag_rows(conn: &Connection) -> Vec<i64> {
    ids(conn, "SELECT track_id FROM track_tags ORDER BY track_id")
}

#[test]
fn forgetting_missing_tracks_deletes_only_those_asked_for_and_never_present_ones() {
    let dir = TempDir::new();
    for f in ["keep.mp3", "gone1.mp3", "gone2.mp3"] {
        dir.touch(f);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    dir.remove("gone1.mp3");
    dir.remove("gone2.mp3");
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);

    let ids = [track_id(&conn, "gone1"), track_id(&conn, "keep"), i64::MAX];
    assert_eq!(forget_missing(&mut conn, Some(&ids)).unwrap(), [ids[0]]);
    assert_eq!(missing_titles(&conn), ["gone2"]);
    assert_eq!(present_titles(&conn), ["keep"]);
    assert!(forget_missing(&mut conn, Some(&[])).unwrap().is_empty());
    assert_eq!(missing_titles(&conn), ["gone2"]);
    assert_eq!(tag_rows(&conn), track_ids(&conn));
}

#[test]
fn forgetting_every_missing_track_drops_their_albums_and_covers() {
    let dir = TempDir::new();
    dir.touch("keep.mp3");
    dir.touch("gone.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let with = |album, hash| TrackMeta {
        art: art(hash),
        ..meta("A", album, 1)
    };
    let tags = [
        ("keep.mp3", with("Kept", "kept")),
        ("gone.mp3", with("Gone", "gone")),
    ];
    scan_tags(&mut conn, &dir, &tags);
    dir.remove("gone.mp3");
    scan_tags(&mut conn, &dir, &tags[..1]);
    let album_count = |conn: &Connection| -> i64 {
        conn.query_row("SELECT COUNT(*) AS n FROM albums", [], |r| r.get("n"))
            .unwrap()
    };
    assert_eq!(album_count(&conn), 2, "a missing track keeps its album");

    assert_eq!(forget_missing(&mut conn, None).unwrap().len(), 1);
    assert!(query::missing_tracks(&conn).unwrap().is_empty());
    assert_eq!(album_count(&conn), 1);
    assert_eq!(art_hashes(&conn), ["kept"]);
    assert_eq!(tag_rows(&conn), track_ids(&conn));
    assert!(forget_missing(&mut conn, None).unwrap().is_empty());
}

#[test]
fn a_forgotten_track_whose_file_returns_is_added_anew() {
    let dir = TempDir::new();
    dir.touch("music/song.mp3");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    dir.rename("music/song.mp3", "away/song.mp3");
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    forget_missing(&mut conn, None).unwrap();

    dir.rename("away/song.mp3", "music/song.mp3");
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Thorough);
    assert_eq!((report.added, report.restored), (1, 0), "{report:?}");
    assert_eq!(present_titles(&conn), ["song"]);
}

#[test]
fn a_folder_keeps_how_long_its_last_quick_and_thorough_scans_took() {
    let conn = db::open_in_memory().unwrap();
    let folder = PathBuf::from("/music");
    let took = |conn: &Connection| {
        let scan = folder_scans(conn, std::slice::from_ref(&folder)).unwrap()[0].unwrap();
        (scan.quick_took_ms, scan.thorough_took_ms)
    };
    let record = |mode, ms| {
        record_folder_scan(&conn, &folder, UNIX_EPOCH, mode, Duration::from_millis(ms)).unwrap();
    };

    record(ScanMode::Quick, 1_500);
    assert_eq!(took(&conn), (Some(1_500), None));
    record(ScanMode::Thorough, 90_000);
    assert_eq!(took(&conn), (Some(1_500), Some(90_000)));
    record(ScanMode::Quick, 2_000);
    assert_eq!(took(&conn), (Some(2_000), Some(90_000)));
}
