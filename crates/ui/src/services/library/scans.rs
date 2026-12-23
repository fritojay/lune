//! The scan queue and the scans: one at a time, each on a thread of its own,
//! set aside when it stops coming back from its folder.

use std::cell::Cell;
use std::collections::HashMap;
use std::iter;
use std::mem::{self, Discriminant};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lune_core::{CoreError, Library, ScanMode, ScanProgress, ScanReport};

use super::coordinator::Coordinator;
use super::reach::Watching;
use super::status::{merge_left_out, progress_status};
use super::writer::{Write, Writes};
use super::{Event, Notify, RESCAN_EVERY, Resolve, Update};

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A directory to scan, inside the library folder `folder`.
#[derive(Debug, Clone)]
pub(super) struct Scan {
    pub(super) dir: PathBuf,
    pub(super) folder: PathBuf,
    pub(super) mode: ScanMode,
    /// Asked for only by the watchers, so a change it finds is sent
    /// `publish_delay` later, with the next ones.
    pub(super) watched: bool,
}

pub(super) struct Running {
    id: u64,
    pub(super) scan: Scan,
    pub(super) stop: Arc<AtomicBool>,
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

impl Coordinator {
    pub(super) fn running_thorough(&self, folder: &Path) -> bool {
        self.running.as_ref().is_some_and(|running| {
            running.scan.dir == folder && running.scan.mode == ScanMode::Thorough
        })
    }

    /// Queues a scan of `dir`, inside the library folder `folder`, merged
    /// with a queued one that covers it or that it covers. A directory
    /// covering a thorough one is scanned thoroughly.
    pub(super) fn enqueue(&mut self, folder: &Path, dir: &Path, mode: ScanMode, watched: bool) {
        if self.library.is_none()
            || self.writes.is_closed()
            || !self.folders.iter().any(|f| f == folder)
        {
            return;
        }
        let (folder, dir) = (folder.to_path_buf(), dir.to_path_buf());
        if let Some(queued) = self.queue.iter_mut().find(|q| dir.starts_with(&q.dir)) {
            if mode == ScanMode::Thorough {
                queued.mode = mode;
            }
            queued.watched &= watched;
            return;
        }
        let mut scan = Scan {
            dir,
            folder,
            mode,
            watched,
        };
        self.queue.retain(|queued| {
            let covered = queued.dir.starts_with(&scan.dir);
            if covered {
                if queued.mode == ScanMode::Thorough {
                    scan.mode = ScanMode::Thorough;
                }
                scan.watched &= queued.watched;
            }
            !covered
        });
        self.queue.push(scan);
    }

    /// Starts the first queued scan whose folder a probe just found, unless
    /// a scan is running or a write or prune is waiting: a scan reads the
    /// library as it starts, and a prune still to come would remove tracks
    /// it then takes as known. Otherwise probes the queued folders, so a
    /// share that stopped answering holds only its own scans. A folder
    /// whose abandoned scan hasn't ended waits for it.
    pub(super) fn dispatch(&mut self) {
        if self.running.is_some() || self.waiting > 0 || self.prune_due || self.queue.is_empty() {
            return;
        }
        let now = Instant::now();
        let held = |abandoned: &HashMap<u64, PathBuf>, folder: &PathBuf| {
            abandoned.values().any(|f| f == folder)
        };
        let Some(next) = self.queue.iter().position(|scan| {
            !held(&self.abandoned, &scan.folder)
                && self.reach.get(&scan.folder).is_some_and(|r| r.fresh(now))
        }) else {
            let folders: Vec<PathBuf> = self.queue.iter().map(|s| s.folder.clone()).collect();
            for folder in &folders {
                if !held(&self.abandoned, folder) {
                    self.probe(folder);
                }
            }
            let waiting_for = folders.iter().find(|folder| {
                held(&self.abandoned, folder)
                    || self.reach.get(*folder).is_some_and(|r| r.overdue(now))
            });
            if let Some(folder) = waiting_for {
                (self.notify)(Update::Status(Some(format!(
                    "Waiting for {}",
                    folder.display()
                ))));
            }
            return;
        };
        let scan = self.queue.remove(next);
        if matches!(self.watching.get(&scan.folder), Some(Watching::Unwatched)) {
            self.start_watching(scan.folder.clone());
        }
        self.start_scan(scan);
    }

    fn start_scan(&mut self, scan: Scan) {
        self.scans += 1;
        let id = self.scans;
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

    /// When the running scan is set aside unless it comes back from its
    /// folder first; `None` while it waits for the writer.
    pub(super) fn stall_due(&self) -> Option<Instant> {
        let last = self.running.as_ref()?.alive.last()?;
        Some(last + self.stall_deadline)
    }

    /// Sets the running scan aside if it has stalled, and queues it again
    /// for when its folder answers.
    pub(super) fn abandon_stalled(&mut self) {
        if !self.stall_due().is_some_and(|due| due <= Instant::now()) {
            return;
        }
        let Some(scan) = self.abandon() else {
            return;
        };
        tracing::warn!(dir = %scan.dir.display(), "scan stopped answering; set aside");
        if let Some(reach) = self.reach.get_mut(&scan.folder) {
            reach.answered = None;
        }
        self.enqueue(&scan.folder, &scan.dir, scan.mode, scan.watched);
    }

    /// Stops waiting for the running scan, whose thread may be stuck in a
    /// call into its folder that can't be interrupted. The writer refuses
    /// its writes before the next scan starts.
    pub(super) fn abandon(&mut self) -> Option<Scan> {
        let Running { id, scan, stop, .. } = self.running.take()?;
        stop.store(true, Ordering::Relaxed);
        self.abandoned.insert(id, scan.folder.clone());
        self.send_write(Write::Abandon(id));
        Some(scan)
    }

    pub(super) fn scanned(
        &mut self,
        id: u64,
        scanned: lune_core::Result<ScanReport>,
        took: Duration,
    ) {
        if self.abandoned.remove(&id).is_some() {
            return;
        }
        let Some(Running { scan, .. }) = self.running.take_if(|running| running.id == id) else {
            return;
        };
        if scan.dir == scan.folder {
            self.rescans
                .insert(scan.folder.clone(), (self.now)() + RESCAN_EVERY);
        }
        let report = match scanned {
            Ok(report) => report,
            // A folder that is gone (e.g. an unmounted drive) keeps its
            // tracks until it is removed from the list.
            Err(err) => {
                tracing::warn!(%err, dir = %scan.dir.display(), "could not scan");
                return;
            }
        };
        let changed = library_changed(&report);
        if merge_left_out(&mut self.left_out, report) {
            self.publish_left_out();
        }
        if scan.dir == scan.folder {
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
            self.publish_due
                .get_or_insert_with(|| Instant::now() + self.publish_delay);
        } else if changed || (!scan.watched && self.publish_due.is_some()) {
            self.publish_library();
        }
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

fn library_changed(report: &ScanReport) -> bool {
    report.added + report.updated + report.missing + report.restored + report.dated + report.removed
        > 0
}

#[cfg(test)]
#[path = "../../tests/services/library/scans_test.rs"]
mod tests;
