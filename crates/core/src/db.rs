//! The schema version lives in `PRAGMA user_version`. Each entry in [`MIGRATIONS`]
//! upgrades the schema by one version and runs in its own transaction.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::{CoreError, Result};

/// Migration `i` upgrades the schema from version `i` to `i + 1`.
const MIGRATIONS: &[&str] = &[
    // v1: initial schema.
    r#"
    CREATE TABLE art (
        id         INTEGER PRIMARY KEY,
        hash       TEXT NOT NULL UNIQUE,   -- blake3 of the embedded image bytes
        mime       TEXT,
        cache_path TEXT                    -- never used; dropped in v4
    );

    CREATE TABLE albums (
        id               INTEGER PRIMARY KEY,
        album_artist     TEXT NOT NULL,    -- display string (album artist, or track artist fallback)
        album_artist_key TEXT NOT NULL,
        title            TEXT NOT NULL,
        title_key        TEXT NOT NULL,
        year_max         INTEGER,          -- max track year; NULL = Unknown
        art_id           INTEGER REFERENCES art(id) ON DELETE SET NULL,
        UNIQUE (album_artist_key, title_key)
    );

    CREATE TABLE tracks (
        id           INTEGER PRIMARY KEY,
        path         TEXT NOT NULL UNIQUE,
        mtime_ns     INTEGER NOT NULL,
        size         INTEGER NOT NULL,
        title        TEXT,
        artist       TEXT,
        album_artist TEXT,                 -- the track's own album artist tag, if any
        album_id     INTEGER NOT NULL REFERENCES albums(id),
        disc_no      INTEGER,
        track_no     INTEGER,
        year         INTEGER,              -- the track's own year tag
        duration_ms  INTEGER NOT NULL,
        codec        TEXT NOT NULL,
        sample_rate  INTEGER,
        art_id       INTEGER REFERENCES art(id) ON DELETE SET NULL
    );
    CREATE INDEX tracks_album ON tracks(album_id, disc_no, track_no);
    CREATE INDEX tracks_art ON tracks(art_id);

    -- Full-text search over track and album fields. rowid = tracks.id.
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album_artist, album,
        tokenize = 'unicode61 remove_diacritics 2',
        prefix = '2 3'
    );
    CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album)
        SELECT new.id, new.title, new.artist, a.album_artist, a.title
        FROM albums a WHERE a.id = new.album_id;
    END;
    CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
    END;
    CREATE TRIGGER tracks_fts_update AFTER UPDATE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album)
        SELECT new.id, new.title, new.artist, a.album_artist, a.title
        FROM albums a WHERE a.id = new.album_id;
    END;

    -- Queue: an ordered snapshot of track IDs. No foreign key on
    -- purpose: rescans must never alter the queue.
    CREATE TABLE queue (
        position INTEGER PRIMARY KEY,
        track_id INTEGER NOT NULL
    );
    CREATE TABLE queue_state (
        id     INTEGER PRIMARY KEY CHECK (id = 1),
        cursor INTEGER
    );
    "#,
    // v2: the track's own album tag, so album display strings can be
    // refreshed from the album's first track (rows from v1 stay NULL until
    // the file changes and is re-read).
    r#"
    ALTER TABLE tracks ADD COLUMN album TEXT;
    "#,
    // v3: shuffle. `queue.position` is the play order; while shuffled,
    // `original_position` is the unshuffled order. `cursor` is a position.
    r#"
    ALTER TABLE queue ADD COLUMN original_position INTEGER;
    ALTER TABLE queue_state ADD COLUMN shuffle INTEGER NOT NULL DEFAULT 0;
    "#,
    // v4: thumbnails are named by cover hash, so `art` needs no cache path.
    r#"
    ALTER TABLE art DROP COLUMN cache_path;
    "#,
    // v5: Recently Added and Recently Played. Existing rows get `added_ns`
    // from their file times on the next scan; a SQL migration can't stat.
    r#"
    ALTER TABLE tracks ADD COLUMN added_ns INTEGER;   -- earliest of the file's created and modified times
    ALTER TABLE tracks ADD COLUMN played_ns INTEGER;  -- when playback of it last started
    "#,
    // v6: files a scan no longer finds are kept as missing, so an unmounted
    // share doesn't wipe its tracks. `dirs` lets a scan skip
    // directories whose mtime hasn't changed.
    r#"
    ALTER TABLE tracks ADD COLUMN missing_ns INTEGER; -- when a scan first found it gone; NULL = present
    CREATE TABLE dirs (
        path     TEXT PRIMARY KEY,
        mtime_ns INTEGER NOT NULL                  -- 0 = never skip
    ) WITHOUT ROWID;
    "#,
    // v7: when each library folder was last scanned.
    r#"
    CREATE TABLE folder_scans (
        path       TEXT PRIMARY KEY,
        scanned_ns INTEGER NOT NULL
    ) WITHOUT ROWID;
    "#,
    // v8: bit rates. An mtime no file has (an unreadable one is stored as 0)
    // makes the next scan re-read every file to fill them in; the upsert keeps
    // each track's id and dates.
    r#"
    ALTER TABLE tracks ADD COLUMN bitrate_kbps INTEGER;
    UPDATE tracks SET mtime_ns = -1;
    UPDATE dirs SET mtime_ns = 0;
    "#,
    // v9: the tag reader version each track was read with (`READER_VERSION`
    // in tags.rs), so a scan re-reads tracks read by an older one.
    r#"
    ALTER TABLE tracks ADD COLUMN reader_version INTEGER NOT NULL DEFAULT 0;
    "#,
    // v10: genres. Reader version 2 reads them, so the next scan fills them in.
    r#"
    ALTER TABLE tracks ADD COLUMN genre TEXT;
    ALTER TABLE albums ADD COLUMN genre TEXT;  -- the first genre in album order
    "#,
    // v11: where in the current track playback resumes.
    r#"
    ALTER TABLE queue_state ADD COLUMN resume_ms INTEGER NOT NULL DEFAULT 0;
    "#,
    // v12: ordered track lists, so playlists can share the queue's storage.
    // The queue becomes list 1, saved unshuffled: a shuffled queue is
    // shuffled anew when loaded, so `cursor` becomes a position in the
    // unshuffled order.
    r#"
    CREATE TABLE lists (
        id         INTEGER PRIMARY KEY,
        kind       TEXT NOT NULL,           -- 'queue'
        name       TEXT,
        created_ns INTEGER NOT NULL
    );
    CREATE TABLE list_items (
        list_id  INTEGER NOT NULL REFERENCES lists(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        track_id INTEGER NOT NULL,          -- no foreign key, as with v1's queue
        PRIMARY KEY (list_id, position)
    ) WITHOUT ROWID;
    INSERT INTO lists (id, kind, created_ns)
        VALUES (1, 'queue', CAST(unixepoch('subsec') * 1000 AS INTEGER) * 1000000);
    CREATE TEMP TABLE unshuffled AS
        SELECT position, track_id,
               ROW_NUMBER() OVER (ORDER BY COALESCE(original_position, position), position) - 1
                   AS new_position
        FROM queue;
    INSERT INTO list_items (list_id, position, track_id)
        SELECT 1, new_position, track_id FROM unshuffled;
    UPDATE queue_state
        SET cursor = (SELECT new_position FROM unshuffled WHERE position = queue_state.cursor);
    DROP TABLE unshuffled;
    DROP TABLE queue;
    "#,
    // v13: only changes to what the search index holds rebuild a track's
    // entry, not plays or missing marks. `refresh_albums` reindexes by
    // setting `album_id`.
    r#"
    DROP TRIGGER tracks_fts_update;
    CREATE TRIGGER tracks_fts_update AFTER UPDATE OF title, artist, album_id ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album)
        SELECT new.id, new.title, new.artist, a.album_artist, a.title
        FROM albums a WHERE a.id = new.album_id;
    END;
    "#,
    // v14: track ids are never reused. Lists keep the ids of deleted tracks
    // (no foreign key), so a reused id would put another track in their
    // place. SQLite can't add AUTOINCREMENT to a table, so it is rebuilt with
    // the same ids, and the sequence starts past every id a list holds.
    r#"
    DROP TRIGGER tracks_fts_insert;
    DROP TRIGGER tracks_fts_delete;
    DROP TRIGGER tracks_fts_update;
    CREATE TABLE tracks_new (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        path           TEXT NOT NULL UNIQUE,
        mtime_ns       INTEGER NOT NULL,
        size           INTEGER NOT NULL,
        title          TEXT,
        artist         TEXT,
        album_artist   TEXT,
        album_id       INTEGER NOT NULL REFERENCES albums(id),
        disc_no        INTEGER,
        track_no       INTEGER,
        year           INTEGER,
        duration_ms    INTEGER NOT NULL,
        codec          TEXT NOT NULL,
        sample_rate    INTEGER,
        art_id         INTEGER REFERENCES art(id) ON DELETE SET NULL,
        album          TEXT,
        added_ns       INTEGER,
        played_ns      INTEGER,
        missing_ns     INTEGER,
        bitrate_kbps   INTEGER,
        reader_version INTEGER NOT NULL DEFAULT 0,
        genre          TEXT
    );
    INSERT INTO tracks_new (
        id, path, mtime_ns, size, title, artist, album_artist, album_id, disc_no, track_no,
        year, duration_ms, codec, sample_rate, art_id, album, added_ns, played_ns,
        missing_ns, bitrate_kbps, reader_version, genre
    )
    SELECT
        id, path, mtime_ns, size, title, artist, album_artist, album_id, disc_no, track_no,
        year, duration_ms, codec, sample_rate, art_id, album, added_ns, played_ns,
        missing_ns, bitrate_kbps, reader_version, genre
    FROM tracks;
    DROP TABLE tracks;
    ALTER TABLE tracks_new RENAME TO tracks;
    CREATE INDEX tracks_album ON tracks(album_id, disc_no, track_no);
    CREATE INDEX tracks_art ON tracks(art_id);
    DELETE FROM sqlite_sequence WHERE name = 'tracks';
    INSERT INTO sqlite_sequence (name, seq) VALUES ('tracks', MAX(
        COALESCE((SELECT MAX(id) FROM tracks), 0),
        COALESCE((SELECT MAX(track_id) FROM list_items), 0)
    ));
    CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album)
        SELECT new.id, new.title, new.artist, a.album_artist, a.title
        FROM albums a WHERE a.id = new.album_id;
    END;
    CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
    END;
    CREATE TRIGGER tracks_fts_update AFTER UPDATE OF title, artist, album_id ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album)
        SELECT new.id, new.title, new.artist, a.album_artist, a.title
        FROM albums a WHERE a.id = new.album_id;
    END;
    "#,
    // v15: repeat (`Repeat::index`: 0 off, 1 all, 2 one).
    r#"
    ALTER TABLE queue_state ADD COLUMN repeat INTEGER NOT NULL DEFAULT 0;
    "#,
    // v16: everything each file's tags hold (`TrackDetails` as JSON), for
    // Properties. Reader version 3 reads it, so the next scan fills it in. A
    // migration that rebuilds `tracks` the way v14 does deletes these rows
    // with it (the foreign key cascades), so it must reset `reader_version`.
    r#"
    CREATE TABLE track_tags (
        track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        json     TEXT NOT NULL
    );
    "#,
    // v17: when each library folder last had a thorough scan, so a quick one
    // at startup can be made thorough once it is due.
    r#"
    ALTER TABLE folder_scans ADD COLUMN thorough_ns INTEGER;  -- NULL = never
    "#,
    // v18: ReplayGain (`Gains`): gains in dB against -18 LUFS, peaks linear.
    // Reader version 5 reads them, so the next scan fills them in.
    r#"
    ALTER TABLE tracks ADD COLUMN rg_track_gain REAL;
    ALTER TABLE tracks ADD COLUMN rg_track_peak REAL;
    ALTER TABLE tracks ADD COLUMN rg_album_gain REAL;
    ALTER TABLE tracks ADD COLUMN rg_album_peak REAL;
    "#,
    // v19: how long each library folder's last quick and thorough scans
    // took, from their thread's start, leaving out waiting for the writer.
    r#"
    ALTER TABLE folder_scans ADD COLUMN quick_took_ms INTEGER;     -- NULL = never
    ALTER TABLE folder_scans ADD COLUMN thorough_took_ms INTEGER;  -- NULL = never
    "#,
    // v20: search by genre, and by every value of a tag with several. Reader
    // version 6 reads the values after the first, so the next scan fills
    // them in.
    r#"
    ALTER TABLE tracks ADD COLUMN more_artists TEXT;
    ALTER TABLE tracks ADD COLUMN more_album_artists TEXT;
    ALTER TABLE tracks ADD COLUMN more_genres TEXT;
    DROP TRIGGER tracks_fts_insert;
    DROP TRIGGER tracks_fts_delete;
    DROP TRIGGER tracks_fts_update;
    DROP TABLE tracks_fts;
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album_artist, album, genre,
        tokenize = 'unicode61 remove_diacritics 2',
        prefix = '2 3'
    );
    CREATE VIEW tracks_fts_rows AS
        SELECT t.id, t.title,
               concat_ws('; ', t.artist, t.more_artists) AS artist,
               concat_ws('; ', a.album_artist, t.more_album_artists) AS album_artist,
               a.title AS album,
               concat_ws('; ', t.genre, t.more_genres) AS genre
        FROM tracks t JOIN albums a ON a.id = t.album_id;
    INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre)
        SELECT * FROM tracks_fts_rows;
    CREATE TRIGGER tracks_fts_insert AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre)
        SELECT * FROM tracks_fts_rows WHERE id = new.id;
    END;
    CREATE TRIGGER tracks_fts_delete AFTER DELETE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
    END;
    CREATE TRIGGER tracks_fts_update
    AFTER UPDATE OF title, artist, album_id, genre, more_artists, more_album_artists, more_genres
    ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre)
        SELECT * FROM tracks_fts_rows WHERE id = new.id;
    END;
    "#,
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// A time as the DB stores it: nanoseconds since the Unix epoch, negative
/// before it.
pub(crate) fn unix_ns(t: SystemTime) -> i64 {
    let to_i64 = |d: Duration| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX);
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => to_i64(d),
        Err(before_epoch) => -to_i64(before_epoch.duration()),
    }
}

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|source| CoreError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    let conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    configure(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

/// Unlike [`open`], never switches the file to WAL, which lasts in the file,
/// and a schema other than the latest is an error.
pub(crate) fn open_read_only(path: &Path) -> Result<Connection> {
    // `Connection::open`'s flags, without SQLITE_OPEN_CREATE.
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    set_busy_timeout(&conn)?;
    set_pragmas(&conn)?;
    let found = schema_version(&conn)?;
    if found > SCHEMA_VERSION {
        return Err(CoreError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    if found < SCHEMA_VERSION {
        return Err(CoreError::SchemaNotMigrated {
            found,
            latest: SCHEMA_VERSION,
        });
    }
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<()> {
    set_busy_timeout(conn)?;
    enable_wal(conn)?;
    set_pragmas(conn)
}

fn set_busy_timeout(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    Ok(())
}

fn set_pragmas(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(())
}

fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get("user_version"))?)
}

/// Switching a new file to WAL needs an exclusive lock, and SQLite can report
/// "busy" for it without waiting on the busy timeout when another connection
/// (one of the app's threads) is opening the same file. So retry briefly.
fn enable_wal(conn: &Connection) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let result = conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| {
            row.get::<_, String>("journal_mode")
        });
        match result {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::DatabaseBusy && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn migrate(conn: &Connection) -> Result<()> {
    let found = schema_version(conn)?;
    let Ok(skip) = usize::try_from(found) else {
        return Err(CoreError::SchemaInvalid(found));
    };
    if found > SCHEMA_VERSION {
        return Err(CoreError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    for (version, sql) in MIGRATIONS.iter().enumerate().skip(skip) {
        let next = version as i64 + 1;
        // Several connections can open a new file at once (the app's
        // threads): take the write lock, then check nobody migrated meanwhile.
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let current: i64 =
            tx.pragma_query_value(None, "user_version", |row| row.get("user_version"))?;
        if current < next {
            tracing::info!(from = version, to = next, "migrating library schema");
            tx.execute_batch(&format!("{sql}; PRAGMA user_version = {next};"))?;
        }
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/db_test.rs"]
mod tests;
