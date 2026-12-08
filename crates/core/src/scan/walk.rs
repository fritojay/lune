//! Listing a library folder on disk, without following links inside it.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::report::{LeftOutReason, ScanMode, ScanProgress, ScanReport};
use crate::db::unix_ns;
use crate::tags::is_audio_path;

/// A directory modified this recently can change again within the same
/// mtime tick (coarse on FAT and some network filesystems) without its mtime
/// moving, so the next scan doesn't skip it. "Recently" is judged against the
/// newest mtime the walk saw as well as our clock: a network share's clock
/// can lag ours, but it had reached that mtime.
const RACY: Duration = Duration::from_secs(2);

/// A file a walk found, before its tags are read.
pub(super) struct FoundFile {
    pub(super) path: String,
    pub(super) modified: Option<SystemTime>,
    pub(super) size: u64,
    pub(super) added: Option<SystemTime>,
}

#[derive(Default)]
pub(super) struct Walked {
    pub(super) files: Vec<FoundFile>,
    pub(super) unreadable: Unreadable,
    /// Directories a quick scan skipped: the DB's tracks directly in them stand.
    pub(super) skipped: HashSet<PathBuf>,
    /// The directories reached and not skipped, with the mtime to store for
    /// each (0: don't skip it next time).
    pub(super) listed: Vec<(String, i64)>,
    /// The newest mtime of anything stat'ed.
    newest: Option<SystemTime>,
    /// Asked to stop before every directory was reached.
    pub(super) stopped: bool,
}

/// Paths the walk failed to read, so their DB rows must be left alone.
#[derive(Default)]
pub(super) struct Unreadable {
    paths: Vec<PathBuf>,
}

impl Unreadable {
    pub(super) fn covers(&self, path: &Path) -> bool {
        self.paths.iter().any(|p| path.starts_with(p))
    }
}

/// Walks `root` without following symlinks inside it (a link can point
/// anywhere on the system). `root` itself has already been resolved. A quick
/// scan doesn't list a directory whose mtime matches `stored`; it goes on to
/// the subdirectories stored for it, which can't have changed either.
pub(super) fn walk(
    root: &Path,
    stored: &HashMap<String, i64>,
    mode: ScanMode,
    now: SystemTime,
    report: &mut ScanReport,
    progress: &mut dyn FnMut(ScanProgress),
    stop: &dyn Fn() -> bool,
) -> Walked {
    let mut children: HashMap<&Path, Vec<&Path>> = HashMap::new();
    for dir in stored.keys() {
        let dir = Path::new(dir);
        if let Some(parent) = dir.parent() {
            children.entry(parent).or_default().push(dir);
        }
    }
    let mut walked = Walked::default();
    // Each directory's mtime, if it was listed completely. Whether it is
    // stored depends on the newest mtime, known once the walk is done.
    let mut reached: Vec<(String, Option<SystemTime>)> = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut dirs = 0;
    while let Some(dir) = pending.pop() {
        if stop() {
            walked.stopped = true;
            break;
        }
        let meta = match std::fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            // A stored subdirectory that is gone: its tracks are missing.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                walk_error(report, &mut walked.unreadable, &dir, &err);
                // Keep a row so a quick scan of its parent still visits it.
                reached.extend(dir.to_str().map(|k| (k.to_owned(), None)));
                continue;
            }
        };
        if !meta.is_dir() {
            continue;
        }
        dirs += 1;
        let modified = meta.modified().ok();
        walked.newest = walked.newest.max(modified);
        let mtime = modified.map_or(0, unix_ns);
        let key = dir.to_str().map(str::to_owned);
        let unchanged = mtime != 0 && key.as_ref().and_then(|k| stored.get(k)) == Some(&mtime);
        if mode == ScanMode::Quick && unchanged {
            let subdirs = children.get(dir.as_path()).into_iter().flatten();
            pending.extend(subdirs.map(|d| d.to_path_buf()));
            walked.skipped.insert(dir);
            progress(ScanProgress::Listing {
                dirs,
                files: walked.files.len(),
            });
            continue;
        }
        let complete = list_dir(&dir, &mut walked, &mut pending, report, stop);
        if walked.stopped {
            break;
        }
        if let Some(key) = key {
            reached.push((key, modified.filter(|_| complete)));
        }
        progress(ScanProgress::Listing {
            dirs,
            files: walked.files.len(),
        });
    }
    let reference = walked.newest.map_or(now, |newest| newest.min(now));
    let settled = |m: &SystemTime| reference.duration_since(*m).is_ok_and(|age| age >= RACY);
    walked.listed = reached
        .into_iter()
        .map(|(key, modified)| (key, modified.filter(settled).map_or(0, unix_ns)))
        .collect();
    walked
}

/// Lists `dir`: audio files go to `walked.files`, subdirectories onto
/// `pending`. Returns whether everything in it could be read. Asks `stop`
/// before each entry, as each can take a call into a slow share.
fn list_dir(
    dir: &Path,
    walked: &mut Walked,
    pending: &mut Vec<PathBuf>,
    report: &mut ScanReport,
    stop: &dyn Fn() -> bool,
) -> bool {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            walk_error(report, &mut walked.unreadable, dir, &err);
            return false;
        }
    };
    let mut complete = true;
    for entry in entries {
        if stop() {
            walked.stopped = true;
            return false;
        }
        let entry = match entry {
            Ok(entry) => entry,
            // Stops at the first error: on Unix the listing ends there
            // anyway, and on Windows the next call can fail the same way
            // again and again. The directory is left out once.
            Err(err) => {
                walk_error(report, &mut walked.unreadable, dir, &err);
                complete = false;
                break;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(err) => {
                walk_error(report, &mut walked.unreadable, &path, &err);
                complete = false;
                continue;
            }
        };
        if file_type.is_dir() {
            pending.push(path);
            continue;
        }
        if !file_type.is_file() || !is_audio_path(&path) {
            if file_type.is_symlink() && is_audio_path(&path) {
                tracing::info!(path = %path.display(), "skipping linked file");
                report.left_out(path, LeftOutReason::Link);
            }
            continue;
        }
        // Doesn't follow links, but `path` is not one.
        let (mtime, added, size) = match entry.metadata() {
            Ok(meta) => (meta.modified(), added_time(&meta), meta.len()),
            Err(err) => {
                walk_error(report, &mut walked.unreadable, &path, &err);
                complete = false;
                continue;
            }
        };
        walked.newest = walked.newest.max(mtime.as_ref().ok().copied());
        let path = match path.into_os_string().into_string() {
            Ok(path) => path,
            Err(path) => {
                let path = PathBuf::from(path);
                tracing::warn!(path = %path.display(), "skipping non-UTF-8 path");
                report.left_out(path, LeftOutReason::NonUtf8Name);
                continue;
            }
        };
        walked.files.push(FoundFile {
            path,
            modified: mtime.ok(),
            size,
            added,
        });
    }
    complete
}

fn walk_error(report: &mut ScanReport, unreadable: &mut Unreadable, path: &Path, err: &io::Error) {
    tracing::warn!(%err, path = %path.display(), "could not read");
    report.left_out(
        path.to_path_buf(),
        LeftOutReason::Unreadable(err.to_string()),
    );
    unreadable.paths.push(path.to_path_buf());
}

/// When the file arrived: the earlier of its created and modified times, as
/// a copy that keeps the modified time gets a new created time, and some
/// filesystems have no created time at all.
fn added_time(meta: &std::fs::Metadata) -> Option<SystemTime> {
    [meta.created(), meta.modified()]
        .into_iter()
        .filter_map(io::Result::ok)
        .min()
}
