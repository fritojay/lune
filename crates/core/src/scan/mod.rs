//! Scanning a library folder. The API is [`scan`], [`scan_to`], and
//! [`apply`]; the steps are helpers: [`walk`](mod@walk) lists the folder,
//! [`compare`](mod@compare) compares the stored tracks with what it found,
//! [`read`](mod@read) reads the tags of new and changed files, and
//! [`checkpoint`] keeps the directory mtimes that let a quick scan skip
//! unchanged directories. What a scan saves is a series of [`ScanWrite`]s,
//! which [`apply`] saves, on the scanning connection or another.

mod checkpoint;
mod compare;
mod read;
mod report;
mod walk;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use rusqlite::Connection;

use self::checkpoint::Checkpoints;
use self::compare::{Changes, Marks, StoredTrack, compare, existing_tracks, mark_tracks};
use self::read::read_and_write;
pub use self::report::{LeftOut, LeftOutCounts, LeftOutReason, ScanMode, ScanProgress, ScanReport};
use self::walk::{Walked, walk};
use crate::db::unix_ns;
use crate::folders;
use crate::tags::{TrackMeta, read_track_meta};
use crate::tracks::{NewTrack, Touched, TrackRow, refresh_albums};
use crate::{CoreError, Result};

/// Work is committed as it goes, so a scan that stops early keeps it: tags
/// already read aren't read again, and directories whose files were all
/// saved are skipped by the next quick scan. A directory's stored mtime is
/// only written together with its files and missing marks, as a later quick
/// scan trusts all three.
pub(crate) fn scan(
    conn: &mut Connection,
    root: &Path,
    mode: ScanMode,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanReport> {
    scan_until(conn, root, mode, read_track_meta, progress, &|| false)
}

/// [`scan`] with the tag reader as a parameter, so tests can inject tags or failures.
#[cfg(test)]
pub(crate) fn scan_using(
    conn: &mut Connection,
    root: &Path,
    mode: ScanMode,
    reader: impl Fn(&Path) -> Result<TrackMeta> + Sync,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanReport> {
    scan_until(conn, root, mode, reader, progress, &|| false)
}

/// [`scan`] with the tag reader as a parameter, that stops soon after `stop`
/// returns true (see [`ScanReport::stopped`]).
fn scan_until(
    conn: &mut Connection,
    root: &Path,
    mode: ScanMode,
    reader: impl Fn(&Path) -> Result<TrackMeta> + Sync,
    progress: &mut dyn FnMut(ScanProgress),
    stop: &dyn Fn() -> bool,
) -> Result<ScanReport> {
    let stored = Stored::read(conn, root)?;
    stored.scan(mode, reader, progress, stop, &mut |write| {
        apply(conn, write)
    })
}

pub(crate) fn scan_to(
    conn: &Connection,
    root: &Path,
    mode: ScanMode,
    progress: &mut dyn FnMut(ScanProgress),
    stop: &dyn Fn() -> bool,
    write: &mut dyn FnMut(ScanWrite) -> Result<ScanApplied>,
) -> Result<ScanReport> {
    Stored::read(conn, root)?.scan(mode, read_track_meta, progress, stop, write)
}

/// What a scan saves, in the order it must be saved.
pub struct ScanWrite(Write);

impl ScanWrite {
    /// Saves `tracks`, adding the new ones and updating those already
    /// stored at their paths.
    pub fn new_tracks(tracks: impl IntoIterator<Item = NewTrack>) -> Self {
        Self(Write::Read {
            tracks: tracks.into_iter().map(TrackRow::from).collect(),
            unplayable: Vec::new(),
            dirs: Vec::new(),
        })
    }

    /// Drops what isn't under one of `roots`, the library folders as
    /// configured and with links resolved, such as a scan's writes for a
    /// folder removed while it ran.
    pub fn retain_within(&mut self, roots: &[PathBuf]) {
        let keep = |path: &str| folders::inside(Path::new(path), roots);
        match &mut self.0 {
            Write::Listed {
                marks,
                forget_dirs,
                dirs,
                ..
            } => {
                marks.undated.retain(|(path, _)| keep(path));
                marks.restored.retain(|path| keep(path));
                marks.missing.retain(|path| keep(path));
                forget_dirs.retain(|path| keep(path));
                dirs.retain(|(path, _)| keep(path));
            }
            Write::Read {
                tracks,
                unplayable,
                dirs,
            } => {
                tracks.retain(|track| keep(&track.path));
                unplayable.retain(|path| keep(path));
                dirs.retain(|(path, _)| keep(path));
            }
        }
    }
}

enum Write {
    /// What the walk found: marks and dates tracks, and replaces the
    /// directory rows under the root.
    Listed {
        marks: Marks,
        missing_ns: i64,
        forget_dirs: Vec<String>,
        dirs: Vec<(String, i64)>,
    },
    /// Tracks to save, files that turned out unplayable, and the
    /// directories they finished.
    Read {
        tracks: Vec<TrackRow>,
        unplayable: Vec<String>,
        dirs: Vec<(String, i64)>,
    },
}

/// What a [`ScanWrite`] changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanApplied {
    added: usize,
    updated: usize,
    dated: usize,
    restored: usize,
    missing: usize,
    removed: usize,
}

/// Saves `write` in one transaction.
pub(crate) fn apply(conn: &mut Connection, write: ScanWrite) -> Result<ScanApplied> {
    let tx = conn.transaction()?;
    let mut touched = Touched::default();
    let mut applied = ScanApplied::default();
    match write.0 {
        Write::Listed {
            marks,
            missing_ns,
            forget_dirs,
            dirs,
        } => {
            let gone = mark_tracks(&tx, &marks, missing_ns, &mut touched, &mut applied)?;
            checkpoint::save_dirs(&tx, &forget_dirs, &dirs)?;
            checkpoint::list_again(&tx, &gone)?;
        }
        Write::Read {
            tracks,
            unplayable,
            dirs,
        } => {
            read::save_read(&tx, &tracks, &unplayable, &mut touched, &mut applied)?;
            checkpoint::save_dirs(&tx, &[], &dirs)?;
        }
    }
    refresh_albums(&tx, &touched)?;
    tx.commit()?;
    Ok(applied)
}

/// The rows under a scan's root as it starts.
struct Stored {
    root: PathBuf,
    tracks: HashMap<String, StoredTrack>,
    dirs: HashMap<String, i64>,
}

impl Stored {
    fn read(conn: &Connection, root: &Path) -> Result<Self> {
        let root = resolve_root(root)?;
        let tracks = existing_tracks(conn, &root)?;
        let dirs = checkpoint::stored_dirs(conn, &root, &tracks)?;
        Ok(Self { root, tracks, dirs })
    }

    fn scan(
        self,
        mode: ScanMode,
        reader: impl Fn(&Path) -> Result<TrackMeta> + Sync,
        progress: &mut dyn FnMut(ScanProgress),
        stop: &dyn Fn() -> bool,
        write: &mut dyn FnMut(ScanWrite) -> Result<ScanApplied>,
    ) -> Result<ScanReport> {
        let started = Instant::now();
        let now = SystemTime::now();
        let Self { root, tracks, dirs } = self;
        let mut report = ScanReport {
            root: root.clone(),
            ..ScanReport::default()
        };

        let walked = walk(&root, &dirs, mode, now, &mut report, progress, stop);
        report.walk_time = started.elapsed();
        // A walk cut short didn't see every file, so it can't tell which are missing.
        if walked.stopped {
            report.stopped = true;
            report.total_time = started.elapsed();
            report.log("scan stopped while listing");
            return Ok(report);
        }
        report.listed = true;

        let Walked {
            files,
            unreadable,
            skipped,
            listed,
            ..
        } = walked;
        let Changes { to_read, marks } = compare(files, tracks, &unreadable, &skipped, &mut report);
        let mut checkpoints = Checkpoints::new(&to_read);
        let (forget_dirs, listed) = checkpoints.listed(&dirs, &skipped, listed);
        report.dirs_skipped = skipped;
        let applied = write(ScanWrite(Write::Listed {
            marks,
            missing_ns: unix_ns(now),
            forget_dirs,
            dirs: listed,
        }))?;
        report.count(applied);

        read_and_write(
            to_read,
            &reader,
            &mut checkpoints,
            &mut report,
            progress,
            stop,
            write,
        )?;

        report.total_time = started.elapsed();
        report.log("scan finished");
        Ok(report)
    }
}

fn resolve_root(root: &Path) -> Result<PathBuf> {
    let root = std::fs::canonicalize(root).map_err(|source| CoreError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    if !root.is_dir() {
        return Err(CoreError::NotADirectory(root));
    }
    Ok(root)
}

#[cfg(test)]
#[path = "../tests/scan/mod_test.rs"]
mod tests;
