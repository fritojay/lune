//! The library thread: loads the library and saved queue, then keeps the DB
//! in line with the configured folders, reacting to the folder list, the
//! watchers, and the clock. It never scans, writes, or reads the folders
//! itself: each folder is watched and probed ([`reach`]) on threads of its
//! own, each scan runs on a thread of its own, one at a time ([`scans`]), and
//! the [`writer`] saves. The UI only receives [`Update`]s, and saves the
//! folder list each [`Update::Folders`] carries. No UI toolkit here, so it is
//! tested directly.
//!
//! The API is [`LibraryService`], the [`Job`]s it takes, and the [`Update`]s
//! it sends. The [`coordinator`] runs the thread; [`status`] words what it
//! shows; [`connections`] opens the other, read-only connections.

pub mod connections;
mod coordinator;
mod reach;
mod scans;
mod status;
pub mod writer;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, SystemTime};

use lune_core::{
    Catalog, FolderScan, FolderWatcher, LeftOut, ListId, MissingTrack, Playlist, Queue, ScanMode,
    ScanReport, Settings, SortOrder, THOROUGH_SCAN_EVERY,
};

use self::coordinator::Coordinator;
pub use self::status::left_out_summary;
use self::writer::Writes;

/// How long changes must settle before a watched folder is rescanned.
const WATCH_DELAY: Duration = Duration::from_secs(2);

/// How long the library waits to be sent after a watched change, so changes
/// arriving one after another, such as a slow download, are sent together
/// instead of reloading the whole library each time.
pub const PUBLISH_DELAY: Duration = Duration::from_secs(3);

/// How long after its last scan of the whole folder a folder is rescanned
/// (quickly), for changes the watcher can't see, such as ones made on a
/// network share by another machine.
pub const RESCAN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a running scan can go without coming back from its folder
/// before it is set aside: its folder counts as not answering, and the next
/// scan starts. Longer than [`PROBE_DEADLINE`], as one file of a slow share,
/// or a disk spinning up, can take seconds.
pub const STALL_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Job {
    AddFolder(PathBuf),
    RemoveFolder(PathBuf),
    RescanAll,
    /// From a folder's watcher.
    Rescan {
        folder: PathBuf,
        dirs: Vec<PathBuf>,
    },
    /// Deletes these tracks if they are missing.
    ForgetMissing(Vec<i64>),
    ForgetAllMissing,
    /// Sends the library again, in this order.
    SortOrder(SortOrder),
    /// From a folder's watch setup.
    Watched(WatchSetup),
    /// From a folder's probe.
    Probed(Probe),
    /// From a scan's thread, when it ends, with how long it took from the
    /// thread's start, leaving out waiting for the writer, unlike
    /// [`ScanReport::total_time`].
    Scanned {
        id: u64,
        result: lune_core::Result<ScanReport>,
        took: Duration,
    },
    /// From the writer.
    Pruned(lune_core::Result<Option<Vec<i64>>>),
    Forgot(lune_core::Result<Vec<i64>>),
    Recorded(lune_core::Result<()>),
    /// The writer refuses an abandoned scan's writes from now on.
    Abandoned,
    /// The writer ended, or didn't start: nothing is saved from then on.
    WriterClosed,
}

pub type WatchResult = lune_core::Result<FolderWatcher>;

/// Starts watching a folder, sending its changes as [`Job::Rescan`]:
/// [`watch_folder`] outside tests.
pub type Watch = Arc<dyn Fn(&Path, Sender<Job>) -> WatchResult + Send + Sync>;

pub fn watch_folder(folder: &Path, jobs: Sender<Job>) -> WatchResult {
    let watched = folder.to_path_buf();
    let (watcher, mut failed) = FolderWatcher::start(
        std::slice::from_ref(&folder.to_path_buf()),
        WATCH_DELAY,
        move |dirs| {
            let _ = jobs.send(Job::Rescan {
                folder: watched.clone(),
                dirs,
            });
        },
    )?;
    match failed.pop() {
        Some((_, err)) => Err(err),
        None => Ok(watcher),
    }
}

/// A folder's watching set up on a thread of its own, sent back to the
/// library thread.
pub struct WatchSetup {
    folder: PathBuf,
    id: u64,
    result: WatchResult,
}

impl fmt::Debug for WatchSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WatchSetup")
            .field("folder", &self.folder)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Resolves a folder's links: [`std::fs::canonicalize`] outside tests.
pub type Resolve = Arc<dyn Fn(&Path) -> std::io::Result<PathBuf> + Send + Sync>;

/// A folder resolved on a thread of its own, sent back to the library
/// thread.
#[derive(Debug)]
pub struct Probe {
    folder: PathBuf,
    id: u64,
    result: std::io::Result<PathBuf>,
}

pub struct SavedPlaylists {
    pub playlists: Vec<Playlist>,
    /// No stored list has it, so a new playlist can.
    pub unused_id: ListId,
}

pub enum Update {
    /// The library, saved queue, and playlists on startup; always the first
    /// update. The playlists are `None` when the library couldn't be opened
    /// and read, so they aren't saved over.
    Loaded(Catalog, Queue, Option<SavedPlaylists>),
    /// The library changed on disk or in the folder list.
    Library(Catalog),
    /// The tracks whose files are missing; sent with every `Loaded` and `Library`.
    Missing(Vec<MissingTrack>),
    /// These tracks were deleted from the library (a folder was removed, or
    /// unavailable tracks were), and from the stored playlists. Sent before
    /// the `Library` or `Missing` without them.
    Deleted(Vec<i64>),
    Folders(Vec<Folder>),
    /// What the scans this run saw but didn't add, by resolved path and in
    /// path order; sent when it changes.
    LeftOut(Arc<Vec<LeftOut>>),
    /// What the thread is doing, or `None` when idle.
    Status(Option<String>),
    Error(String),
}

pub struct Folder {
    pub path: PathBuf,
    /// `None` if never scanned.
    pub scan: Option<FolderScan>,
}

#[derive(Debug, Clone, Copy)]
pub struct StartupScan {
    pub mode: ScanMode,
    /// A quick scan of a folder is made thorough when its last thorough scan
    /// is older than this, or there was none.
    pub thorough_every: Option<Duration>,
}

impl StartupScan {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            mode: settings.startup_scan,
            thorough_every: settings.daily_thorough_scan.then_some(THOROUGH_SCAN_EVERY),
        }
    }
}

type Notify = Arc<dyn Fn(Update) + Send + Sync>;

pub struct LibraryService {
    jobs: Sender<Job>,
    writes: Writes,
}

impl LibraryService {
    /// The library is pruned to `folders` at startup, or kept as is for
    /// `None` ([`Store::startup_folders`](crate::services::settings::Store::startup_folders)).
    /// `thumbnail_dir`, if any, is cleared of stale covers after the startup
    /// scan, which `startup_scan` picks the mode of. The library is sent in
    /// `sort_order`. Each folder is
    /// rescanned [`RESCAN_EVERY`] after its last scan of the whole folder,
    /// by the wall clock `now` (`SystemTime::now` outside tests). Watched changes are sent
    /// `publish_delay` after the first of them, unless a job sends them first.
    /// A scan that doesn't come back from its folder within `stall_deadline`
    /// is set aside. Folders are watched with `watch`, and probed and
    /// resolved for scanning with `resolve`.
    /// `notify` is called on the library thread, and with scan progress on
    /// the scan thread.
    #[expect(
        clippy::too_many_arguments,
        reason = "tests swap in the clock, the delays, the watcher, and the probe"
    )]
    pub fn start(
        db_path: PathBuf,
        folders: Option<Vec<PathBuf>>,
        thumbnail_dir: Option<PathBuf>,
        startup_scan: StartupScan,
        sort_order: SortOrder,
        publish_delay: Duration,
        stall_deadline: Duration,
        now: impl Fn() -> SystemTime + Send + 'static,
        watch: Watch,
        resolve: Resolve,
        notify: impl Fn(Update) + Send + Sync + 'static,
    ) -> Self {
        let (jobs, rx) = mpsc::channel();
        let writes = Writes::default();
        let coordinator = Coordinator {
            library: None,
            db_path,
            folders: Vec::new(),
            thumbnail_dir,
            startup_scan,
            sort_order,
            publish_delay,
            stall_deadline,
            now: Box::new(now),
            watch,
            resolve,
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
            jobs: jobs.clone(),
            writes: writes.clone(),
            notify: Arc::new(notify),
            left_out: Arc::default(),
            publish_due: None,
        };
        let spawned = std::thread::Builder::new()
            .name("lune-library".into())
            .spawn(move || coordinator.run(folders, rx));
        if let Err(err) = spawned {
            tracing::error!(%err, "could not start the library thread");
            writes.close();
        }
        Self { jobs, writes }
    }

    pub fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Where the library's writes go, for the saves of the queue and the
    /// playlists.
    pub fn writes(&self) -> Writes {
        self.writes.clone()
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/mod_test.rs"]
mod tests;
