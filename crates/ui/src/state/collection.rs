//! The music and what is known of it: the catalog, the playlists, the
//! unavailable tracks, and the library folders with their scans. It runs the
//! library thread ([`LibraryService`]), whose updates
//! [`Lune`](crate::lune::Lune) applies.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use lune_core::{Catalog, FolderScan, LeftOut, ListId, MissingTrack, Playlist, Queue, SortOrder};

use crate::platform::document_portal::{self, Resolved};
use crate::services::changes::Change;
use crate::services::library::{
    Environment, Folder, LibraryService, Options, Request, SavedPlaylists, Update, left_out_summary,
};
use crate::services::saves::Save;
use crate::services::{Services, format};
use crate::state::playlists::Listed;

pub struct Collection {
    pub(super) services: Services,
    catalog: Option<Rc<Catalog>>,
    missing: Vec<MissingTrack>,
    left_out: Arc<Vec<LeftOut>>,
    left_out_summary: String,
    pub(super) playlists: Vec<Playlist>,
    /// For the next new playlist; `None` until the playlists have loaded.
    pub(super) unused_playlist_id: Option<ListId>,
    folders: Vec<Folder>,
    busy: bool,
    status: String,
    library: Option<LibraryService>,
}

impl Collection {
    /// Empty until [`Self::start`].
    pub fn new(services: Services) -> Self {
        Self {
            services,
            catalog: None,
            missing: Vec::new(),
            left_out: Arc::default(),
            left_out_summary: String::new(),
            playlists: Vec::new(),
            unused_playlist_id: None,
            folders: Vec::new(),
            busy: false,
            status: String::new(),
            library: None,
        }
    }

    /// `None` until the library has loaded.
    pub fn catalog(&self) -> Option<Rc<Catalog>> {
        self.catalog.clone()
    }

    /// The tracks whose files are missing.
    pub fn missing(&self) -> &[MissingTrack] {
        &self.missing
    }

    pub fn playlists(&self) -> &[Playlist] {
        &self.playlists
    }

    pub fn playlist(&self, id: ListId) -> Option<&Playlist> {
        self.playlists.iter().find(|playlist| playlist.id == id)
    }

    /// Until then, the playlists can't be edited.
    pub fn playlists_loaded(&self) -> bool {
        self.unused_playlist_id.is_some()
    }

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

    /// What the scans saw but didn't add.
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    /// Those files counted by why, or empty if there are none.
    pub fn left_out_summary(&self) -> &str {
        &self.left_out_summary
    }

    /// Starts the library thread, which loads the library, scans it, and
    /// calls `notify` with each update.
    pub fn start(&mut self, options: Options, notify: impl Fn(Update) + Send + Sync + 'static) {
        let opening = self.services.connections.opening();
        let library = LibraryService::start(options, Environment::default(), move |update| {
            if let Update::Loaded(_, _, playlists) = &update {
                opening.opened(playlists.is_some());
            }
            notify(update);
        });
        self.services.saves.start(library.writes());
        self.library = Some(library);
        self.busy = true;
        self.services.changes.add(Change::Library);
    }

    pub(crate) fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = Some(Rc::new(catalog));
        self.services.changes.add(Change::Catalog);
    }

    pub(crate) fn load_playlists(&mut self, saved: SavedPlaylists) {
        self.playlists = saved.playlists;
        self.unused_playlist_id = Some(saved.unused_id);
        self.services.changes.add(Change::Playlists);
    }

    pub(crate) fn set_missing(&mut self, missing: Vec<MissingTrack>) {
        self.missing = missing;
        self.services.changes.add(Change::Missing);
    }

    pub(crate) fn set_left_out(&mut self, files: Arc<Vec<LeftOut>>) {
        self.left_out_summary = left_out_summary(&files).unwrap_or_default();
        self.left_out = files;
        self.services.changes.add(Change::LeftOut);
    }

    pub(crate) fn set_folders(&mut self, folders: Vec<Folder>) {
        self.folders = folders;
        self.services.changes.add(Change::Library);
    }

    /// What the library thread is doing, or `None` when idle.
    pub(crate) fn set_status(&mut self, status: Option<String>) {
        self.busy = status.is_some();
        self.status = status.unwrap_or_default();
        self.services.changes.add(Change::Library);
    }

    /// Playback of track `track_id` started: Recently Played changes now, and
    /// the DB is updated in the background.
    pub(crate) fn record_play(&self, track_id: i64) {
        let at = SystemTime::now();
        if let Some(catalog) = &self.catalog {
            catalog.record_play(track_id, at);
        }
        self.services.saves.save(Save::Play(track_id, at));
    }

    fn send(&self, request: Request) {
        if let Some(library) = &self.library {
            library.send(request);
        }
    }

    pub fn folder_paths(&self) -> Vec<PathBuf> {
        self.folders.iter().map(|f| f.path.clone()).collect()
    }

    /// Adds `folder`, by its real path if the Flatpak's folder picker gave
    /// a document portal path for it.
    pub fn add_folder(&self, folder: PathBuf) {
        let folder = match document_portal::resolve(folder) {
            Resolved::Real(folder) => folder,
            Resolved::Unwatched(folder) => {
                self.services.errors.report(&format!(
                    "Lune can read {} only through the Flatpak's document portal, so changes \
                     to it show only after the next scan. To have them show as they happen, \
                     give Lune access to the folder with `flatpak override` and add it again.",
                    folder.display()
                ));
                folder
            }
        };
        self.send(Request::AddFolder(folder));
    }

    pub fn remove_folder(&self, folder: &Path) {
        self.send(Request::RemoveFolder(folder.to_owned()));
    }

    /// What removing `folder` takes out of the queue and the playlists, as a
    /// sentence, or empty if nothing.
    pub fn listed_in_folder(&self, folder: &Path, queue: &Queue) -> String {
        let folders = self.folder_paths();
        let removed = removed_with_folder(folder, &folders, self.catalog.as_deref(), &self.missing);
        self.listed_text(&removed, queue)
    }

    pub fn rescan(&self) {
        self.send(Request::RescanAll);
    }

    /// Lists the library again in `order`.
    pub(crate) fn sort(&self, order: SortOrder) {
        self.send(Request::SortOrder(order));
    }

    pub fn forget_missing(&self, id: i64) {
        self.send(Request::ForgetMissing(vec![id]));
    }

    pub fn forget_all_missing(&self) {
        self.send(Request::ForgetAllMissing);
    }

    /// What removing the unavailable track `id` takes out of the queue and
    /// the playlists, as a sentence, or empty if nothing.
    pub fn listed_missing(&self, id: i64, queue: &Queue) -> String {
        self.listed_text(&[id], queue)
    }

    /// Whether removing the unavailable track `id` takes it out of the queue
    /// or a playlist, so the user is asked first.
    pub fn missing_is_listed(&self, id: i64, queue: &Queue) -> bool {
        Listed::of(&[id], &self.playlists, queue).any()
    }

    /// [`Self::listed_missing`] for every unavailable track.
    pub fn listed_all_missing(&self, queue: &Queue) -> String {
        let ids: Vec<i64> = self.missing.iter().map(|t| t.id).collect();
        self.listed_text(&ids, queue)
    }

    fn listed_text(&self, track_ids: &[i64], queue: &Queue) -> String {
        Listed::of(track_ids, &self.playlists, queue)
            .summary()
            .unwrap_or_default()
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
#[path = "../tests/state/collection_test.rs"]
mod tests;
