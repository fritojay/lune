//! The settings dialog's object: the library folders, scan status,
//! unavailable tracks, and errors. It runs the library thread
//! ([`LibraryService`]) and applies its updates on the Qt thread: the library
//! and missing tracks go to `session`, and the folder list is saved.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use cxx_qt_lib::QUrl;
use lune_core::{Catalog, FolderScan, MissingTrack};
use qtbridge::{QmlObject, qobject};
use serde_json::{Map, Value};

use crate::api::preferences::with_store;
use crate::services::covers;
use crate::services::format;
use crate::services::library::connections;
use crate::services::library::{
    Folder, Job, LibraryService, PUBLISH_DELAY, STALL_DEADLINE, StartupScan, Update,
    left_out_summary, watch_folder,
};
use crate::services::property::set;
use crate::services::session;

#[derive(Default)]
pub struct Library {
    folders: Vec<Value>,
    busy: bool,
    status: String,
    error: String,
    missing_count: i32,
    left_out_count: i32,
    left_out: String,
    native_folder_dialog: bool,
    folder_paths: Vec<PathBuf>,
    service: Option<LibraryService>,
}

#[qobject(Singleton, ConvertToCamelCase)]
impl Library {
    // `{ path, lastScanned, scanTimes }` per folder; `lastScanned` is epoch
    // ms, absent if never scanned; `scanTimes` says how long its last quick
    // and thorough scans took, absent until one was timed.
    qproperty!("folders", Read = folders, Notify = folders_changed);
    qproperty!("busy", Read = busy, Notify = busy_changed);
    qproperty!("status", Read = status, Notify = status_changed);
    qproperty!("error", Read = error, Notify = error_changed);
    qproperty!(
        "missingCount",
        Read = missing_count,
        Notify = missing_count_changed
    );
    // How many files the scans didn't add (listed by `LeftOutModel`).
    qproperty!(
        "leftOutCount",
        Read = left_out_count,
        Notify = left_out_count_changed
    );
    // Those files counted by why, or empty if there are none.
    qproperty!("leftOut", Read = left_out, Notify = left_out_changed);
    qproperty!(
        "nativeFolderDialog",
        Read = native_folder_dialog,
        Notify = native_folder_dialog_changed
    );

    #[qsignal]
    fn folders_changed(&mut self);
    #[qsignal]
    fn busy_changed(&mut self);
    #[qsignal]
    fn status_changed(&mut self);
    #[qsignal]
    fn error_changed(&mut self);
    #[qsignal]
    fn missing_count_changed(&mut self);
    #[qsignal]
    fn left_out_count_changed(&mut self);
    #[qsignal]
    fn left_out_changed(&mut self);
    #[qsignal]
    fn native_folder_dialog_changed(&mut self);

    fn folders(&self) -> &Vec<Value> {
        &self.folders
    }

    fn busy(&self) -> bool {
        self.busy
    }

    fn status(&self) -> &String {
        &self.status
    }

    fn error(&self) -> &String {
        &self.error
    }

    fn missing_count(&self) -> i32 {
        self.missing_count
    }

    fn left_out_count(&self) -> i32 {
        self.left_out_count
    }

    fn left_out(&self) -> &String {
        &self.left_out
    }

    fn native_folder_dialog(&self) -> bool {
        self.native_folder_dialog
    }

    /// Starts the library thread, which loads the library and scans it.
    #[qslot]
    fn init(&mut self) {
        let qt_thread = self.get_thread_handle();
        let (folders, startup_scan, sort_order, load_error) = with_store(|store| {
            (
                store.startup_folders(),
                StartupScan::from_settings(store.settings()),
                store.settings().sort_order,
                store.take_load_error(),
            )
        });
        let opening = connections::opening();
        let service = LibraryService::start(
            crate::config().db_path.clone(),
            folders,
            Some(crate::config().thumbnail_dir.clone()),
            startup_scan,
            sort_order,
            PUBLISH_DELAY,
            STALL_DEADLINE,
            SystemTime::now,
            Arc::new(watch_folder),
            Arc::new(|folder: &Path| std::fs::canonicalize(folder)),
            move |update| {
                if let Update::Loaded(_, _, playlists) = &update {
                    opening.opened(playlists.is_some());
                }
                qt_thread.invoke_mut(move |library| library.apply(update));
            },
        );
        session::set_writes(service.writes());
        self.service = Some(service);
        let qt_thread = self.get_thread_handle();
        session::subscribe_errors(move |message| {
            let message = message.to_owned();
            qt_thread.invoke_mut(move |library| set!(library.error, error_changed, message));
        });
        set!(self.busy, busy_changed, true);
        set!(self.error, error_changed, load_error.unwrap_or_default());
        set!(
            self.native_folder_dialog,
            native_folder_dialog_changed,
            !crate::config().in_flatpak
        );
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Loaded(catalog, queue, playlists) => {
                *session::lock_queue() = queue;
                if let Some(saved) = playlists {
                    session::load_playlists(saved.playlists, saved.unused_id);
                }
                session::set_catalog(catalog);
            }
            Update::Library(catalog) => {
                session::set_catalog(catalog);
                covers::covers().forget();
            }
            Update::Missing(tracks) => {
                let count = i32::try_from(tracks.len()).unwrap_or(i32::MAX);
                session::set_missing(tracks);
                set!(self.missing_count, missing_count_changed, count);
            }
            Update::Deleted(ids) => session::forget_tracks(&ids),
            Update::LeftOut(files) => {
                let count = i32::try_from(files.len()).unwrap_or(i32::MAX);
                let summary = left_out_summary(&files).unwrap_or_default();
                session::set_left_out(files);
                set!(self.left_out_count, left_out_count_changed, count);
                set!(self.left_out, left_out_changed, summary);
            }
            Update::Folders(folders) => {
                let list: Vec<Value> = folders.iter().map(folder_entry).collect();
                let paths: Vec<PathBuf> = folders.into_iter().map(|f| f.path).collect();
                session::set_has_folders(!paths.is_empty());
                let saved = with_store(|store| store.update(|s| s.set_library_folders(&paths)));
                self.folder_paths = paths;
                set!(self.folders, folders_changed, list);
                if let Err(message) = saved {
                    set!(self.error, error_changed, message);
                }
            }
            Update::Status(status) => {
                set!(self.busy, busy_changed, status.is_some());
                set!(self.status, status_changed, status.unwrap_or_default());
            }
            Update::Error(message) => set!(self.error, error_changed, message),
        }
    }

    fn send(&self, job: Job) {
        if let Some(service) = &self.service {
            service.send(job);
        }
    }

    /// `folder` is a local `file:` URL, as a folder picker returns.
    #[qslot]
    fn add_folder(&mut self, folder: String) {
        match QUrl::from(&folder).to_local_file() {
            Some(path) if !path.is_empty() => {
                self.send(Job::AddFolder(PathBuf::from(path.to_string())));
            }
            _ => tracing::warn!(url = folder, "not a local folder"),
        }
    }

    /// `path` is a folder's `path` as `folders` shows it.
    #[qslot]
    fn remove_folder(&mut self, path: String) {
        if let Some(folder) = shown_folder(&self.folder_paths, &path).cloned() {
            self.send(Job::RemoveFolder(folder));
        }
    }

    /// What removing the folder `path` takes out of the queue and the
    /// playlists, as a sentence, or empty if nothing.
    #[qslot]
    fn listed_in_folder(&self, path: String) -> String {
        let Some(folder) = shown_folder(&self.folder_paths, &path) else {
            return String::new();
        };
        listed_text(&removed_with_folder(
            folder,
            &self.folder_paths,
            session::catalog().as_deref(),
            &session::missing(),
        ))
    }

    #[qslot]
    fn rescan(&mut self) {
        self.send(Job::RescanAll);
    }

    /// Lists the library again in the saved sort order.
    #[qslot]
    fn resort(&mut self) {
        let order = with_store(|store| store.settings().sort_order);
        self.send(Job::SortOrder(order));
    }

    #[qslot]
    fn forget_missing(&mut self, id: i64) {
        self.send(Job::ForgetMissing(vec![id]));
    }

    #[qslot]
    fn forget_all_missing(&mut self) {
        self.send(Job::ForgetAllMissing);
    }

    /// What removing the unavailable track `id` takes out of the queue and
    /// the playlists, as a sentence, or empty if nothing.
    #[qslot]
    fn listed_missing(&self, id: i64) -> String {
        listed_text(&[id])
    }

    /// Whether removing the unavailable track `id` takes it out of the queue
    /// or a playlist, so the user is asked first.
    #[qslot]
    fn missing_is_listed(&self, id: i64) -> bool {
        session::listed(&[id]).any()
    }

    /// `listedMissing` for every unavailable track.
    #[qslot]
    fn listed_all_missing(&self) -> String {
        let ids: Vec<i64> = session::missing().iter().map(|t| t.id).collect();
        listed_text(&ids)
    }

    #[qslot]
    fn clear_error(&mut self) {
        set!(self.error, error_changed, String::new());
    }
}

/// The tracks, present or missing, that removing `folder` from `folders`
/// deletes: those under none of the others. Must match what the prune removes.
fn removed_with_folder(
    folder: &Path,
    folders: &[PathBuf],
    catalog: Option<&Catalog>,
    missing: &[MissingTrack],
) -> Vec<i64> {
    let mut kept = folders.to_vec();
    lune_core::remove_folder(&mut kept, folder);
    let present = catalog
        .into_iter()
        .flat_map(|c| (0..c.len()).filter_map(|i| c.track(i)))
        .map(|t| (t.id, t.path.as_path()));
    let gone = missing.iter().map(|t| (t.id, t.path.as_path()));
    lune_core::tracks_outside(present.chain(gone), &kept).unwrap_or_default()
}

fn listed_text(track_ids: &[i64]) -> String {
    session::listed(track_ids).summary().unwrap_or_default()
}

fn shown_path(path: &Path) -> String {
    path.display().to_string()
}

/// The folder shown as `shown`. A path, not a row, because the list can
/// change while a confirmation is open. None if the lossy display of
/// non-UTF-8 names makes two folders look the same.
fn shown_folder<'a>(folders: &'a [PathBuf], shown: &str) -> Option<&'a PathBuf> {
    let mut matches = folders.iter().filter(|path| shown_path(path) == shown);
    let found = matches.next();
    if matches.next().is_some() {
        return None;
    }
    found
}

fn folder_entry(folder: &Folder) -> Value {
    let mut entry = Map::new();
    entry.insert("path".into(), shown_path(&folder.path).into());
    if let Some(scan) = folder.scan {
        entry.insert(
            "lastScanned".into(),
            format::epoch_ms(scan.scanned_ns).into(),
        );
        if let Some(times) = scan_times(&scan) {
            entry.insert("scanTimes".into(), times.into());
        }
    }
    entry.into()
}

/// `None` until a scan was timed. A thorough scan from before scans were
/// timed is left out rather than called missing.
fn scan_times(scan: &FolderScan) -> Option<String> {
    let took = |ms: Option<i64>| {
        ms.and_then(|ms| u64::try_from(ms).ok())
            .map(format::scan_time)
    };
    let quick = took(scan.quick_took_ms);
    let thorough = took(scan.thorough_took_ms);
    if quick.is_none() && thorough.is_none() {
        return None;
    }
    let thorough = match thorough {
        Some(time) => Some(format!("Thorough scan {time}")),
        None => scan
            .thorough_ns
            .is_none()
            .then(|| "No thorough scan yet".to_owned()),
    };
    let parts: Vec<String> = quick
        .map(|time| format!("Quick scan {time}"))
        .into_iter()
        .chain(thorough)
        .collect();
    Some(parts.join(" · "))
}

#[cfg(test)]
#[path = "../tests/api/library_test.rs"]
mod tests;
