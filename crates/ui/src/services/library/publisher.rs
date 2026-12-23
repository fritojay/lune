//! What the UI is sent, and when: the library, sent once for watched changes
//! that come one after another, and what the scans left out.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lune_core::{Catalog, LeftOut, Library, ScanReport, SortOrder};

use super::status::merge_left_out;
use super::{Folder, Notify, Update};

pub(super) struct Publisher {
    notify: Notify,
    sort_order: SortOrder,
    /// How long after the first watched change the library is sent.
    delay: Duration,
    /// When watched changes not sent yet are sent.
    due: Option<Instant>,
    /// What the scans saw but didn't add, as [`Update::LeftOut`] sends it.
    left_out: Arc<Vec<LeftOut>>,
}

impl Publisher {
    pub(super) fn new(notify: Notify, sort_order: SortOrder, delay: Duration) -> Self {
        Self {
            notify,
            sort_order,
            delay,
            due: None,
            left_out: Arc::default(),
        }
    }

    pub(super) fn send(&self, update: Update) {
        (self.notify)(update);
    }

    pub(super) fn status(&self, status: Option<String>) {
        self.send(Update::Status(status));
    }

    pub(super) fn error(&self, message: String) {
        tracing::error!("{message}");
        self.send(Update::Error(message));
    }

    pub(super) fn set_sort_order(&mut self, order: SortOrder) {
        self.sort_order = order;
    }

    pub(super) fn catalog(&self, library: &Library) -> lune_core::Result<Catalog> {
        Ok(Catalog::with_sort_order(
            library.track_list()?,
            self.sort_order,
        ))
    }

    /// Sends the library, with any watched changes still waiting.
    pub(super) fn library(&mut self, library: &Library) {
        self.due = None;
        match self.catalog(library) {
            Ok(catalog) => self.send(Update::Library(catalog)),
            Err(err) => self.error(format!("Could not read the library: {err}")),
        }
        self.missing(library);
    }

    /// Has the library sent once the delay is over, with what else changes
    /// until then.
    pub(super) fn library_soon(&mut self) {
        self.due.get_or_insert_with(|| Instant::now() + self.delay);
    }

    /// When the library waiting to be sent is due, if one is.
    pub(super) fn due(&self) -> Option<Instant> {
        self.due
    }

    pub(super) fn missing(&self, library: &Library) {
        match library.missing_tracks() {
            Ok(tracks) => self.send(Update::Missing(tracks)),
            Err(err) => self.error(format!("Could not read the unavailable tracks: {err}")),
        }
    }

    /// Returns whether there were any to send.
    pub(super) fn deleted(&self, ids: Vec<i64>) -> bool {
        let any = !ids.is_empty();
        if any {
            self.send(Update::Deleted(ids));
        }
        any
    }

    pub(super) fn folders(&self, folders: Vec<PathBuf>, library: Option<&Library>) {
        let scans = library
            .and_then(|library| {
                library
                    .folder_scans(&folders)
                    .inspect_err(|err| {
                        tracing::warn!(%err, "could not read when the folders were last scanned");
                    })
                    .ok()
            })
            .unwrap_or_else(|| vec![None; folders.len()]);
        let folders = folders
            .into_iter()
            .zip(scans)
            .map(|(path, scan)| Folder { path, scan })
            .collect();
        self.send(Update::Folders(folders));
    }

    /// Sends what the scans left out if `report` changes it.
    pub(super) fn left_out(&mut self, report: ScanReport) {
        if merge_left_out(&mut self.left_out, report) {
            self.send(Update::LeftOut(Arc::clone(&self.left_out)));
        }
    }

    /// Drops what was left out of folders no longer listed: what is under
    /// none of `roots`.
    pub(super) fn keep_left_out(&mut self, roots: &[PathBuf]) {
        let listed = |path: &Path| roots.iter().any(|root| path.starts_with(root));
        if self.left_out.iter().all(|file| listed(&file.path)) {
            return;
        }
        let kept = self.left_out.iter().filter(|file| listed(&file.path));
        self.left_out = Arc::new(kept.cloned().collect());
        self.send(Update::LeftOut(Arc::clone(&self.left_out)));
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/publisher_test.rs"]
mod tests;
