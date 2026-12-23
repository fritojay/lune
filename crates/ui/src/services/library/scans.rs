//! The scans of the library folders, waiting and running: one at a time, each
//! on a thread of its own, set aside when it stops coming back from its
//! folder.

use std::cell::Cell;
use std::collections::HashMap;
use std::iter;
use std::mem::{self, Discriminant};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lune_core::{CoreError, Library, ScanMode, ScanProgress, ScanReport};

use super::status::progress_status;
use super::writer::{Write, Writes};
use super::{Event, Notify, Resolve, Update};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A directory to scan, inside the library folder `folder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scan {
    pub(super) dir: PathBuf,
    pub(super) folder: PathBuf,
    pub(super) mode: ScanMode,
    /// Asked for only by the watchers, so a change it finds is sent
    /// a little later, with the next ones.
    pub(super) watched: bool,
}

impl Scan {
    /// Of all of `folder`.
    pub(super) fn whole(folder: PathBuf, mode: ScanMode) -> Self {
        Self {
            dir: folder.clone(),
            folder,
            mode,
            watched: false,
        }
    }
}

struct Running {
    id: u64,
    scan: Scan,
    stop: Arc<AtomicBool>,
    alive: Arc<Alive>,
}

/// When a running scan last came back from its folder, or `None` while it
/// waits for the writer, which doesn't count against it.
struct Alive(Mutex<Option<Instant>>);

impl Alive {
    fn new() -> Self {
        Self(Mutex::new(Some(Instant::now())))
    }

    fn beat(&self) {
        self.set(Some(Instant::now()));
    }

    fn writing(&self) {
        self.set(None);
    }

    fn set(&self, at: Option<Instant>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    fn last(&self) -> Option<Instant> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A scan no longer waited for, whose thread may be stuck in a call into its
/// folder that can't be interrupted. The writer must refuse its writes before
/// the next scan starts.
#[derive(Debug)]
pub(super) struct SetAside {
    pub(super) id: u64,
    pub(super) scan: Scan,
}

pub(super) struct Scans {
    /// What to scan after the running scan, with none inside another.
    waiting: Vec<Scan>,
    running: Option<Running>,
    /// The folders of scans set aside whose threads haven't ended, by scan
    /// id. Such a folder isn't scanned again until its thread ends, so a
    /// share that stopped answering holds one thread at most.
    set_aside: HashMap<u64, PathBuf>,
    started: u64,
    stall_deadline: Duration,
    db_path: PathBuf,
    resolve: Resolve,
    writes: Writes,
    events: Sender<Event>,
    notify: Notify,
}

impl Scans {
    pub(super) fn new(
        db_path: PathBuf,
        stall_deadline: Duration,
        resolve: Resolve,
        writes: Writes,
        events: Sender<Event>,
        notify: Notify,
    ) -> Self {
        Self {
            waiting: Vec::new(),
            running: None,
            set_aside: HashMap::new(),
            started: 0,
            stall_deadline,
            db_path,
            resolve,
            writes,
            events,
            notify,
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether none is running or waiting.
    pub(super) fn is_empty(&self) -> bool {
        self.running.is_none() && self.waiting.is_empty()
    }

    /// Whether the whole of `folder` is being scanned thoroughly.
    pub(super) fn running_thorough(&self, folder: &Path) -> bool {
        self.running.as_ref().is_some_and(|running| {
            running.scan.dir == folder && running.scan.mode == ScanMode::Thorough
        })
    }

    /// Adds `scan` to the ones waiting, merged with one that covers it or
    /// that it covers. A directory covering a thorough one is scanned
    /// thoroughly.
    pub(super) fn add(&mut self, mut scan: Scan) {
        if let Some(waiting) = self
            .waiting
            .iter_mut()
            .find(|waiting| scan.dir.starts_with(&waiting.dir))
        {
            if scan.mode == ScanMode::Thorough {
                waiting.mode = scan.mode;
            }
            waiting.watched &= scan.watched;
            return;
        }
        self.waiting.retain(|waiting| {
            let covered = waiting.dir.starts_with(&scan.dir);
            if covered {
                if waiting.mode == ScanMode::Thorough {
                    scan.mode = ScanMode::Thorough;
                }
                scan.watched &= waiting.watched;
            }
            !covered
        });
        self.waiting.push(scan);
    }

    /// Takes the first scan waiting whose folder is `ready`. A folder whose
    /// set aside scan hasn't ended waits for it.
    pub(super) fn take_next(&mut self, ready: impl Fn(&Path) -> bool) -> Option<Scan> {
        let next = self
            .waiting
            .iter()
            .position(|scan| !self.stuck(&scan.folder) && ready(&scan.folder))?;
        Some(self.waiting.remove(next))
    }

    /// The folders of the scans waiting.
    pub(super) fn waiting_folders(&self) -> Vec<PathBuf> {
        self.waiting.iter().map(|s| s.folder.clone()).collect()
    }

    /// Whether a scan of `folder` set aside hasn't ended.
    pub(super) fn stuck(&self, folder: &Path) -> bool {
        self.set_aside.values().any(|f| f == folder)
    }

    /// Drops the scans waiting in `folder`.
    pub(super) fn drop_waiting(&mut self, folder: &Path) {
        self.waiting.retain(|scan| scan.folder != folder);
    }

    /// Drops the scans of folders not `listed`, setting aside the running
    /// one.
    pub(super) fn keep_folders(&mut self, listed: impl Fn(&Path) -> bool) -> Option<SetAside> {
        self.waiting.retain(|scan| listed(&scan.folder));
        let running = self.running.as_ref()?;
        if listed(&running.scan.folder) {
            return None;
        }
        self.set_aside_running()
    }

    /// Drops the scans waiting and stops the running one, which still ends
    /// by itself.
    pub(super) fn stop(&mut self) {
        self.waiting.clear();
        if let Some(running) = &self.running {
            running.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Runs `scan` on a thread of its own, which sends [`Event::Scanned`].
    /// None may be running.
    pub(super) fn start(&mut self, scan: Scan) {
        self.started += 1;
        let id = self.started;
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(Alive::new());
        let thread = ScanThread {
            id,
            scan: scan.clone(),
            stop: Arc::clone(&stop),
            alive: Arc::clone(&alive),
            writing: Cell::default(),
            writes: self.writes.clone(),
            resolve: Arc::clone(&self.resolve),
            notify: Arc::clone(&self.notify),
        };
        let (db_path, events) = (self.db_path.clone(), self.events.clone());
        let spawned = std::thread::Builder::new()
            .name("lune-scan".into())
            .spawn(move || {
                let started = Instant::now();
                let result =
                    Library::open_read_only(&db_path).and_then(|library| thread.run(&library));
                let took = started.elapsed().saturating_sub(thread.writing.get());
                let _ = events.send(Event::Scanned { id, result, took });
            });
        match spawned {
            Ok(_) => {
                self.running = Some(Running {
                    id,
                    scan,
                    stop,
                    alive,
                });
            }
            Err(err) => tracing::error!(%err, dir = %scan.dir.display(), "could not start a scan"),
        }
    }

    /// The scan `id`, which ended; `None` if it was set aside.
    pub(super) fn finished(&mut self, id: u64) -> Option<Scan> {
        if self.set_aside.remove(&id).is_some() {
            return None;
        }
        let running = self.running.take_if(|running| running.id == id)?;
        Some(running.scan)
    }

    /// When the running scan is set aside unless it comes back from its
    /// folder first; `None` while it waits for the writer.
    pub(super) fn stall_due(&self) -> Option<Instant> {
        let last = self.running.as_ref()?.alive.last()?;
        Some(last + self.stall_deadline)
    }

    /// Sets the running scan aside if it has stalled.
    pub(super) fn take_stalled(&mut self, now: Instant) -> Option<SetAside> {
        if self.stall_due()? > now {
            return None;
        }
        self.set_aside_running()
    }

    fn set_aside_running(&mut self) -> Option<SetAside> {
        let Running { id, scan, stop, .. } = self.running.take()?;
        stop.store(true, Ordering::Relaxed);
        self.set_aside.insert(id, scan.folder.clone());
        Some(SetAside { id, scan })
    }
}

struct ScanThread {
    id: u64,
    scan: Scan,
    stop: Arc<AtomicBool>,
    alive: Arc<Alive>,
    /// Time from sending each write to the writer to its reply.
    writing: Cell<Duration>,
    writes: Writes,
    resolve: Resolve,
    notify: Notify,
}

impl ScanThread {
    /// Each time the scan asks whether to stop, it has just come back from
    /// its folder, which counts as [`Alive`].
    fn run(&self, library: &Library) -> lune_core::Result<ScanReport> {
        let scan = &self.scan;
        let dir = existing_ancestor(&scan.dir, &scan.folder, &self.resolve)
            .ok_or_else(|| CoreError::NotADirectory(scan.dir.clone()))?;
        let name = dir.display().to_string();
        let stopped = || self.stop.load(Ordering::Relaxed);
        // A scan set aside says nothing more, as another may be running.
        let notify = |update| {
            if !stopped() {
                (self.notify)(update);
            }
        };
        notify(Update::Status(Some(format!(
            "Scanning {name} (1/2): checking folders"
        ))));
        let mut last_sent: Option<(Instant, Discriminant<ScanProgress>)> = None;
        library.scan_to(
            &dir,
            scan.mode,
            |progress| {
                let now = Instant::now();
                let phase = mem::discriminant(&progress);
                // A new phase is sent at once, so the total to read shows up.
                if last_sent.is_some_and(|(sent, last_phase)| {
                    last_phase == phase && now.duration_since(sent) < PROGRESS_EVERY
                }) {
                    return;
                }
                last_sent = Some((now, phase));
                notify(Update::Status(Some(progress_status(&name, progress))));
            },
            || {
                self.alive.beat();
                stopped()
            },
            |write| {
                self.alive.writing();
                let sent = Instant::now();
                let (reply, replied) = mpsc::channel();
                self.writes.send(Write::Scan {
                    scan: self.id,
                    write,
                    reply,
                });
                let applied = replied.recv().unwrap_or(Err(CoreError::Closed));
                self.writing.set(self.writing.get() + sent.elapsed());
                self.alive.beat();
                applied
            },
        )
    }
}

/// The nearest existing directory at or above `dir` still inside `folder`,
/// as configured or with links resolved by `resolve`, so a deleted folder's
/// tracks are removed by scanning its parent. `None` when `dir` isn't
/// inside it, or it is gone.
fn existing_ancestor(dir: &Path, folder: &Path, resolve: &Resolve) -> Option<PathBuf> {
    let resolved = resolve(folder).ok();
    let root = iter::once(folder)
        .chain(resolved.as_deref())
        .find(|root| dir.starts_with(root))?;
    dir.ancestors()
        .take_while(|a| a.starts_with(root))
        .find(|a| a.is_dir())
        .map(Path::to_path_buf)
}

/// Whether the scan `report` is of changed the library.
pub(super) fn library_changed(report: &ScanReport) -> bool {
    report.added + report.updated + report.missing + report.restored + report.dated + report.removed
        > 0
}

#[cfg(test)]
#[path = "../../tests/services/library/scans_test.rs"]
mod tests;
