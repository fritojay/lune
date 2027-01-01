//! Saving tracks and keeping their albums and covers up to date, for a scan,
//! pruning, and every other source of tracks.

use std::collections::HashSet;
use std::time::SystemTime;

use rusqlite::{OptionalExtension, Transaction, named_params};

use crate::Result;
use crate::db::unix_ns;
use crate::normalize;
use crate::query::ALBUM_TRACK_ORDER;
use crate::tags::{READER_VERSION, TrackMeta};

/// Rows a scan changed, for [`refresh_albums`] to bring up to date.
#[derive(Default)]
pub(crate) struct Touched {
    pub(crate) albums: HashSet<i64>,
    /// Covers that may have lost their last track.
    pub(crate) art: HashSet<i64>,
}

/// A track to save, from any source: a file whose tags were read, or one
/// made up, such as a generated library's.
#[derive(Debug, Clone)]
pub struct NewTrack {
    /// As stored, so always UTF-8.
    pub path: String,
    /// When its source last changed, and its size: a quick scan reads a
    /// file again when either differs.
    pub modified: Option<SystemTime>,
    pub size: u64,
    pub added: Option<SystemTime>,
    pub meta: TrackMeta,
}

/// A [`NewTrack`] as the DB stores it.
pub(crate) struct TrackRow {
    pub(crate) path: String,
    mtime_ns: i64,
    size: i64,
    added_ns: Option<i64>,
    meta: TrackMeta,
}

impl From<NewTrack> for TrackRow {
    fn from(track: NewTrack) -> Self {
        Self {
            path: track.path,
            mtime_ns: mtime_ns(track.modified),
            size: size(track.size),
            added_ns: track.added.map(unix_ns),
            meta: track.meta,
        }
    }
}

pub(crate) fn mtime_ns(modified: Option<SystemTime>) -> i64 {
    modified.map_or(0, unix_ns)
}

pub(crate) fn size(size: u64) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

/// Returns whether there was a track at `path`.
pub(crate) fn delete_track(
    tx: &Transaction<'_>,
    path: &str,
    touched: &mut Touched,
) -> Result<bool> {
    let deleted = tx
        .prepare_cached("DELETE FROM tracks WHERE path = :path RETURNING album_id, art_id")?
        .query_row(named_params! { ":path": path }, |row| {
            Ok((row.get("album_id")?, row.get::<_, Option<i64>>("art_id")?))
        })
        .optional()?;
    if let Some((album_id, art_id)) = deleted {
        touched.albums.insert(album_id);
        touched.art.extend(art_id);
    }
    Ok(deleted.is_some())
}

/// Returns whether the track is new.
pub(crate) fn upsert_track(
    tx: &Transaction<'_>,
    track: &TrackRow,
    touched: &mut Touched,
) -> Result<bool> {
    let TrackRow {
        path,
        mtime_ns,
        size,
        added_ns,
        meta,
    } = track;
    let album_artist = meta
        .album_artist
        .as_deref()
        .or(meta.artist.as_deref())
        .unwrap_or("");
    let album_title = meta.album.as_deref().unwrap_or("");
    // The no-op DO UPDATE makes RETURNING yield the existing row's id.
    // Display strings are refreshed afterwards in `refresh_albums`.
    let album_id: i64 = tx
        .prepare_cached(
            "INSERT INTO albums (album_artist, album_artist_key, title, title_key)
             VALUES (:album_artist, :album_artist_key, :title, :title_key)
             ON CONFLICT (album_artist_key, title_key) DO UPDATE SET id = id
             RETURNING id",
        )?
        .query_row(
            named_params! {
                ":album_artist": album_artist,
                ":album_artist_key": normalize::key(album_artist),
                ":title": album_title,
                ":title_key": normalize::key(album_title),
            },
            |row| row.get("id"),
        )?;

    let art_id: Option<i64> = match &meta.art {
        Some(art) => Some(
            tx.prepare_cached(
                "INSERT INTO art (hash, mime) VALUES (:hash, :mime)
                 ON CONFLICT (hash) DO UPDATE SET id = id
                 RETURNING id",
            )?
            .query_row(
                named_params! { ":hash": art.hash, ":mime": art.mime },
                |row| row.get("id"),
            )?,
        ),
        None => None,
    };

    // RETURNING below only sees the new row, so the album and cover the
    // track leaves are read first.
    let old: Option<(i64, Option<i64>)> = tx
        .prepare_cached("SELECT album_id, art_id FROM tracks WHERE path = :path")?
        .query_row(named_params! { ":path": path }, |row| {
            Ok((row.get("album_id")?, row.get("art_id")?))
        })
        .optional()?;
    if let Some((old_album, old_art)) = old {
        touched.albums.insert(old_album);
        touched.art.extend(old_art);
    }
    touched.albums.insert(album_id);

    // Upsert keeps the track id stable across rescans (the queue refers to it).
    let track_id: i64 = tx
        .prepare_cached(
            "INSERT INTO tracks (path, mtime_ns, size, title, artist, album_artist, album_id,
                             disc_no, track_no, year, duration_ms, codec, sample_rate, art_id,
                             album, added_ns, bitrate_kbps, reader_version, genre,
                             rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak,
                             more_artists, more_album_artists, more_genres)
         VALUES (:path, :mtime_ns, :size, :title, :artist, :album_artist, :album_id,
                 :disc_no, :track_no, :year, :duration_ms, :codec, :sample_rate, :art_id,
                 :album, :added_ns, :bitrate_kbps, :reader_version, :genre,
                 :rg_track_gain, :rg_track_peak, :rg_album_gain, :rg_album_peak,
                 :more_artists, :more_album_artists, :more_genres)
         ON CONFLICT (path) DO UPDATE SET
             mtime_ns = excluded.mtime_ns, size = excluded.size, title = excluded.title,
             artist = excluded.artist, album_artist = excluded.album_artist,
             album_id = excluded.album_id, disc_no = excluded.disc_no,
             track_no = excluded.track_no, year = excluded.year,
             duration_ms = excluded.duration_ms, codec = excluded.codec,
             sample_rate = excluded.sample_rate, art_id = excluded.art_id,
             album = excluded.album, bitrate_kbps = excluded.bitrate_kbps,
             reader_version = excluded.reader_version, genre = excluded.genre,
             rg_track_gain = excluded.rg_track_gain, rg_track_peak = excluded.rg_track_peak,
             rg_album_gain = excluded.rg_album_gain, rg_album_peak = excluded.rg_album_peak,
             more_artists = excluded.more_artists,
             more_album_artists = excluded.more_album_artists,
             more_genres = excluded.more_genres,
             added_ns = COALESCE(tracks.added_ns, excluded.added_ns),
             missing_ns = NULL
         RETURNING id",
        )?
        .query_row(
            named_params! {
                ":path": path,
                ":mtime_ns": mtime_ns,
                ":size": size,
                ":title": meta.title,
                ":artist": meta.artist,
                ":album_artist": meta.album_artist,
                ":album_id": album_id,
                ":disc_no": meta.disc_no,
                ":track_no": meta.track_no,
                ":year": meta.year,
                ":duration_ms": i64::try_from(meta.duration_ms).unwrap_or(i64::MAX),
                ":codec": meta.codec,
                ":sample_rate": meta.sample_rate,
                ":art_id": art_id,
                ":album": meta.album,
                ":added_ns": added_ns,
                ":bitrate_kbps": meta.bitrate_kbps,
                ":reader_version": READER_VERSION,
                ":genre": meta.genre,
                ":rg_track_gain": meta.replaygain.track_gain,
                ":rg_track_peak": meta.replaygain.track_peak,
                ":rg_album_gain": meta.replaygain.album_gain,
                ":rg_album_peak": meta.replaygain.album_peak,
                ":more_artists": meta.more.artists,
                ":more_album_artists": meta.more.album_artists,
                ":more_genres": meta.more.genres,
            },
            |row| row.get("id"),
        )?;
    tx.prepare_cached(
        "INSERT INTO track_tags (track_id, json) VALUES (:track_id, :json)
         ON CONFLICT (track_id) DO UPDATE SET json = excluded.json",
    )?
    .execute(named_params! {
        ":track_id": track_id,
        ":json": serde_json::to_string(&meta.details)?,
    })?;
    Ok(old.is_none())
}

/// Display strings come from the album's first track in album order (the
/// same fallback as identity: album artist, else track artist), so a tag fix
/// such as a capitalization change shows up on rescan.
pub(crate) fn refresh_albums(tx: &Transaction<'_>, touched: &Touched) -> Result<()> {
    let mut delete_art = tx.prepare_cached(
        "DELETE FROM art WHERE id = :id AND NOT EXISTS (SELECT 1 FROM tracks WHERE art_id = :id)",
    )?;
    for id in &touched.art {
        delete_art.execute(named_params! { ":id": id })?;
    }
    if touched.albums.is_empty() {
        return Ok(());
    }
    let first_track = |column: &str| {
        format!(
            "(SELECT {column} FROM tracks t WHERE t.album_id = albums.id AND t.missing_ns IS NULL
              ORDER BY {ALBUM_TRACK_ORDER} LIMIT 1)"
        )
    };
    let mut update = tx.prepare_cached(&format!(
        "UPDATE albums SET
             year_max = (SELECT MAX(year) FROM tracks
                         WHERE album_id = albums.id AND missing_ns IS NULL),
             art_id = (SELECT t.art_id FROM tracks t
                       WHERE t.album_id = albums.id AND t.art_id IS NOT NULL
                         AND t.missing_ns IS NULL
                       ORDER BY {ALBUM_TRACK_ORDER}
                       LIMIT 1),
             genre = (SELECT t.genre FROM tracks t
                      WHERE t.album_id = albums.id AND t.genre IS NOT NULL
                        AND t.missing_ns IS NULL
                      ORDER BY {ALBUM_TRACK_ORDER}
                      LIMIT 1)
         WHERE id = :id"
    ))?;
    // Only rewrites when the strings differ, so `execute` returns 1 exactly
    // when the display changed. Rows from schema v1 have no album tag (NULL)
    // and keep the current title.
    let new_artist = first_track("COALESCE(t.album_artist, t.artist, '')");
    let new_title = first_track("t.album");
    let mut update_display = tx.prepare_cached(&format!(
        "UPDATE albums SET
             album_artist = COALESCE({new_artist}, album_artist),
             title = COALESCE({new_title}, title)
         WHERE id = :id
           AND (album_artist IS NOT COALESCE({new_artist}, album_artist)
                OR title IS NOT COALESCE({new_title}, title))"
    ))?;
    // The FTS rows copy the album strings; the tracks' update trigger rebuilds them.
    let mut reindex =
        tx.prepare_cached("UPDATE tracks SET album_id = album_id WHERE album_id = :id")?;
    let mut delete_empty = tx.prepare_cached(
        "DELETE FROM albums
         WHERE id = :id AND NOT EXISTS (SELECT 1 FROM tracks WHERE album_id = :id)",
    )?;
    for id in &touched.albums {
        let id = named_params! { ":id": id };
        update.execute(id)?;
        if update_display.execute(id)? > 0 {
            reindex.execute(id)?;
        }
        delete_empty.execute(id)?;
    }
    Ok(())
}
