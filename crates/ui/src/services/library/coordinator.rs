//! The library thread's loop: it takes each [`Event`] and has [`Folders`],
//! [`Scans`], and [`Publisher`] do the work. Those never call each other: each
//! says what happened, and the rules that span them are here, such as no scan
//! starting while a write or a prune is waiting.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lune_core::{Catalog, FolderScan, Library, Queue, ScanMode, ScanReport};

use super::folders::{Folders, Probed, Reachable};
use super::publisher::Publisher;
use super::scans::{Scan, Scans, SetAside, library_changed};
use super::status::watch_status;
use super::writer::{self, Write, Writes};
use super::{Environment, Event, Notify, Options, Request, SavedPlaylists, StartupScan, Update};
use crate::services::errors::Errors;

pub(super) struct Coordinator {
    folders: Folders,
    scans: Scans,
    publisher: Publisher,
    /// Read-only: the writer writes.
    library: Option<Library>,
    db_path: PathBuf,
    startup_folders: Option<Vec<PathBuf>>,
    startup_scan: StartupScan,
    thumbnail_dir: Option<PathBuf>,
    thumbnails_pruned: bool,
    now: Box<dyn Fn() -> SystemTime + Send>,
    /// A prune waits for the folders' probes.
    prune_due: bool,
    /// Writes sent whose answer hasn't come back.
    unanswered: usize,
    writes: Writes,
    events: Sender<Event>,
    errors: Errors,
}

impl Coordinator {
    pub(super) fn new(
        options: Options,
        environment: Environment,
        events: Sender<Event>,
        writes: Writes,
        notify: Notify,
    ) -> Self {
        Self {
            folders: Folders::new(
                environment.watch,
                Arc::clone(&environment.resolve),
                events.clone(),
            ),
            scans: Scans::new(
                options.db_path.clone(),
                environment.stall_deadline,
                environment.resolve,
                writes.clone(),
                events.clone(),
                Arc::clone(&notify),
            ),
            publisher: Publisher::new(notify, options.sort_order, environment.publish_delay),
            library: None,
            db_path: options.db_path,
            startup_folders: options.folders,
            startup_scan: options.startup_scan,
            thumbnail_dir: options.thumbnail_dir,
            thumbnails_pruned: false,
            now: environment.now,
            prune_due: false,
            unanswered: 0,
            writes,
            events,
            errors: options.errors,
        }
    }

    pub(super) fn run(mut self, events: Receiver<Event>) {
        self.startup();
        loop {
            if self
                .publisher
                .due()
                .is_some_and(|due| due <= Instant::now())
            {
                self.publish_library();
                self.status_idle();
            }
            if self.add_due_rescans() {
                self.start_next_scan();
                self.status_idle();
            }
            match events.recv_timeout(self.wait()) {
                Ok(event) => {
                    self.handle(event);
                    self.add_due_rescans();
                }
                // A probe may be overdue now.
                Err(RecvTimeoutError::Timeout) => self.try_prune(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.set_aside_stalled();
            self.start_next_scan();
            self.status_idle();
        }
    }

    /// How long to wait for an event before something else is due.
    fn wait(&self) -> Duration {
        let now = Instant::now();
        [
            self.publisher.due(),
            self.folders.probe_due(now),
            self.scans.stall_due(),
        ]
        .into_iter()
        .flatten()
        .map(|due| due.saturating_duration_since(now))
        .fold(self.folders.next_rescan((self.now)()), Duration::min)
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Request(request) => self.request(request),
            // Thorough: a watched change may be a file rewritten in place,
            // which leaves its directory's mtime alone.
            Event::Changed { folder, dirs } => {
                for dir in dirs {
                    self.add_scan(Scan {
                        dir,
                        folder: folder.clone(),
                        mode: ScanMode::Thorough,
                        watched: true,
                    });
                }
            }
            Event::Watched(setup) => {
                // A change in a directory scanned before its watch was added
                // was seen by neither.
                if let Some(folder) = self.folders.watched(setup) {
                    self.add_scan(Scan {
                        watched: true,
                        ..Scan::whole(folder, ScanMode::Quick)
                    });
                }
            }
            Event::Probed(probe) => {
                match self.folders.probed(probe) {
                    Some(Probed::Found) => self.send_folders(),
                    // A folder that is gone (e.g. an unmounted drive) keeps
                    // its tracks until it is removed from the list.
                    Some(Probed::Unavailable(folder)) => self.scans.drop_waiting(&folder),
                    None => return,
                }
                self.try_prune();
            }
            Event::Scanned { id, result, took } => {
                if let Some(scan) = self.scans.finished(id) {
                    self.scanned(scan, result, took);
                }
            }
            Event::Pruned(pruned) => {
                self.unanswered -= 1;
                match pruned {
                    Ok(removed) => {
                        let deleted = self.publisher.deleted(removed.unwrap_or_default());
                        if deleted || self.publisher.due().is_some() {
                            self.publish_library();
                        }
                    }
                    Err(err) => self
                        .publisher
                        .error(format!("Could not update the library: {err}")),
                }
            }
            Event::Forgot(forgot) => {
                self.unanswered -= 1;
                match forgot {
                    Ok(deleted) => {
                        let deleted = self.publisher.deleted(deleted);
                        if self.publisher.due().is_some() {
                            self.publish_library();
                        } else if deleted && let Some(library) = &self.library {
                            self.publisher.missing(library);
                        }
                    }
                    Err(err) => self
                        .publisher
                        .error(format!("Could not remove the unavailable tracks: {err}")),
                }
            }
            Event::Recorded(recorded) => {
                self.unanswered -= 1;
                match recorded {
                    Ok(()) => self.publish_folders(),
                    Err(err) => tracing::warn!(%err, "could not record the scan"),
                }
            }
            Event::Abandoned => self.unanswered -= 1,
            Event::WriterClosed => self.writer_closed(),
        }
    }

    fn request(&mut self, request: Request) {
        match request {
            Request::AddFolder(folder) => self.add_folder(folder),
            Request::RemoveFolder(folder) => self.remove_folder(&folder),
            Request::RescanAll => {
                for folder in self.folders.paths() {
                    if !self.scans.running_thorough(&folder) {
                        self.add_scan(Scan::whole(folder, ScanMode::Thorough));
                    }
                }
            }
            Request::ForgetMissing(ids) => self.send_write(Write::ForgetMissing(Some(ids))),
            Request::ForgetAllMissing => self.send_write(Write::ForgetMissing(None)),
            Request::SortOrder(order) => {
                self.publisher.set_sort_order(order);
                self.publish_library();
            }
        }
    }

    /// Stops scanning, and stops waiting for the writes the writer dropped.
    fn writer_closed(&mut self) {
        self.unanswered = 0;
        self.scans.stop();
        self.publisher.error(
            "The library can no longer be saved. Restart Lune to save changes again.".to_owned(),
        );
    }

    /// Sends a write the writer answers with an event.
    fn send_write(&mut self, write: Write) {
        if self.library.is_some() && !self.writes.is_closed() {
            self.unanswered += 1;
            self.writes.send(write);
        }
    }

    /// Says the thread is idle once nothing is scanning, waiting to be
    /// scanned, waiting for the writer, or still to be sent; or that watching
    /// is still being set up.
    fn status_idle(&mut self) {
        if !self.scans.is_empty()
            || self.unanswered > 0
            || self.prune_due
            || self.publisher.due().is_some()
        {
            return;
        }
        if !self.thumbnails_pruned {
            self.thumbnails_pruned = true;
            self.prune_thumbnails();
        }
        self.publisher
            .status(self.folders.setting_up().map(watch_status));
    }

    fn startup(&mut self) {
        let opened = Library::open(&self.db_path).and_then(|library| {
            let catalog = self.publisher.catalog(&library)?;
            let queue = library.load_queue()?;
            let playlists = SavedPlaylists {
                playlists: library.playlists()?,
                unused_id: library.unused_list_id()?,
            };
            let reader = Library::open_read_only(&self.db_path)?;
            Ok((library, reader, catalog, queue, playlists))
        });
        match opened {
            Ok((library, reader, catalog, queue, playlists)) => {
                tracing::info!(
                    tracks = catalog.len(),
                    queued = queue.len(),
                    playlists = playlists.playlists.len(),
                    "library loaded"
                );
                writer::spawn(
                    library,
                    self.writes.clone(),
                    self.events.clone(),
                    self.errors.clone(),
                );
                self.publisher
                    .send(Update::Loaded(catalog, queue, Some(playlists)));
                self.publisher.missing(&reader);
                self.library = Some(reader);
            }
            Err(err) => {
                self.writes.close();
                self.publisher.error(format!(
                    "Could not open the library at {}: {err}. To start a new library, quit Lune and move that file away.",
                    self.db_path.display()
                ));
                self.publisher.send(Update::Loaded(
                    Catalog::new(Vec::new()),
                    Queue::default(),
                    None,
                ));
            }
        }

        if let Some(folders) = self.startup_folders.take() {
            self.folders.list(folders, (self.now)());
            self.prune_due = true;
        }
        self.publish_folders();
        if self.library.is_none() {
            self.prune_due = false;
            self.publisher.status(None);
            return;
        }
        for folder in self.folders.paths() {
            self.folders.probe(&folder);
            self.watch(&folder);
        }
        self.send_folders();
        for (folder, mode) in self.startup_modes() {
            self.add_scan(Scan::whole(folder, mode));
        }
        self.try_prune();
        self.start_next_scan();
        self.status_idle();
    }

    /// Each folder with how it is scanned at startup. Only a thorough scan
    /// sees files retagged in place while the app was closed, since that
    /// leaves their directories' mtimes alone.
    fn startup_modes(&self) -> Vec<(PathBuf, ScanMode)> {
        let StartupScan {
            mode,
            thorough_every,
        } = self.startup_scan;
        let folders = self.folders.paths();
        let (ScanMode::Quick, Some(every), Some(library)) = (mode, thorough_every, &self.library)
        else {
            return folders.into_iter().map(|folder| (folder, mode)).collect();
        };
        let scans = library.folder_scans(&folders).unwrap_or_else(|err| {
            tracing::warn!(%err, "could not read when the folders last had a thorough scan");
            vec![None; folders.len()]
        });
        let now = (self.now)();
        folders
            .into_iter()
            .zip(scans)
            .map(|(folder, scan)| {
                let mode = if thorough_due(scan, now, every) {
                    ScanMode::Thorough
                } else {
                    ScanMode::Quick
                };
                (folder, mode)
            })
            .collect()
    }

    fn prune_thumbnails(&self) {
        let (Some(library), Some(dir)) = (&self.library, &self.thumbnail_dir) else {
            return;
        };
        match library.prune_thumbnails(dir) {
            Ok(0) => {}
            Ok(removed) => tracing::info!(
                removed,
                "deleted thumbnails of covers no longer in the library"
            ),
            Err(err) => tracing::warn!(%err, "could not prune the thumbnail cache"),
        }
    }

    fn add_folder(&mut self, folder: PathBuf) {
        if !self.folders.add(folder.clone(), (self.now)()) {
            return;
        }
        // The folders inside it are no longer listed.
        self.drop_unlisted_scans();
        self.publish_folders();
        self.folders.probe(&folder);
        self.send_folders();
        self.watch(&folder);
        // A folder that replaced folders inside it rescans them too; that's
        // incremental, so it's cheap.
        self.add_scan(Scan::whole(folder, ScanMode::Quick));
    }

    fn remove_folder(&mut self, folder: &Path) {
        if !self.folders.remove(folder) {
            return;
        }
        // By resolved path, as a folder that is a link can lead into another
        // folder, whose files stay listed.
        self.publisher.keep_left_out(&self.folders.roots());
        self.publish_folders();
        self.drop_unlisted_scans();
        // After the scan writes already sent, so none of them adds back
        // what the prune removes.
        self.send_folders();
        self.prune_due = true;
        self.try_prune();
    }

    fn drop_unlisted_scans(&mut self) {
        let folders = &self.folders;
        if let Some(SetAside { id, .. }) = self.scans.keep_folders(|f| folders.contains(f)) {
            self.send_write(Write::Abandon(id));
        }
    }

    fn watch(&mut self, folder: &Path) {
        self.publisher.status(Some(watch_status(folder)));
        self.folders.start_watching(folder);
    }

    fn send_folders(&self) {
        self.writes.send(Write::Folders {
            folders: self.folders.paths(),
            roots: self.folders.roots(),
        });
    }

    /// Sends the prune that is due once no folder's probe is still within
    /// its deadline. It removes nothing unless every folder was found.
    fn try_prune(&mut self) {
        if !self.prune_due {
            return;
        }
        let roots = match self.folders.reachable(Instant::now()) {
            Reachable::Waiting => return,
            Reachable::Missing(folder) => {
                tracing::warn!(
                    folder = %folder.display(),
                    "folder unavailable or not answering; nothing pruned"
                );
                None
            }
            Reachable::All => Some(self.folders.roots()),
        };
        self.prune_due = false;
        self.send_write(Write::Prune(roots));
    }

    fn add_scan(&mut self, scan: Scan) {
        if self.library.is_some() && !self.writes.is_closed() && self.folders.contains(&scan.folder)
        {
            self.scans.add(scan);
        }
    }

    /// Returns whether any were due.
    fn add_due_rescans(&mut self) -> bool {
        let due = self.folders.take_due_rescans((self.now)());
        let any = !due.is_empty();
        for folder in due {
            self.add_scan(Scan::whole(folder, ScanMode::Quick));
        }
        any
    }

    /// Starts the first scan waiting whose folder a probe just found, unless
    /// a scan is running or a write or prune is waiting: a scan reads the
    /// library as it starts, and a prune still to come would remove tracks
    /// it then takes as known. Otherwise probes the folders of the scans
    /// waiting, so a share that stopped answering holds only its own scans.
    fn start_next_scan(&mut self) {
        if self.scans.is_running() || self.unanswered > 0 || self.prune_due {
            return;
        }
        let now = Instant::now();
        let folders = &self.folders;
        if let Some(scan) = self.scans.take_next(|f| folders.answers(f, now)) {
            if self.folders.unwatched(&scan.folder) {
                self.watch(&scan.folder);
            }
            self.scans.start(scan);
            return;
        }
        let waiting = self.scans.waiting_folders();
        for folder in &waiting {
            if !self.scans.stuck(folder) {
                self.folders.probe(folder);
            }
        }
        let held =
            |folder: &&PathBuf| self.scans.stuck(folder) || self.folders.overdue(folder, now);
        if let Some(folder) = waiting.iter().find(held) {
            self.publisher
                .status(Some(format!("Waiting for {}", folder.display())));
        }
    }

    /// Sets the running scan aside if it has stalled, and adds it again for
    /// when its folder answers.
    fn set_aside_stalled(&mut self) {
        let Some(SetAside { id, scan }) = self.scans.take_stalled(Instant::now()) else {
            return;
        };
        tracing::warn!(dir = %scan.dir.display(), "scan stopped answering; set aside");
        self.send_write(Write::Abandon(id));
        self.folders.stopped_answering(&scan.folder);
        self.add_scan(scan);
    }

    fn scanned(&mut self, scan: Scan, result: lune_core::Result<ScanReport>, took: Duration) {
        let whole = scan.dir == scan.folder;
        if whole {
            self.folders.scanned(&scan.folder, (self.now)());
        }
        let report = match result {
            Ok(report) => report,
            // A folder that is gone (e.g. an unmounted drive) keeps its
            // tracks until it is removed from the list.
            Err(err) => {
                tracing::warn!(%err, dir = %scan.dir.display(), "could not scan");
                return;
            }
        };
        let changed = library_changed(&report);
        self.publisher.left_out(report);
        if whole {
            tracing::info!(
                folder = %scan.folder.display(),
                mode = ?scan.mode,
                scan_time = ?took,
                "folder scanned"
            );
            self.send_write(Write::RecordScan {
                folder: scan.folder,
                at: (self.now)(),
                mode: scan.mode,
                took,
            });
        }
        if changed && scan.watched {
            self.publisher.library_soon();
        } else if changed || (!scan.watched && self.publisher.due().is_some()) {
            self.publish_library();
        }
    }

    fn publish_folders(&self) {
        self.publisher
            .folders(self.folders.paths(), self.library.as_ref());
    }

    fn publish_library(&mut self) {
        if let Some(library) = &self.library {
            self.publisher.library(library);
        }
    }
}

/// Whether a folder last scanned as `scan` says is due a thorough scan at
/// `now`. One recorded in the future or before 1970, by a clock set wrong,
/// is due.
fn thorough_due(scan: Option<FolderScan>, now: SystemTime, every: Duration) -> bool {
    let Some(ns) = scan.and_then(|scan| scan.thorough_ns) else {
        return true;
    };
    let Some(at) = u64::try_from(ns)
        .ok()
        .and_then(|ns| UNIX_EPOCH.checked_add(Duration::from_nanos(ns)))
    else {
        return true;
    };
    !now.duration_since(at).is_ok_and(|age| age < every)
}

#[cfg(test)]
#[path = "../../tests/services/library/coordinator_test.rs"]
mod tests;
