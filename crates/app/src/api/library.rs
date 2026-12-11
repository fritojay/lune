//! The settings dialog's object: the library folders, scan status,
//! unavailable tracks, and errors. It runs the library thread
//! ([`LibraryService`]) and applies its updates on the Qt thread: the library
//! and missing tracks go to `session`, and the folder list is saved.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QMap, QMapPair_QString_QVariant, QString, QUrl, QVariant};
use lune_core::{Catalog, FolderScan, MissingTrack};

use crate::api::preferences::with_store;
use crate::qml::library::qobject;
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
pub struct LibraryManagerRust {
    pub(crate) folders: QList<QVariant>,
    pub(crate) busy: bool,
    pub(crate) status: QString,
    pub(crate) error: QString,
    pub(crate) missing_count: i32,
    pub(crate) left_out_count: i32,
    pub(crate) left_out: QString,
    pub(crate) native_folder_dialog: bool,
    folder_paths: Vec<PathBuf>,
    service: Option<LibraryService>,
}

impl cxx_qt::Initialize for qobject::LibraryManager {
    fn initialize(mut self: Pin<&mut Self>) {
        let qt_thread = self.qt_thread();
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
                // An error means the object is gone (the app is quitting).
                let _ = qt_thread.queue(move |manager| manager.apply(update));
            },
        );
        session::set_writes(service.writes());
        self.as_mut().rust_mut().service = Some(service);
        let qt_thread = self.qt_thread();
        session::subscribe_errors(move |message| {
            let message = QString::from(message);
            // An error means the object is gone (the app is quitting).
            let _ =
                qt_thread.queue(move |mut manager| set!(manager, error, error_changed, message));
        });
        self.as_mut().rust_mut().busy = true;
        self.as_mut().rust_mut().error = QString::from(load_error.as_deref().unwrap_or_default());
        self.as_mut().rust_mut().native_folder_dialog = !crate::config().in_flatpak;
    }
}

impl qobject::LibraryManager {
    fn apply(mut self: Pin<&mut Self>, update: Update) {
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
                set!(self, missing_count, missing_count_changed, count);
            }
            Update::Deleted(ids) => session::forget_tracks(&ids),
            Update::LeftOut(files) => {
                let count = i32::try_from(files.len()).unwrap_or(i32::MAX);
                let summary = QString::from(&left_out_summary(&files).unwrap_or_default());
                session::set_left_out(files);
                set!(self, left_out_count, left_out_count_changed, count);
                set!(self, left_out, left_out_changed, summary);
            }
            Update::Folders(folders) => {
                let list: QList<QVariant> = folders.iter().map(folder_entry).collect();
                let paths: Vec<PathBuf> = folders.into_iter().map(|f| f.path).collect();
                session::set_has_folders(!paths.is_empty());
                let saved = with_store(|store| store.update(|s| s.set_library_folders(&paths)));
                self.as_mut().rust_mut().folder_paths = paths;
                set!(self, folders, folders_changed, list);
                if let Err(message) = saved {
                    set!(self, error, error_changed, QString::from(&message));
                }
            }
            Update::Status(status) => {
                set!(self, busy, busy_changed, status.is_some());
                set!(
                    self,
                    status,
                    status_changed,
                    QString::from(&status.unwrap_or_default())
                );
            }
            Update::Error(message) => set!(self, error, error_changed, QString::from(&message)),
        }
    }

    fn send(&self, job: Job) {
        if let Some(service) = &self.service {
            service.send(job);
        }
    }

    pub(crate) fn add_folder(self: Pin<&mut Self>, folder: &QUrl) {
        match folder.to_local_file() {
            Some(path) if !path.is_empty() => {
                self.send(Job::AddFolder(PathBuf::from(path.to_string())));
            }
            _ => tracing::warn!(url = %folder.to_qstring(), "not a local folder"),
        }
    }

    pub(crate) fn remove_folder(self: Pin<&mut Self>, path: &QString) {
        if let Some(folder) = shown_folder(&self.folder_paths, &path.to_string()).cloned() {
            self.send(Job::RemoveFolder(folder));
        }
    }

    pub(crate) fn listed_in_folder(&self, path: &QString) -> QString {
        let Some(folder) = shown_folder(&self.folder_paths, &path.to_string()) else {
            return QString::default();
        };
        listed_text(&removed_with_folder(
            folder,
            &self.folder_paths,
            session::catalog().as_deref(),
            &session::missing(),
        ))
    }

    pub(crate) fn rescan(self: Pin<&mut Self>) {
        self.send(Job::RescanAll);
    }

    pub(crate) fn resort(self: Pin<&mut Self>) {
        let order = with_store(|store| store.settings().sort_order);
        self.send(Job::SortOrder(order));
    }

    pub(crate) fn forget_missing(self: Pin<&mut Self>, id: i64) {
        self.send(Job::ForgetMissing(vec![id]));
    }

    pub(crate) fn forget_all_missing(self: Pin<&mut Self>) {
        self.send(Job::ForgetAllMissing);
    }

    pub(crate) fn listed_missing(&self, id: i64) -> QString {
        listed_text(&[id])
    }

    pub(crate) fn missing_is_listed(&self, id: i64) -> bool {
        session::listed(&[id]).any()
    }

    pub(crate) fn listed_all_missing(&self) -> QString {
        let ids: Vec<i64> = session::missing().iter().map(|t| t.id).collect();
        listed_text(&ids)
    }

    pub(crate) fn clear_error(mut self: Pin<&mut Self>) {
        set!(self, error, error_changed, QString::default());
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

fn listed_text(track_ids: &[i64]) -> QString {
    QString::from(&session::listed(track_ids).summary().unwrap_or_default())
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

fn folder_entry(folder: &Folder) -> QVariant {
    let mut entry = QMap::<QMapPair_QString_QVariant>::default();
    entry.insert(
        QString::from("path"),
        QVariant::from(&QString::from(&shown_path(&folder.path))),
    );
    if let Some(scan) = folder.scan {
        entry.insert(
            QString::from("lastScanned"),
            QVariant::from(&format::epoch_ms(scan.scanned_ns)),
        );
        if let Some(times) = scan_times(&scan) {
            entry.insert(
                QString::from("scanTimes"),
                QVariant::from(&QString::from(&times)),
            );
        }
    }
    QVariant::from(&entry)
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
