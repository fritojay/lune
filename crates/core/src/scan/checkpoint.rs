//! The stored directory mtimes a quick scan compares with the disk to skip
//! unchanged directories. A directory's mtime is only stored once all its
//! files are saved, so a scan that stops early lists the rest again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, named_params};

use super::compare::{StoredTrack, path_prefix_range};
use super::walk::FoundFile;
use crate::Result;

/// The stored directory mtimes for `root` and everything under it. The
/// directories of tracks in `known` read by an older reader come back as 0,
/// so a quick scan lists them and the tracks are read again.
pub(super) fn stored_dirs(
    conn: &Connection,
    root: &Path,
    known: &HashMap<String, StoredTrack>,
) -> Result<HashMap<String, i64>> {
    let Some(root) = root.to_str() else {
        return Ok(HashMap::new());
    };
    let (from, to) = path_prefix_range(root);
    let mut stmt = conn.prepare(
        "SELECT path, mtime_ns FROM dirs
         WHERE path = :root OR (path >= :from AND path < :to)",
    )?;
    let rows = stmt.query_map(
        named_params! { ":root": root, ":from": from, ":to": to },
        |row| Ok((row.get("path")?, row.get("mtime_ns")?)),
    )?;
    let mut dirs: HashMap<String, i64> = rows.collect::<rusqlite::Result<_>>()?;
    for (path, stored) in known {
        if stored.stale
            && stored.missing_ns.is_none()
            && let Some(mtime) = parent_str(path).and_then(|dir| dirs.get_mut(dir))
        {
            *mtime = 0;
        }
    }
    Ok(dirs)
}

pub(super) fn save_dirs(
    tx: &Transaction<'_>,
    forget: &[String],
    dirs: &[(String, i64)],
) -> Result<()> {
    let mut delete = tx.prepare_cached("DELETE FROM dirs WHERE path = :path")?;
    for dir in forget {
        delete.execute(named_params! { ":path": dir })?;
    }
    let mut save = tx
        .prepare_cached("INSERT OR REPLACE INTO dirs (path, mtime_ns) VALUES (:path, :mtime_ns)")?;
    for (dir, mtime_ns) in dirs {
        save.execute(named_params! { ":path": dir, ":mtime_ns": mtime_ns })?;
    }
    Ok(())
}

/// Stores the directories of `files` as 0, so the next quick scan lists
/// them again.
pub(super) fn list_again(tx: &Transaction<'_>, files: &[String]) -> Result<()> {
    let dirs: Vec<(String, i64)> = files
        .iter()
        .filter_map(|file| parent_str(file))
        .map(|dir| (dir.to_owned(), 0))
        .collect();
    save_dirs(tx, &[], &dirs)
}

fn parent_str(path: &str) -> Option<&str> {
    Path::new(path).parent().and_then(Path::to_str)
}

/// Listed directories still waiting for some of their files to be read.
#[derive(Default)]
pub(super) struct Checkpoints {
    /// Files left to read in each directory.
    pending: HashMap<String, usize>,
    /// The mtime to store for each, once its files are saved.
    listed: HashMap<String, i64>,
    /// Directories with a file whose tags failed: not skipped next time, so
    /// the file is retried.
    failed: HashSet<String>,
}

impl Checkpoints {
    /// Directories wait for their files in `to_read` to be read before they
    /// are saved.
    pub(super) fn new(to_read: &[FoundFile]) -> Self {
        let mut checkpoints = Self::default();
        for file in to_read {
            if let Some(dir) = parent_str(&file.path) {
                *checkpoints.pending.entry(dir.to_owned()).or_default() += 1;
            }
        }
        checkpoints
    }

    /// The stored rows of the directories under the walked root (`stored`)
    /// to forget, all but the `skipped` ones, and the rows to store for the
    /// ones the walk `listed`.
    pub(super) fn listed(
        &mut self,
        stored: &HashMap<String, i64>,
        skipped: &HashSet<PathBuf>,
        listed: Vec<(String, i64)>,
    ) -> (Vec<String>, Vec<(String, i64)>) {
        // Forgetting a directory only costs listing it again, so stale rows go
        // now; the listed ones come back as they are finished.
        let forget = stored
            .keys()
            .filter(|dir| !skipped.contains(Path::new(dir)))
            .cloned()
            .collect();
        // Every directory reached gets a row now, as a quick scan finds the
        // subdirectories of a skipped one by their rows. Unfinished ones are
        // stored as 0 (list again) until their files are saved.
        let rows = listed
            .into_iter()
            .map(|(dir, mtime)| {
                if self.pending.contains_key(&dir) {
                    self.listed.insert(dir.clone(), mtime);
                    (dir, 0)
                } else {
                    (dir, mtime)
                }
            })
            .collect();
        (forget, rows)
    }

    /// Keeps the directory of `path`, whose tags failed, from being skipped
    /// by the next quick scan.
    pub(super) fn fail(&mut self, path: &str) {
        self.failed.extend(parent_str(path).map(str::to_owned));
    }

    /// Counts `path` as saved. Returns its directory's row to store if that
    /// was the directory's last file.
    pub(super) fn read(&mut self, path: &str) -> Option<(String, i64)> {
        let dir = parent_str(path)?;
        let left = self.pending.get_mut(dir)?;
        *left -= 1;
        if *left > 0 {
            return None;
        }
        self.pending.remove(dir);
        let mtime = self.listed.remove(dir)?;
        let mtime = if self.failed.remove(dir) { 0 } else { mtime };
        Some((dir.to_owned(), mtime))
    }
}
