//! The library thread: loads the library and saved queue, then keeps the DB
//! in line with the configured folders, reacting to the folder list, the
//! watchers, and the clock. It never scans, writes, or reads the folders
//! itself: each folder is watched and probed ([`folders`]) on threads of its
//! own, each scan runs on a thread of its own, one at a time ([`scans`]), and
//! the [`writer`] saves. The UI only receives [`Update`]s, and saves the
//! folder list each [`Update::Folders`] carries. No UI toolkit here, so it is
//! tested directly.
//!
//! The API is [`LibraryService`], the [`Request`]s it takes, and the
//! [`Update`]s it sends. The [`coordinator`] runs the thread, with the
//! folders in [`folders`], the scans in [`scans`], and what the UI is sent in
//! [`publisher`]; [`status`] words what it shows; [`connections`] opens the
//! other, read-only connections.

pub mod connections;
mod coordinator;
mod folders;
mod publisher;
mod scans;
mod status;
pub mod writer;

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
use crate::services::errors::Errors;

/// How long changes must settle before a watched folder is rescanned.
const WATCH_DELAY: Duration = Duration::from_secs(2);

/// How long the library waits to be sent after a watched change, so changes
/// arriving one after another, such as a slow download, are sent together
/// instead of reloading the whole library each time.
const PUBLISH_DELAY: Duration = Duration::from_secs(3);

/// How long after its last scan of the whole folder a folder is rescanned
/// (quickly), for changes the watcher can't see, such as ones made on a
/// network share by another machine.
pub const RESCAN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a running scan can go without coming back from its folder
/// before it is set aside: its folder counts as not answering, and the next
/// scan starts. Longer than [`PROBE_DEADLINE`], as one file of a slow share,
/// or a disk spinning up, can take seconds.
const STALL_DEADLINE: Duration = Duration::from_secs(30);

/// What the UI asks for.
#[derive(Debug)]
pub enum Request {
    AddFolder(PathBuf),
    RemoveFolder(PathBuf),
    RescanAll,
    /// Deletes these tracks if they are missing.
    ForgetMissing(Vec<i64>),
    ForgetAllMissing,
    /// Sends the library again, in this order.
    SortOrder(SortOrder),
}

/// What the library thread acts on: the UI's requests, and what the threads
/// working for it send back.
#[derive(Debug)]
enum Event {
    Request(Request),
    /// From a folder's watcher.
    Changed {
        folder: PathBuf,
        dirs: Vec<PathBuf>,
    },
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

/// Called with the directories that changed in a watched folder.
pub type OnChange = Box<dyn Fn(Vec<PathBuf>) + Send>;

/// Starts watching a folder: [`watch_folder`] outside tests.
pub type Watch = Arc<dyn Fn(&Path, OnChange) -> WatchResult + Send + Sync>;

pub fn watch_folder(folder: &Path, changed: OnChange) -> WatchResult {
    let (watcher, mut failed) = FolderWatcher::start(
        std::slice::from_ref(&folder.to_path_buf()),
        WATCH_DELAY,
        changed,
    )?;
    match failed.pop() {
        Some((_, err)) => Err(err),
        None => Ok(watcher),
    }
}

/// A folder's watching set up on a thread of its own, sent back to the
/// library thread.
struct WatchSetup {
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
struct Probe {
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

/// What to load and scan.
pub struct Options {
    pub db_path: PathBuf,
    /// The library is pruned to these at startup, or kept as is for `None`
    /// ([`Store::startup_folders`](crate::services::settings::Store::startup_folders)).
    pub folders: Option<Vec<PathBuf>>,
    /// Cleared of stale covers after the startup scan.
    pub thumbnail_dir: Option<PathBuf>,
    pub startup_scan: StartupScan,
    pub sort_order: SortOrder,
    /// Where the writer reports a queue or playlists that couldn't be saved.
    pub errors: Errors,
}

/// The clock, delays, and folder access, which tests swap.
pub struct Environment {
    /// The wall clock, by which each folder is rescanned [`RESCAN_EVERY`]
    /// after its last scan of the whole folder.
    pub now: Box<dyn Fn() -> SystemTime + Send>,
    /// How long after the first of them watched changes are sent, unless
    /// something sends them first.
    pub publish_delay: Duration,
    /// How long a scan can go without coming back from its folder before it
    /// is set aside.
    pub stall_deadline: Duration,
    pub watch: Watch,
    /// Probes folders, and resolves them for scanning.
    pub resolve: Resolve,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            now: Box::new(SystemTime::now),
            publish_delay: PUBLISH_DELAY,
            stall_deadline: STALL_DEADLINE,
            watch: Arc::new(watch_folder),
            resolve: Arc::new(|folder: &Path| std::fs::canonicalize(folder)),
        }
    }
}

pub struct LibraryService {
    events: Sender<Event>,
    writes: Writes,
}

impl LibraryService {
    /// `notify` is called on the library thread, and with scan progress on
    /// the scan thread.
    pub fn start(
        options: Options,
        environment: Environment,
        notify: impl Fn(Update) + Send + Sync + 'static,
    ) -> Self {
        let (events, received) = mpsc::channel();
        let writes = Writes::default();
        let coordinator = Coordinator::new(
            options,
            environment,
            events.clone(),
            writes.clone(),
            Arc::new(notify),
        );
        let spawned = std::thread::Builder::new()
            .name("lune-library".into())
            .spawn(move || coordinator.run(received));
        if let Err(err) = spawned {
            tracing::error!(%err, "could not start the library thread");
            writes.close();
        }
        Self { events, writes }
    }

    pub fn send(&self, request: Request) {
        let _ = self.events.send(Event::Request(request));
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
