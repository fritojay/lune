//! Comparing what a walk found with the tracks stored under the root: which
//! files to read, and which stored tracks to date, restore, or mark missing.

/// How the files a walk found differ from the stored tracks.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, named_params};

use super::ScanApplied;
use super::report::ScanReport;
use super::walk::{FoundFile, Unreadable};
use crate::Result;
use crate::db::unix_ns;
use crate::tags::READER_VERSION;
use crate::tracks::{self, Touched};

#[derive(Default)]
pub(super) struct Changes {
    /// New, changed, or stale files, whose tags are read.
    pub(super) to_read: Vec<FoundFile>,
    pub(super) marks: Marks,
}

/// Stored tracks that change without their tags being read.
#[derive(Default)]
pub(super) struct Marks {
    /// Unchanged tracks stored without a date added, with the date to give them.
    pub(super) undated: Vec<(String, i64)>,
    /// Missing tracks found again, unchanged.
    pub(super) restored: Vec<String>,
    /// Tracks no longer on disk.
    pub(super) missing: Vec<String>,
}

pub(super) fn compare(
    files: Vec<FoundFile>,
    mut known: HashMap<String, StoredTrack>,
    unreadable: &Unreadable,
    skipped: &HashSet<PathBuf>,
    report: &mut ScanReport,
) -> Changes {
    let mut changes = Changes::default();
    let mut found = files.len();
    for file in files {
        match known.remove(&file.path) {
            Some(stored)
                if !stored.stale
                    && stored.mtime_ns == tracks::mtime_ns(file.modified)
                    && stored.size == tracks::size(file.size) =>
            {
                if stored.missing_ns.is_some() {
                    changes.marks.restored.push(file.path.clone());
                } else {
                    report.unchanged += 1;
                }
                if !stored.dated {
                    changes
                        .marks
                        .undated
                        .extend(file.added.map(|added| (file.path, unix_ns(added))));
                }
            }
            _ => changes.to_read.push(file),
        }
    }
    // Whatever is left in `known` was not seen on disk: it is in a skipped
    // directory, in one that could not be read, or gone.
    for (path, stored) in known {
        let p = Path::new(&path);
        if stored.missing_ns.is_some() || unreadable.covers(p) {
            continue;
        }
        if p.parent().is_some_and(|dir| skipped.contains(dir)) {
            report.unchanged += 1;
            found += 1;
        } else {
            changes.marks.missing.push(path);
        }
    }
    report.files_found = found;
    changes
}

/// Dates the undated tracks and marks the restored and missing ones.
/// Returns the restored ones no longer stored: deleted since the scan read
/// them, while still missing. Their files weren't read, so they are added
/// by the next scan that lists their directories.
pub(super) fn mark_tracks(
    tx: &Transaction<'_>,
    marks: &Marks,
    missing_ns: i64,
    touched: &mut Touched,
    applied: &mut ScanApplied,
) -> Result<Vec<String>> {
    let mut gone = Vec::new();
    for (path, added_ns) in &marks.undated {
        applied.dated += tx
            .prepare_cached(
                "UPDATE tracks SET added_ns = :added_ns WHERE path = :path AND added_ns IS NULL",
            )?
            .execute(named_params! { ":path": path, ":added_ns": added_ns })?;
    }
    for path in &marks.restored {
        let album: Option<i64> = tx
            .prepare_cached(
                "UPDATE tracks SET missing_ns = NULL WHERE path = :path RETURNING album_id",
            )?
            .query_row(named_params! { ":path": path }, |row| row.get("album_id"))
            .optional()?;
        match album {
            Some(album_id) => {
                touched.albums.insert(album_id);
                applied.restored += 1;
            }
            None => gone.push(path.clone()),
        }
    }
    for path in &marks.missing {
        let album: Option<i64> = tx
            .prepare_cached(
                "UPDATE tracks SET missing_ns = :missing_ns WHERE path = :path RETURNING album_id",
            )?
            .query_row(
                named_params! { ":path": path, ":missing_ns": missing_ns },
                |row| row.get("album_id"),
            )
            .optional()?;
        if let Some(album_id) = album {
            touched.albums.insert(album_id);
            applied.missing += 1;
        }
    }
    Ok(gone)
}

/// A stored track under the scan's root.
pub(super) struct StoredTrack {
    pub(super) mtime_ns: i64,
    pub(super) size: i64,
    pub(super) dated: bool,
    pub(super) missing_ns: Option<i64>,
    /// Read by an older [`READER_VERSION`].
    pub(super) stale: bool,
}

/// The stored tracks under `root`. A rescan of one directory (the watcher's
/// common case) reads only its rows, through the index on `path`.
pub(super) fn existing_tracks(
    conn: &Connection,
    root: &Path,
) -> Result<HashMap<String, StoredTrack>> {
    let (from, to) = match root.to_str().map(path_prefix_range) {
        Some(range) => range,
        // No stored path is under a non-UTF-8 root; read them all and let the
        // filter below decide.
        None => (String::new(), String::from(char::MAX)),
    };
    let mut stmt = conn.prepare(
        "SELECT path, mtime_ns, size, added_ns IS NOT NULL AS dated, missing_ns,
                reader_version < :reader_version AS stale
         FROM tracks WHERE path >= :from AND path < :to",
    )?;
    let params = named_params! { ":from": from, ":to": to, ":reader_version": READER_VERSION };
    let rows = stmt.query_map(params, |row| {
        Ok((
            row.get::<_, String>("path")?,
            StoredTrack {
                mtime_ns: row.get("mtime_ns")?,
                size: row.get("size")?,
                dated: row.get("dated")?,
                missing_ns: row.get("missing_ns")?,
                stale: row.get("stale")?,
            },
        ))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (path, stamp) = row?;
        if Path::new(&path).starts_with(root) {
            out.insert(path, stamp);
        }
    }
    Ok(out)
}

/// The range of strings that start with `root` followed by a separator.
/// SQLite compares text bytewise, and the separator is ASCII, so the bound
/// is the same prefix with the separator's next byte.
pub(super) fn path_prefix_range(root: &str) -> (String, String) {
    let sep = std::path::MAIN_SEPARATOR;
    let base = root.strip_suffix(sep).unwrap_or(root);
    // MAIN_SEPARATOR is '/' or '\\', so the next char is ASCII too.
    let next = char::from(sep as u8 + 1);
    (format!("{base}{sep}"), format!("{base}{next}"))
}

#[cfg(test)]
#[path = "../tests/scan/compare_test.rs"]
mod tests;
