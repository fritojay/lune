//! The library thread's loop: it takes each [`Event`], keeps the folder list,
//! prunes, and sends the library and its status to the UI.

use std::collections::HashMap;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lune_core::{Catalog, FolderScan, LeftOut, Library, Queue, ScanMode, SortOrder};

use super::reach::{PROBE_DEADLINE, Reach, Watching};
use super::scans::{Running, Scan};
use super::status::watch_status;
use super::writer::{self, Write, Writes};
use super::{
    Environment, Event, Folder, Notify, Options, RESCAN_EVERY, Request, Resolve, SavedPlaylists,
    StartupScan, Update, Watch,
};

/// The longest the thread sleeps before checking the clock again. The wait is
/// on a monotonic clock, which may not count time the computer was asleep, so
/// the due time is checked against the wall clock.
const MAX_WAIT: Duration = Duration::from_secs(60 * 60);

pub(super) struct Coordinator {
    /// Read-only: the writer writes.
    pub(super) library: Option<Library>,
    pub(super) db_path: PathBuf,
    startup_folders: Option<Vec<PathBuf>>,
    pub(super) folders: Vec<PathBuf>,
    pub(super) thumbnail_dir: Option<PathBuf>,
    pub(super) startup_scan: StartupScan,
    pub(super) sort_order: SortOrder,
    pub(super) publish_delay: Duration,
    pub(super) stall_deadline: Duration,
    pub(super) now: Box<dyn Fn() -> SystemTime + Send>,
    pub(super) watch: Watch,
    pub(super) resolve: Resolve,
    /// When each folder is due its periodic rescan: [`RESCAN_EVERY`] after
    /// its last scan of the whole folder.
    pub(super) rescans: HashMap<PathBuf, SystemTime>,
    pub(super) watching: HashMap<PathBuf, Watching>,
    pub(super) setups: u64,
    pub(super) reach: HashMap<PathBuf, Reach>,
    pub(super) probes: u64,
    /// A prune waits for the folders' probes.
    pub(super) prune_due: bool,
    /// What to scan after the running scan, with none inside another.
    pub(super) queue: Vec<Scan>,
    pub(super) scans: u64,
    pub(super) running: Option<Running>,
    /// The folders of scans set aside whose threads haven't ended, by scan
    /// id. Such a folder isn't scanned again until its thread ends, so a
    /// share that stopped answering holds one thread at most.
    pub(super) abandoned: HashMap<u64, PathBuf>,
    /// Writes sent whose answer hasn't come back.
    pub(super) waiting: usize,
    pub(super) thumbnails_pruned: bool,
    pub(super) events: Sender<Event>,
    pub(super) writes: Writes,
    pub(super) notify: Notify,
    /// What the scans saw but didn't add, as [`Update::LeftOut`] sends it.
    pub(super) left_out: Arc<Vec<LeftOut>>,
    /// When watched changes not sent yet are sent.
    pub(super) publish_due: Option<Instant>,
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
            library: None,
            db_path: options.db_path,
            startup_folders: options.folders,
            folders: Vec::new(),
            thumbnail_dir: options.thumbnail_dir,
            startup_scan: options.startup_scan,
            sort_order: options.sort_order,
            publish_delay: environment.publish_delay,
            stall_deadline: environment.stall_deadline,
            now: environment.now,
            watch: environment.watch,
            resolve: environment.resolve,
            rescans: HashMap::new(),
            watching: HashMap::new(),
            setups: 0,
            reach: HashMap::new(),
            probes: 0,
            prune_due: false,
            queue: Vec::new(),
            scans: 0,
            running: None,
            abandoned: HashMap::new(),
            waiting: 0,
            thumbnails_pruned: false,
            events,
            writes,
            notify,
            left_out: Arc::default(),
            publish_due: None,
        }
    }

    pub(super) fn run(mut self, events: Receiver<Event>) {
        self.startup();
        loop {
            if self.publish_due.is_some_and(|due| due <= Instant::now()) {
                self.publish_library();
                self.status_idle();
            }
            if self.queue_due_rescans() {
                self.dispatch();
                self.status_idle();
            }
            let now = (self.now)();
            let wait = self
                .rescans
                .values()
                .filter_map(|&at| rescan_wait(at, now))
                .min()
                .unwrap_or(MAX_WAIT);
            let probe_deadlines = self
                .reach
                .values()
                .filter_map(|reach| reach.probing)
                .map(|(_, started)| started + PROBE_DEADLINE);
            let wait = iter::once(self.publish_due)
                .flatten()
                .chain(probe_deadlines)
                .filter_map(|due| due.checked_duration_since(Instant::now()))
                .fold(wait, Duration::min);
            // Not filtered like the others when it has passed: a stalled
            // scan is set aside below, so it can't come around again.
            let wait = self
                .stall_due()
                .map(|due| due.saturating_duration_since(Instant::now()))
                .map_or(wait, |stall| wait.min(stall));
            match events.recv_timeout(wait) {
                Ok(event) => {
                    self.handle(event);
                    self.queue_due_rescans();
                }
                // A probe may be overdue now.
                Err(RecvTimeoutError::Timeout) => self.try_prune(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.abandon_stalled();
            self.dispatch();
            self.status_idle();
        }
    }

    fn queue_due_rescans(&mut self) -> bool {
        let now = (self.now)();
        let due: Vec<PathBuf> = self
            .rescans
            .iter()
            .filter(|&(_, &at)| rescan_wait(at, now).is_none())
            .map(|(folder, _)| folder.clone())
            .collect();
        for folder in &due {
            self.rescans.insert(folder.clone(), now + RESCAN_EVERY);
            self.enqueue(folder, folder, ScanMode::Quick, false);
        }
        !due.is_empty()
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Request(request) => self.request(request),
            // Thorough: a watched change may be a file rewritten in place,
            // which leaves its directory's mtime alone.
            Event::Changed { folder, dirs } => {
                for dir in dirs {
                    self.enqueue(&folder, &dir, ScanMode::Thorough, true);
                }
            }
            Event::Watched(setup) => self.watched(setup),
            Event::Probed(probe) => self.probed(probe),
            Event::Scanned { id, result, took } => self.scanned(id, result, took),
            Event::Pruned(pruned) => {
                self.waiting -= 1;
                match pruned {
                    Ok(removed) => {
                        if self.deleted(removed.unwrap_or_default()) || self.publish_due.is_some() {
                            self.publish_library();
                        }
                    }
                    Err(err) => self.error(format!("Could not update the library: {err}")),
                }
            }
            Event::Forgot(forgot) => {
                self.waiting -= 1;
                match forgot {
                    Ok(deleted) => {
                        let deleted = self.deleted(deleted);
                        if self.publish_due.is_some() {
                            self.publish_library();
                        } else if deleted {
                            self.publish_missing();
                        }
                    }
                    Err(err) => {
                        self.error(format!("Could not remove the unavailable tracks: {err}"));
                    }
                }
            }
            Event::Recorded(recorded) => {
                self.waiting -= 1;
                match recorded {
                    Ok(()) => self.publish_folders(),
                    Err(err) => tracing::warn!(%err, "could not record the scan"),
                }
            }
            Event::Abandoned => self.waiting -= 1,
            Event::WriterClosed => self.writer_closed(),
        }
    }

    fn request(&mut self, request: Request) {
        match request {
            Request::AddFolder(folder) => self.add_folder(folder),
            Request::RemoveFolder(folder) => self.remove_folder(&folder),
            Request::RescanAll => {
                for folder in self.folders.clone() {
                    if !self.running_thorough(&folder) {
                        self.enqueue(&folder, &folder, ScanMode::Thorough, false);
                    }
                }
            }
            Request::ForgetMissing(ids) => self.send_write(Write::ForgetMissing(Some(ids))),
            Request::ForgetAllMissing => self.send_write(Write::ForgetMissing(None)),
            Request::SortOrder(order) => {
                self.sort_order = order;
                self.publish_library();
            }
        }
    }

    /// Stops scanning, and stops waiting for the writes the writer dropped.
    fn writer_closed(&mut self) {
        self.waiting = 0;
        self.queue.clear();
        if let Some(running) = &self.running {
            running.stop.store(true, Ordering::Relaxed);
        }
        self.error(
            "The library can no longer be saved. Restart Lune to save changes again.".to_owned(),
        );
    }

    /// Sends a write the writer answers with an event.
    pub(super) fn send_write(&mut self, write: Write) {
        if self.library.is_some() && !self.writes.is_closed() {
            self.waiting += 1;
            self.writes.send(write);
        }
    }

    /// Says the thread is idle once nothing is scanning, queued, waiting
    /// for the writer, or still to be sent; or that watching is still being
    /// set up.
    fn status_idle(&mut self) {
        if self.running.is_some()
            || !self.queue.is_empty()
            || self.waiting > 0
            || self.prune_due
            || self.publish_due.is_some()
        {
            return;
        }
        if !self.thumbnails_pruned {
            self.thumbnails_pruned = true;
            self.prune_thumbnails();
        }
        let setting_up = self
            .watching
            .iter()
            .find(|(_, watching)| matches!(watching, Watching::SettingUp(_)));
        (self.notify)(Update::Status(
            setting_up.map(|(folder, _)| watch_status(folder)),
        ));
    }

    fn startup(&mut self) {
        let opened = Library::open(&self.db_path).and_then(|library| {
            let catalog = Catalog::with_sort_order(library.track_list()?, self.sort_order);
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
                writer::spawn(library, self.writes.clone(), self.events.clone());
                self.library = Some(reader);
                (self.notify)(Update::Loaded(catalog, queue, Some(playlists)));
                self.publish_missing();
            }
            Err(err) => {
                self.writes.close();
                self.error(format!(
                    "Could not open the library at {}: {err}. To start a new library, quit Lune and move that file away.",
                    self.db_path.display()
                ));
                (self.notify)(Update::Loaded(
                    Catalog::new(Vec::new()),
                    Queue::default(),
                    None,
                ));
            }
        }

        if let Some(folders) = self.startup_folders.take() {
            self.folders = folders;
            self.prune_due = true;
        }
        self.publish_folders();
        if self.library.is_none() {
            self.prune_due = false;
            (self.notify)(Update::Status(None));
            return;
        }
        let due = (self.now)() + RESCAN_EVERY;
        for folder in self.folders.clone() {
            self.rescans.insert(folder.clone(), due);
            self.reach.insert(folder.clone(), Reach::default());
            self.probe(&folder);
            self.start_watching(folder);
        }
        self.send_folders();
        for (folder, mode) in self.startup_modes() {
            self.enqueue(&folder, &folder, mode, false);
        }
        self.try_prune();
        self.dispatch();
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
        let folders = self.folders.clone();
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
        if !lune_core::add_folder(&mut self.folders, folder.clone()) {
            return;
        }
        self.forget_removed();
        self.publish_folders();
        self.reach.insert(folder.clone(), Reach::default());
        self.probe(&folder);
        self.send_folders();
        self.rescans
            .insert(folder.clone(), (self.now)() + RESCAN_EVERY);
        self.start_watching(folder.clone());
        // A folder that replaced folders inside it rescans them too; that's
        // incremental, so it's cheap.
        self.enqueue(&folder, &folder, ScanMode::Quick, false);
    }

    fn remove_folder(&mut self, folder: &Path) {
        if !lune_core::remove_folder(&mut self.folders, folder) {
            return;
        }
        // By resolved path, as a folder that is a link can lead into another
        // folder, whose files stay listed.
        let roots = self.roots();
        let kept: Vec<LeftOut> = self
            .left_out
            .iter()
            .filter(|file| roots.iter().any(|root| file.path.starts_with(root)))
            .cloned()
            .collect();
        if kept.len() != self.left_out.len() {
            self.left_out = Arc::new(kept);
            self.publish_left_out();
        }
        self.publish_folders();
        self.forget_removed();
        // After the scan writes already sent, so none of them adds back
        // what the prune removes.
        self.send_folders();
        self.prune_due = true;
        self.try_prune();
    }

    /// The roots the folders' scans write under: each folder as configured,
    /// and where its links led when a probe last found it.
    fn roots(&self) -> Vec<PathBuf> {
        self.folders
            .iter()
            .flat_map(|folder| {
                let resolved = self.reach.get(folder).and_then(|r| r.resolved.clone());
                iter::once(folder.clone()).chain(resolved)
            })
            .collect()
    }

    pub(super) fn send_folders(&self) {
        self.writes.send(Write::Folders {
            folders: self.folders.clone(),
            roots: self.roots(),
        });
    }

    /// Sends the prune that is due once no folder's probe is still within
    /// its deadline. It removes nothing unless every folder was found.
    pub(super) fn try_prune(&mut self) {
        let now = Instant::now();
        let answering = |folder: &PathBuf| {
            self.reach
                .get(folder)
                .is_some_and(|reach| reach.probing.is_some() && !reach.overdue(now))
        };
        if !self.prune_due || self.folders.iter().any(answering) {
            return;
        }
        self.prune_due = false;
        let missing = self
            .folders
            .iter()
            .find(|folder| !self.reach.get(*folder).is_some_and(Reach::found));
        let roots = match missing {
            Some(folder) => {
                tracing::warn!(
                    folder = %folder.display(),
                    "folder unavailable or not answering; nothing pruned"
                );
                None
            }
            None => Some(self.roots()),
        };
        self.send_write(Write::Prune(roots));
    }

    /// Stops watching, queueing, and scanning folders no longer listed.
    fn forget_removed(&mut self) {
        let folders = &self.folders;
        self.rescans.retain(|folder, _| folders.contains(folder));
        self.watching.retain(|folder, _| folders.contains(folder));
        self.reach.retain(|folder, _| folders.contains(folder));
        self.queue.retain(|scan| folders.contains(&scan.folder));
        if self
            .running
            .as_ref()
            .is_some_and(|running| !folders.contains(&running.scan.folder))
        {
            self.abandon();
        }
    }

    fn publish_folders(&self) {
        let folders = &self.folders;
        let scans = match &self.library {
            Some(library) => library.folder_scans(folders).unwrap_or_else(|err| {
                tracing::warn!(%err, "could not read when the folders were last scanned");
                vec![None; folders.len()]
            }),
            None => vec![None; folders.len()],
        };
        let folders = folders
            .iter()
            .zip(scans)
            .map(|(path, scan)| Folder {
                path: path.clone(),
                scan,
            })
            .collect();
        (self.notify)(Update::Folders(folders));
    }

    pub(super) fn publish_left_out(&self) {
        (self.notify)(Update::LeftOut(Arc::clone(&self.left_out)));
    }

    fn deleted(&self, ids: Vec<i64>) -> bool {
        if ids.is_empty() {
            return false;
        }
        (self.notify)(Update::Deleted(ids));
        true
    }

    pub(super) fn publish_library(&mut self) {
        self.publish_due = None;
        let Some(library) = &self.library else {
            return;
        };
        match library.track_list() {
            Ok(tracks) => {
                let catalog = Catalog::with_sort_order(tracks, self.sort_order);
                (self.notify)(Update::Library(catalog));
            }
            Err(err) => self.error(format!("Could not read the library: {err}")),
        }
        self.publish_missing();
    }

    fn publish_missing(&self) {
        let Some(library) = &self.library else {
            return;
        };
        match library.missing_tracks() {
            Ok(tracks) => (self.notify)(Update::Missing(tracks)),
            Err(err) => self.error(format!("Could not read the unavailable tracks: {err}")),
        }
    }

    fn error(&self, message: String) {
        tracing::error!("{message}");
        (self.notify)(Update::Error(message));
    }
}

/// How long to wait for a rescan due at `due`, or `None` if it is due now.
fn rescan_wait(due: SystemTime, now: SystemTime) -> Option<Duration> {
    match due.duration_since(now) {
        Ok(left) if !left.is_zero() => Some(left.min(MAX_WAIT)),
        _ => None,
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
