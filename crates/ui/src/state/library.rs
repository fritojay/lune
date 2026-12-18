//! The library folders, scan status, unavailable tracks, and errors. It runs
//! the library thread ([`LibraryService`]) and applies its updates on the UI
//! thread: the library and missing tracks go to `session`, and the folder
//! list is saved.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use lune_core::{Catalog, FolderScan, MissingTrack};

use crate::platform::document_portal::{self, Resolved};
use crate::services::covers;
use crate::services::format;
use crate::services::library::connections;
use crate::services::library::{
    Folder, Job, LibraryService, PUBLISH_DELAY, STALL_DEADLINE, StartupScan, Update,
    left_out_summary, watch_folder,
};
use crate::services::session;
use crate::services::settings::with_store;
use crate::services::ui_thread::UiThread;

#[derive(Default)]
pub struct Library {
    folders: Vec<Folder>,
    busy: bool,
    status: String,
    error: Option<String>,
    missing_count: usize,
    left_out_count: usize,
    left_out: String,
    service: Option<LibraryService>,
}

impl Library {
    /// The library folders, as the library thread last listed them.
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    /// Whether the library thread is loading or scanning.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// What it is doing, or empty.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// The last error, until it is dismissed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn missing_count(&self) -> usize {
        self.missing_count
    }

    /// How many files the scans didn't add.
    pub fn left_out_count(&self) -> usize {
        self.left_out_count
    }

    /// Those files counted by why, or empty if there are none.
    pub fn left_out(&self) -> &str {
        &self.left_out
    }

    /// Starts the library thread, which loads the library and scans it. Its
    /// updates and the session's errors go to `ui`'s object, which passes
    /// them on with [`Self::apply`] and [`Self::set_error`].
    pub fn init<T: 'static>(
        &mut self,
        ui: impl UiThread<T>,
        apply: fn(&mut T, Update),
        error: fn(&mut T, String),
    ) {
        let ui = Arc::new(ui);
        let (folders, startup_scan, sort_order, load_error) = with_store(|store| {
            (
                store.startup_folders(),
                StartupScan::from_settings(store.settings()),
                store.settings().sort_order,
                store.take_load_error(),
            )
        });
        let opening = connections::opening();
        let updates = Arc::clone(&ui);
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
                updates.invoke(move |object| apply(object, update));
            },
        );
        session::set_writes(service.writes());
        self.service = Some(service);
        session::subscribe_errors(move |message| {
            let message = message.to_owned();
            ui.invoke(move |object| error(object, message));
        });
        self.busy = true;
        self.error = load_error;
    }

    pub fn apply(&mut self, update: Update) {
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
                self.missing_count = tracks.len();
                session::set_missing(tracks);
            }
            Update::Deleted(ids) => session::forget_tracks(&ids),
            Update::LeftOut(files) => {
                self.left_out_count = files.len();
                self.left_out = left_out_summary(&files).unwrap_or_default();
                session::set_left_out(files);
            }
            Update::Folders(folders) => {
                let paths: Vec<PathBuf> = folders.iter().map(|f| f.path.clone()).collect();
                session::set_has_folders(!paths.is_empty());
                let saved = with_store(|store| store.update(|s| s.set_library_folders(&paths)));
                self.folders = folders;
                if let Err(message) = saved {
                    self.error = Some(message);
                }
            }
            Update::Status(status) => {
                self.busy = status.is_some();
                self.status = status.unwrap_or_default();
            }
            Update::Error(message) => self.error = Some(message),
        }
    }

    pub fn set_error(&mut self, message: String) {
        self.error = Some(message);
    }

    fn send(&self, job: Job) {
        if let Some(service) = &self.service {
            service.send(job);
        }
    }

    fn folder_paths(&self) -> Vec<PathBuf> {
        self.folders.iter().map(|f| f.path.clone()).collect()
    }

    /// Adds `folder`, by its real path if the Flatpak's folder picker gave
    /// a document portal path for it.
    pub fn add_folder(&self, folder: PathBuf) {
        let folder = match document_portal::resolve(folder) {
            Resolved::Real(folder) => folder,
            Resolved::Unwatched(folder) => {
                session::report_error(&format!(
                    "Lune can read {} only through the Flatpak's document portal, so changes \
                     to it show only after the next scan. To have them show as they happen, \
                     give Lune access to the folder with `flatpak override` and add it again.",
                    folder.display()
                ));
                folder
            }
        };
        self.send(Job::AddFolder(folder));
    }

    pub fn remove_folder(&self, folder: &Path) {
        self.send(Job::RemoveFolder(folder.to_owned()));
    }

    /// What removing `folder` takes out of the queue and the playlists, as a
    /// sentence, or empty if nothing.
    pub fn listed_in_folder(&self, folder: &Path) -> String {
        let folders = self.folder_paths();
        listed_text(&removed_with_folder(
            folder,
            &folders,
            session::catalog().as_deref(),
            &session::missing(),
        ))
    }

    pub fn rescan(&self) {
        self.send(Job::RescanAll);
    }

    /// Lists the library again in the saved sort order.
    pub fn resort(&self) {
        let order = with_store(|store| store.settings().sort_order);
        self.send(Job::SortOrder(order));
    }

    pub fn forget_missing(&self, id: i64) {
        self.send(Job::ForgetMissing(vec![id]));
    }

    pub fn forget_all_missing(&self) {
        self.send(Job::ForgetAllMissing);
    }

    /// What removing the unavailable track `id` takes out of the queue and
    /// the playlists, as a sentence, or empty if nothing.
    pub fn listed_missing(&self, id: i64) -> String {
        listed_text(&[id])
    }

    /// Whether removing the unavailable track `id` takes it out of the queue
    /// or a playlist, so the user is asked first.
    pub fn missing_is_listed(&self, id: i64) -> bool {
        session::listed(&[id]).any()
    }

    /// [`Self::listed_missing`] for every unavailable track.
    pub fn listed_all_missing(&self) -> String {
        let ids: Vec<i64> = session::missing().iter().map(|t| t.id).collect();
        listed_text(&ids)
    }

    pub fn clear_error(&mut self) {
        self.error = None;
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

pub fn shown_path(path: &Path) -> String {
    path.display().to_string()
}

/// `None` until a scan was timed. A thorough scan from before scans were
/// timed is left out rather than called missing.
pub fn scan_times(scan: &FolderScan) -> Option<String> {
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
#[path = "../tests/state/library_test.rs"]
mod tests;
