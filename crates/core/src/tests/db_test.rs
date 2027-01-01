use super::*;
use crate::query;
use crate::test_util::library_with_tracks;

#[test]
fn a_negative_schema_version_is_rejected() {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "user_version", -1).unwrap();
    assert!(matches!(migrate(&conn), Err(CoreError::SchemaInvalid(-1))));
}

#[test]
fn a_failed_migration_leaves_no_transaction_open_and_the_version_as_it_was() {
    let conn = open_in_memory().unwrap();
    // v4 drops `art.cache_path`, which the latest schema no longer has.
    conn.pragma_update(None, "user_version", 3).unwrap();
    assert!(migrate(&conn).is_err());
    assert!(conn.is_autocommit());
    let v: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get("user_version"))
        .unwrap();
    assert_eq!(v, 3);
}

#[test]
fn a_migration_that_fails_to_commit_leaves_no_transaction_open() {
    let dir = crate::test_util::TempDir::new();
    let path = dir.path().join("library.sqlite3");
    let conn = Connection::open(&path).unwrap();
    conn.busy_timeout(Duration::ZERO).unwrap();
    // A reader's open transaction holds the file, so the first migration
    // runs but its COMMIT is refused as busy.
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_master;")
        .unwrap();
    assert!(migrate(&conn).is_err());
    assert!(conn.is_autocommit());
    reader.execute_batch("COMMIT").unwrap();
    let v: i64 = reader
        .pragma_query_value(None, "user_version", |r| r.get("user_version"))
        .unwrap();
    assert_eq!(v, 0);
    migrate(&conn).unwrap();
}

#[test]
fn a_newer_schema_is_rejected_and_migrations_reach_the_latest() {
    let conn = open_in_memory().unwrap();
    let v: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get("user_version"))
        .unwrap();
    assert_eq!(v, SCHEMA_VERSION);
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(matches!(
        migrate(&conn),
        Err(CoreError::SchemaTooNew { .. })
    ));
}

#[test]
fn a_v1_database_with_data_upgrades() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 1; COMMIT;",
        MIGRATIONS[0]
    ))
    .unwrap();
    conn.execute_batch(
        "INSERT INTO albums (id, album_artist, album_artist_key, title, title_key)
             VALUES (1, 'A', 'a', 'T', 't');
         INSERT INTO tracks (path, mtime_ns, size, album_id, duration_ms, codec)
             VALUES ('/x.mp3', 0, 0, 1, 0, 'mp3');",
    )
    .unwrap();
    migrate(&conn).unwrap();
    let album: Option<String> = conn
        .query_row("SELECT album FROM tracks WHERE path = '/x.mp3'", [], |r| {
            r.get("album")
        })
        .unwrap();
    assert_eq!(album, None, "v1 rows have no album tag until re-read");
}

#[test]
fn a_v3_database_drops_the_art_cache_path_and_keeps_its_covers() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; {}; {}; PRAGMA user_version = 3; COMMIT;",
        MIGRATIONS[0], MIGRATIONS[1], MIGRATIONS[2]
    ))
    .unwrap();
    conn.execute(
        "INSERT INTO art (id, hash, mime, cache_path) VALUES (1, 'h', 'image/png', '/old.jpg')",
        [],
    )
    .unwrap();
    migrate(&conn).unwrap();
    let has_cache_path: bool = conn
        .query_row(
            "SELECT count(*) > 0 AS found FROM pragma_table_info('art')
             WHERE name = 'cache_path'",
            [],
            |r| r.get("found"),
        )
        .unwrap();
    assert!(!has_cache_path);
    let cover: (String, String) = conn
        .query_row("SELECT hash, mime FROM art WHERE id = 1", [], |r| {
            Ok((r.get("hash")?, r.get("mime")?))
        })
        .unwrap();
    assert_eq!(cover, ("h".to_string(), "image/png".to_string()));
}

#[test]
fn many_connections_can_open_a_new_database_at_once() {
    let dir = crate::test_util::TempDir::new();
    let path = dir.path().join("new.sqlite3");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (path, barrier) = (path.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                open(&path).map(|_| ())
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap().unwrap();
    }
    let conn = open(&path).unwrap();
    let v: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get("user_version"))
        .unwrap();
    assert_eq!(v, SCHEMA_VERSION);
}

#[test]
fn a_write_while_another_connection_writes_is_busy_and_other_errors_are_not() {
    let dir = crate::test_util::TempDir::new();
    let path = dir.path().join("lib.sqlite3");
    let writer = open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let other = open(&path).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    let write = |sql| other.execute_batch(sql).map_err(CoreError::from);
    assert!(write("DELETE FROM queue_state").unwrap_err().is_busy());
    assert!(!write("DELETE FROM no_such_table").unwrap_err().is_busy());
}

#[test]
fn a_v5_database_keeps_its_tracks_present() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 5; COMMIT;",
        MIGRATIONS[..5].join(";")
    ))
    .unwrap();
    conn.execute_batch(
        "INSERT INTO albums (id, album_artist, album_artist_key, title, title_key)
         VALUES (1, 'A', 'a', 'T', 't');
         INSERT INTO tracks (path, mtime_ns, size, album_id, duration_ms, codec)
         VALUES ('/x.mp3', 0, 0, 1, 1000, 'mp3');",
    )
    .unwrap();
    migrate(&conn).unwrap();
    assert_eq!(crate::query::track_list(&conn).unwrap().len(), 1);
    assert!(crate::query::missing_tracks(&conn).unwrap().is_empty());
}

/// Turns a current schema back into v19's, for tests that fake an older
/// schema from a database the current code filled in. The triggers are only
/// there for later migrations to drop.
const UNDO_V20: &str = "
    DROP VIEW tracks_fts_rows;
    DROP TRIGGER tracks_fts_insert;
    DROP TRIGGER tracks_fts_delete;
    DROP TRIGGER tracks_fts_update;
    CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN SELECT 1; END;
    CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN SELECT 1; END;
    CREATE TRIGGER tracks_fts_update AFTER UPDATE ON tracks BEGIN SELECT 1; END;
    ALTER TABLE tracks DROP COLUMN more_artists;
    ALTER TABLE tracks DROP COLUMN more_album_artists;
    ALTER TABLE tracks DROP COLUMN more_genres;";

/// As [`UNDO_V20`], back to v11's.
const UNDO_V12: &str = "
    CREATE TABLE queue (
        position          INTEGER PRIMARY KEY,
        track_id          INTEGER NOT NULL,
        original_position INTEGER
    );
    DROP TABLE list_items;
    DROP TABLE lists;";

#[test]
fn a_v7_database_rereads_every_file_once_to_fill_in_bit_rates() {
    let dir = crate::test_util::TempDir::new();
    dir.write("1.wav", &crate::test_util::wav_bytes(1000));
    let mut conn = open_in_memory().unwrap();
    let quick = |conn: &mut Connection| {
        crate::scan::scan(conn, dir.path(), crate::ScanMode::Quick, &mut |_| {}).unwrap()
    };
    quick(&mut conn);
    let before = crate::query::track_list(&conn).unwrap()[0].clone();
    conn.execute_batch(&format!(
        "{UNDO_V20}
         ALTER TABLE tracks DROP COLUMN bitrate_kbps;
         ALTER TABLE tracks DROP COLUMN reader_version;
         ALTER TABLE tracks DROP COLUMN genre;
         ALTER TABLE albums DROP COLUMN genre;
         ALTER TABLE queue_state DROP COLUMN resume_ms;
         ALTER TABLE queue_state DROP COLUMN repeat;
         DROP TABLE track_tags;
         ALTER TABLE folder_scans DROP COLUMN thorough_ns;
         ALTER TABLE folder_scans DROP COLUMN quick_took_ms;
         ALTER TABLE folder_scans DROP COLUMN thorough_took_ms;
         {UNDO_V12}
         PRAGMA user_version = 7;"
    ))
    .unwrap();

    migrate(&conn).unwrap();
    assert_eq!(
        crate::query::track_list(&conn).unwrap()[0].bitrate_kbps,
        None
    );
    let report = quick(&mut conn);
    assert_eq!(
        (report.updated, report.dirs_skipped.len()),
        (1, 0),
        "{report:?}"
    );
    let after = crate::query::track_list(&conn).unwrap()[0].clone();
    assert_eq!(after, before);

    let report = quick(&mut conn);
    assert_eq!(report.updated, 0, "{report:?}");
}

#[test]
fn a_v8_database_rereads_every_file_once() {
    let dir = crate::test_util::TempDir::new();
    dir.write("1.wav", &crate::test_util::wav_bytes(1000));
    let mut conn = open_in_memory().unwrap();
    let quick = |conn: &mut Connection| {
        crate::scan::scan(conn, dir.path(), crate::ScanMode::Quick, &mut |_| {}).unwrap()
    };
    quick(&mut conn);
    conn.execute_batch(&format!(
        "{UNDO_V20}
         ALTER TABLE tracks DROP COLUMN reader_version;
         ALTER TABLE tracks DROP COLUMN genre;
         ALTER TABLE albums DROP COLUMN genre;
         ALTER TABLE queue_state DROP COLUMN resume_ms;
         ALTER TABLE queue_state DROP COLUMN repeat;
         DROP TABLE track_tags;
         ALTER TABLE folder_scans DROP COLUMN thorough_ns;
         ALTER TABLE folder_scans DROP COLUMN quick_took_ms;
         ALTER TABLE folder_scans DROP COLUMN thorough_took_ms;
         {UNDO_V12}
         PRAGMA user_version = 8;"
    ))
    .unwrap();

    migrate(&conn).unwrap();
    assert_eq!(quick(&mut conn).updated, 1);
    assert_eq!(quick(&mut conn).updated, 0);
}

#[test]
fn a_v9_database_rereads_every_file_once_to_fill_in_genres() {
    let dir = crate::test_util::TempDir::new();
    dir.touch("1.mp3");
    let mut conn = open_in_memory().unwrap();
    let quick = |conn: &mut Connection| {
        let read = |_: &std::path::Path| {
            let mut m = crate::test_util::meta("A", "Album", 1);
            m.genre = Some("Jazz".to_owned());
            Ok(m)
        };
        crate::scan::scan_using(conn, dir.path(), crate::ScanMode::Quick, read, &mut |_| {})
            .unwrap()
    };
    let genres = |conn: &Connection| {
        let track = crate::query::track_list(conn).unwrap().remove(0);
        (track.genre, track.album_genre)
    };
    quick(&mut conn);
    conn.execute_batch(&format!(
        "{UNDO_V20}
         ALTER TABLE tracks DROP COLUMN genre;
         ALTER TABLE albums DROP COLUMN genre;
         UPDATE tracks SET reader_version = 1;
         ALTER TABLE queue_state DROP COLUMN resume_ms;
         ALTER TABLE queue_state DROP COLUMN repeat;
         DROP TABLE track_tags;
         ALTER TABLE folder_scans DROP COLUMN thorough_ns;
         ALTER TABLE folder_scans DROP COLUMN quick_took_ms;
         ALTER TABLE folder_scans DROP COLUMN thorough_took_ms;
         {UNDO_V12}
         PRAGMA user_version = 9;"
    ))
    .unwrap();

    migrate(&conn).unwrap();
    assert_eq!(genres(&conn), (None, None));
    assert_eq!(quick(&mut conn).updated, 1);
    let jazz = Some("Jazz".to_owned());
    assert_eq!(genres(&conn), (jazz.clone(), jazz));
    assert_eq!(quick(&mut conn).updated, 0);
}

#[test]
fn a_v15_database_rereads_every_file_once_to_store_its_tags() {
    let dir = crate::test_util::TempDir::new();
    dir.write("1.wav", &crate::test_util::wav_bytes(1000));
    let mut conn = open_in_memory().unwrap();
    let quick = |conn: &mut Connection| {
        crate::scan::scan(conn, dir.path(), crate::ScanMode::Quick, &mut |_| {}).unwrap()
    };
    let details = |conn: &Connection| {
        let id = crate::query::track_list(conn).unwrap()[0].id;
        crate::query::track_properties(conn, id)
            .unwrap()
            .unwrap()
            .details
    };
    quick(&mut conn);
    conn.execute_batch(&format!(
        "{UNDO_V20}
         DROP TABLE track_tags;
         ALTER TABLE folder_scans DROP COLUMN thorough_ns;
         ALTER TABLE folder_scans DROP COLUMN quick_took_ms;
         ALTER TABLE folder_scans DROP COLUMN thorough_took_ms;
         ALTER TABLE tracks DROP COLUMN rg_track_gain;
         ALTER TABLE tracks DROP COLUMN rg_track_peak;
         ALTER TABLE tracks DROP COLUMN rg_album_gain;
         ALTER TABLE tracks DROP COLUMN rg_album_peak;
         UPDATE tracks SET reader_version = 2;
         PRAGMA user_version = 15;"
    ))
    .unwrap();

    migrate(&conn).unwrap();
    assert_eq!(details(&conn), None);
    assert_eq!(quick(&mut conn).updated, 1);
    let stored = details(&conn).unwrap();
    assert_eq!(
        (stored.file_type.as_str(), stored.properties.channels),
        ("Wav", Some(1))
    );
    assert_eq!(quick(&mut conn).updated, 0);
}

#[test]
fn a_v16_database_keeps_its_folder_scans_with_no_thorough_scan_recorded() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 16; COMMIT;",
        MIGRATIONS[..16].join(";")
    ))
    .unwrap();
    conn.execute_batch("INSERT INTO folder_scans (path, scanned_ns) VALUES ('/music', 5);")
        .unwrap();
    migrate(&conn).unwrap();
    assert_eq!(
        crate::folders::folder_scans(&conn, &[std::path::PathBuf::from("/music")]).unwrap(),
        [Some(crate::FolderScan {
            scanned_ns: 5,
            thorough_ns: None,
            quick_took_ms: None,
            thorough_took_ms: None,
        })]
    );
}

#[test]
fn a_v18_database_keeps_its_folder_scans_with_no_scan_times() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 18; COMMIT;",
        MIGRATIONS[..18].join(";")
    ))
    .unwrap();
    conn.execute_batch(
        "INSERT INTO folder_scans (path, scanned_ns, thorough_ns) VALUES ('/music', 5, 5);",
    )
    .unwrap();
    migrate(&conn).unwrap();
    assert_eq!(
        crate::folders::folder_scans(&conn, &[std::path::PathBuf::from("/music")]).unwrap(),
        [Some(crate::FolderScan {
            scanned_ns: 5,
            thorough_ns: Some(5),
            quick_took_ms: None,
            thorough_took_ms: None,
        })]
    );
}

#[test]
fn a_v10_database_keeps_its_queue_and_resumes_from_the_start() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 10; COMMIT;",
        MIGRATIONS[..10].join(";")
    ))
    .unwrap();
    conn.execute_batch(
        "INSERT INTO albums (id, album_artist, album_artist_key, title, title_key)
         VALUES (1, 'A', 'a', 'T', 't');
         INSERT INTO tracks (id, path, mtime_ns, size, album_id, duration_ms, codec)
         VALUES (1, '/x.mp3', 0, 0, 1, 1000, 'mp3');
         INSERT INTO queue (position, track_id) VALUES (0, 1);
         INSERT INTO queue_state (id, cursor) VALUES (1, 0);",
    )
    .unwrap();
    migrate(&conn).unwrap();
    let queue = crate::queue::load(&conn).unwrap();
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.resume_position(), Duration::ZERO);
}

#[test]
fn a_v11_database_keeps_its_queue_unshuffled_with_its_cursor_and_resume_position() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 11; COMMIT;",
        MIGRATIONS[..11].join(";")
    ))
    .unwrap();
    crate::test_util::library_with_tracks(&conn, &[1, 2, 3]);
    conn.execute_batch(
        "INSERT INTO queue (position, track_id, original_position)
         VALUES (0, 2, 1), (1, 3, 3), (2, 1, 0), (3, 2, 2);
         INSERT INTO queue_state (id, cursor, shuffle, resume_ms) VALUES (1, 0, 1, 1234);",
    )
    .unwrap();
    migrate(&conn).unwrap();
    let mut queue = crate::queue::load(&conn).unwrap();
    assert!(queue.shuffle());
    assert_eq!(queue.current_index(), Some(0));
    assert_eq!(queue.resume_position(), Duration::from_millis(1234));
    let _ = queue.set_shuffle(false);
    let ids: Vec<i64> = queue.items().iter().map(|item| item.track_id).collect();
    assert_eq!(ids, [1, 2, 2, 3]);
    assert_eq!(queue.current_index(), Some(1), "the first of the two 2s");
}

#[test]
fn only_changes_to_what_search_holds_rebuild_a_tracks_search_entry() {
    let conn = open_in_memory().unwrap();
    library_with_tracks(&conn, &[1]);
    for (set, reindexed) in [
        ("played_ns = 5", false),
        ("missing_ns = 5", false),
        ("missing_ns = NULL", false),
        ("added_ns = 5", false),
        ("mtime_ns = -1", false),
        ("title = 'Zebra'", true),
        ("artist = 'Okapi'", true),
        ("genre = 'Jazz'", true),
        ("more_artists = 'Quokka'", true),
        ("more_album_artists = 'Numbat'", true),
        ("more_genres = 'Ska'", true),
        ("album_id = album_id", true),
    ] {
        let before = conn.total_changes();
        conn.execute(&format!("UPDATE tracks SET {set} WHERE id = 1"), [])
            .unwrap();
        assert_eq!(conn.total_changes() - before > 1, reindexed, "{set}");
    }
    for word in [
        "zebra",
        "okapi",
        "quokka",
        "numbat",
        "genre:jazz",
        "genre:ska",
    ] {
        assert_eq!(
            query::search_ids(&conn, word).unwrap(),
            [1].into(),
            "{word}"
        );
    }
}

#[test]
fn a_v13_database_keeps_its_tracks_and_search_and_never_reuses_an_id_a_list_holds() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "BEGIN; {}; PRAGMA user_version = 13; COMMIT;",
        MIGRATIONS[..13].join(";")
    ))
    .unwrap();
    library_with_tracks(&conn, &[1, 2, 3]);
    conn.execute_batch(
        "UPDATE tracks SET title = 'Song ' || id, played_ns = id, genre = 'Jazz';
         INSERT INTO lists (id, kind, name, created_ns) VALUES (2, 'playlist', 'P', 0);
         INSERT INTO list_items (list_id, position, track_id) VALUES (2, 0, 3), (2, 1, 9);",
    )
    .unwrap();
    let rows = |conn: &Connection| -> Vec<Vec<rusqlite::types::Value>> {
        let mut stmt = conn.prepare("SELECT * FROM tracks ORDER BY id").unwrap();
        let columns = stmt.column_count();
        stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let columns = |conn: &Connection| -> Vec<(String, String, bool, Option<String>, i64)> {
        conn.prepare(
            "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('tracks')",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let (rows_before, columns_before) = (rows(&conn), columns(&conn));

    migrate(&conn).unwrap();
    // Later migrations add columns at the end.
    let kept = columns_before.len();
    let rows_after: Vec<_> = rows(&conn)
        .into_iter()
        .map(|row| row[..kept].to_vec())
        .collect();
    assert_eq!(rows_after, rows_before);
    assert_eq!(columns(&conn)[..kept], columns_before);
    assert_eq!(query::search_ids(&conn, "song").unwrap(), [1, 2, 3].into());
    assert_eq!(
        query::search_ids(&conn, "genre:jazz").unwrap(),
        [1, 2, 3].into()
    );
    conn.execute_batch(
        "UPDATE tracks SET title = 'Zebra' WHERE id = 1; DELETE FROM tracks WHERE id = 2;",
    )
    .unwrap();
    assert_eq!(query::search_ids(&conn, "zebra").unwrap(), [1].into());
    assert_eq!(query::search_ids(&conn, "song").unwrap(), [3].into());

    conn.execute(
        "INSERT INTO tracks (path, mtime_ns, size, album_id, duration_ms, codec, title)
         VALUES ('new.mp3', 0, 0, 1, 1000, 'mp3', 'New')",
        [],
    )
    .unwrap();
    assert_eq!(
        conn.last_insert_rowid(),
        10,
        "past the 9 the playlist holds"
    );
    assert_eq!(query::search_ids(&conn, "new").unwrap(), [10].into());
}

#[test]
fn opening_an_existing_database_neither_creates_nor_migrates_it() {
    let dir = crate::test_util::TempDir::new();
    let path = dir.path().join("lib.sqlite3");
    assert!(open_read_only(&path).is_err());
    assert!(!path.exists());
    let conn = open(&path).unwrap();
    for version in [SCHEMA_VERSION - 1, SCHEMA_VERSION + 1] {
        conn.pragma_update(None, "user_version", version).unwrap();
        assert!(
            matches!(
                open_read_only(&path),
                Err(CoreError::SchemaNotMigrated { .. } | CoreError::SchemaTooNew { .. })
            ),
            "version {version}"
        );
        assert_eq!(schema_version(&conn).unwrap(), version);
    }
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)
        .unwrap();
    open_read_only(&path).unwrap();
}

#[test]
fn a_read_only_connection_reads_what_others_write_and_cannot_write() {
    let dir = crate::test_util::TempDir::new();
    let path = dir.path().join("lib.sqlite3");
    let writer = open(&path).unwrap();
    let reader = open_read_only(&path).unwrap();
    let count = |conn: &Connection| -> i64 {
        conn.query_row("SELECT COUNT(*) FROM queue_state", [], |row| row.get(0))
            .unwrap()
    };
    let write = "INSERT OR REPLACE INTO queue_state (id, cursor, shuffle, repeat, resume_ms)
                 VALUES (1, NULL, 0, 0, 0)";
    writer.execute_batch(write).unwrap();
    assert_eq!(count(&reader), 1);
    let err = reader.execute_batch(write).unwrap_err();
    assert_eq!(err.sqlite_error_code(), Some(rusqlite::ErrorCode::ReadOnly));
    writer.execute_batch("DELETE FROM queue_state").unwrap();
    assert_eq!(count(&reader), 0);
}
