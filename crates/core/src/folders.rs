//! Library folder bookkeeping outside a scan: removing the tracks of
//! folders taken out of the library, forgetting missing tracks, and when
//! each folder was last scanned.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OptionalExtension, named_params};

use crate::Result;
use crate::db::unix_ns;
use crate::lists;
use crate::scan::ScanMode;
use crate::tracks::{Touched, refresh_albums};

/// When a library folder was last scanned, in Unix nanoseconds, and how
/// long its last scan of each mode took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderScan {
    pub scanned_ns: i64,
    /// `None` if it never had a thorough scan.
    pub thorough_ns: Option<i64>,
    /// `None` if it was never timed.
    pub quick_took_ms: Option<i64>,
    pub thorough_took_ms: Option<i64>,
}

/// Without `roots` (a folder couldn't be resolved, e.g. an unmounted drive)
/// its tracks can't be told apart from the others', so nothing is removed.
pub(crate) fn prune(
    conn: &mut Connection,
    folders: &[PathBuf],
    roots: Option<&[PathBuf]>,
) -> Result<Option<Vec<i64>>> {
    // Keyed by the path as configured, so unlike tracks these can be told
    // apart even while a folder is unavailable.
    forget_folder_scans(conn, folders)?;
    let Some(roots) = roots else {
        return Ok(None);
    };
    let inside = |path: &str| inside(Path::new(path), roots);
    let tx = conn.transaction()?;
    let outside: Vec<(i64, i64, Option<i64>)> = {
        let mut stmt = tx.prepare("SELECT id, album_id, art_id, path FROM tracks")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>("id")?,
                row.get::<_, i64>("album_id")?,
                row.get::<_, Option<i64>>("art_id")?,
                row.get::<_, String>("path")?,
            ))
        })?;
        let mut outside = Vec::new();
        for row in rows {
            let (id, album_id, art_id, path) = row?;
            if !inside(&path) {
                outside.push((id, album_id, art_id));
            }
        }
        outside
    };
    let mut touched = Touched::default();
    {
        let mut delete = tx.prepare_cached("DELETE FROM tracks WHERE id = :id")?;
        for (id, album_id, art_id) in &outside {
            delete.execute(named_params! { ":id": id })?;
            touched.albums.insert(*album_id);
            touched.art.extend(*art_id);
        }
    }
    {
        let mut stmt = tx.prepare("SELECT path FROM dirs")?;
        let dirs: Vec<String> = stmt
            .query_map([], |row| row.get("path"))?
            .collect::<rusqlite::Result<_>>()?;
        let mut delete = tx.prepare_cached("DELETE FROM dirs WHERE path = :path")?;
        for dir in dirs.iter().filter(|dir| !inside(dir)) {
            delete.execute(named_params! { ":path": dir })?;
        }
    }
    let removed: Vec<i64> = outside.iter().map(|&(id, _, _)| id).collect();
    lists::forget_tracks(&tx, &removed)?;
    refresh_albums(&tx, &touched)?;
    tx.commit()?;
    if !removed.is_empty() {
        tracing::info!(
            removed = removed.len(),
            "pruned tracks outside the library folders"
        );
    }
    Ok(Some(removed))
}

/// The ids among `tracks` (each id and path) that [`prune`] to `folders`
/// would remove, or `None` when it would remove nothing because a folder
/// can't be resolved.
pub fn tracks_outside<'a>(
    tracks: impl IntoIterator<Item = (i64, &'a Path)>,
    folders: &[PathBuf],
) -> Option<Vec<i64>> {
    let roots = roots(folders)?;
    Some(
        tracks
            .into_iter()
            .filter(|(_, path)| !inside(path, &roots))
            .map(|(id, _)| id)
            .collect(),
    )
}

/// Each folder as configured and with links resolved: tracks are stored
/// under the resolved root the scan walked. `None` if any can't be resolved.
fn roots(folders: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let mut roots = Vec::with_capacity(folders.len() * 2);
    for folder in folders {
        match std::fs::canonicalize(folder) {
            Ok(canonical) => roots.push(canonical),
            Err(err) => {
                tracing::warn!(%err, folder = %folder.display(), "folder unavailable");
                return None;
            }
        }
        roots.push(folder.clone());
    }
    Some(roots)
}

pub(crate) fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

pub(crate) fn record_folder_scan(
    conn: &Connection,
    folder: &Path,
    at: SystemTime,
    mode: ScanMode,
    took: Duration,
) -> Result<()> {
    let Some(folder) = folder.to_str() else {
        return Ok(());
    };
    let at = unix_ns(at);
    let took_ms = i64::try_from(took.as_millis()).unwrap_or(i64::MAX);
    let (thorough, quick_took, thorough_took) = match mode {
        ScanMode::Quick => (None, Some(took_ms), None),
        ScanMode::Thorough => (Some(at), None, Some(took_ms)),
    };
    conn.prepare_cached(
        "INSERT INTO folder_scans (path, scanned_ns, thorough_ns, quick_took_ms, thorough_took_ms)
         VALUES (:path, :scanned_ns, :thorough_ns, :quick_took_ms, :thorough_took_ms)
         ON CONFLICT (path) DO UPDATE SET
             scanned_ns = excluded.scanned_ns,
             thorough_ns = COALESCE(excluded.thorough_ns, thorough_ns),
             quick_took_ms = COALESCE(excluded.quick_took_ms, quick_took_ms),
             thorough_took_ms = COALESCE(excluded.thorough_took_ms, thorough_took_ms)",
    )?
    .execute(named_params! {
        ":path": folder,
        ":scanned_ns": at,
        ":thorough_ns": thorough,
        ":quick_took_ms": quick_took,
        ":thorough_took_ms": thorough_took,
    })?;
    Ok(())
}

fn forget_folder_scans(conn: &Connection, folders: &[PathBuf]) -> Result<()> {
    let keep: HashSet<&str> = folders.iter().filter_map(|f| f.to_str()).collect();
    let mut stmt = conn.prepare("SELECT path FROM folder_scans")?;
    let recorded: Vec<String> = stmt
        .query_map([], |row| row.get("path"))?
        .collect::<rusqlite::Result<_>>()?;
    let mut delete = conn.prepare_cached("DELETE FROM folder_scans WHERE path = :path")?;
    for folder in recorded.iter().filter(|f| !keep.contains(f.as_str())) {
        delete.execute(named_params! { ":path": folder })?;
    }
    Ok(())
}

pub(crate) fn folder_scans(
    conn: &Connection,
    folders: &[PathBuf],
) -> Result<Vec<Option<FolderScan>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT scanned_ns, thorough_ns, quick_took_ms, thorough_took_ms
         FROM folder_scans WHERE path = :path",
    )?;
    let mut scans = Vec::with_capacity(folders.len());
    for folder in folders {
        scans.push(match folder.to_str() {
            Some(path) => stmt
                .query_row(named_params! { ":path": path }, |row| {
                    Ok(FolderScan {
                        scanned_ns: row.get("scanned_ns")?,
                        thorough_ns: row.get("thorough_ns")?,
                        quick_took_ms: row.get("quick_took_ms")?,
                        thorough_took_ms: row.get("thorough_took_ms")?,
                    })
                })
                .optional()?,
            None => None,
        });
    }
    Ok(scans)
}

pub(crate) fn forget_missing(conn: &mut Connection, ids: Option<&[i64]>) -> Result<Vec<i64>> {
    let tx = conn.transaction()?;
    let mut deleted: Vec<(i64, i64, Option<i64>)> = Vec::new();
    {
        let columns = |row: &rusqlite::Row<'_>| {
            Ok((row.get("id")?, row.get("album_id")?, row.get("art_id")?))
        };
        match ids {
            None => {
                let mut stmt = tx.prepare(
                    "DELETE FROM tracks WHERE missing_ns IS NOT NULL
                     RETURNING id, album_id, art_id",
                )?;
                for row in stmt.query_map([], columns)? {
                    deleted.push(row?);
                }
            }
            Some(ids) => {
                let mut stmt = tx.prepare(
                    "DELETE FROM tracks WHERE id = :id AND missing_ns IS NOT NULL
                     RETURNING id, album_id, art_id",
                )?;
                for id in ids {
                    deleted.extend(
                        stmt.query_row(named_params! { ":id": id }, columns)
                            .optional()?,
                    );
                }
            }
        }
    }
    let mut touched = Touched::default();
    for (_, album_id, art_id) in &deleted {
        touched.albums.insert(*album_id);
        touched.art.extend(*art_id);
    }
    let deleted: Vec<i64> = deleted.into_iter().map(|(id, _, _)| id).collect();
    lists::forget_tracks(&tx, &deleted)?;
    refresh_albums(&tx, &touched)?;
    tx.commit()?;
    Ok(deleted)
}

#[cfg(test)]
#[path = "tests/folders_test.rs"]
mod tests;
