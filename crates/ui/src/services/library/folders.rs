//! The library folders: the list, and for each folder whether it answers,
//! its watcher, and when it is due a rescan. Folders are watched and probed
//! on threads of their own, as a call into a network share that stopped
//! answering can block for good.

use std::collections::HashSet;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};

use lune_core::FolderWatcher;

use super::{Event, Probe, RESCAN_EVERY, Resolve, Watch, WatchSetup};

/// How long a folder's probe has to answer before the folder counts as not
/// answering: its scans wait, and a prune removes nothing. Also how long a
/// probe's answer is trusted when a scan starts.
const PROBE_DEADLINE: Duration = Duration::from_secs(5);

/// The longest the thread sleeps before checking the clock again. The wait is
/// on a monotonic clock, which may not count time the computer was asleep, so
/// the due time is checked against the wall clock.
const MAX_WAIT: Duration = Duration::from_secs(60 * 60);

pub(super) struct Folders {
    listed: Vec<Listed>,
    probes: u64,
    setups: u64,
    watch: Watch,
    resolve: Resolve,
    events: Sender<Event>,
}

/// A library folder. Dropping it stops watching it.
struct Listed {
    path: PathBuf,
    reach: Reach,
    watching: Watching,
    /// [`RESCAN_EVERY`] after its last scan of the whole folder.
    rescan_at: SystemTime,
}

enum Watching {
    /// Set up on a thread of its own, which sends a [`WatchSetup`] with
    /// this id. A setup whose id isn't its folder's is dropped.
    SettingUp(u64),
    /// Watching stops when it is dropped.
    Watched { _watcher: FolderWatcher },
    /// Tried again before the folder's next scan, if it is there then.
    Unwatched,
}

/// What a folder's probes found.
#[derive(Default)]
struct Reach {
    probing: Option<(u64, Instant)>,
    /// When the last probe answered, and whether it found the folder.
    answered: Option<(Instant, bool)>,
    /// Where the folder's links led when a probe last found it.
    resolved: Option<PathBuf>,
}

impl Reach {
    fn overdue(&self, now: Instant) -> bool {
        self.probing
            .is_some_and(|(_, started)| now.duration_since(started) >= PROBE_DEADLINE)
    }

    /// Found by a probe that answered within [`PROBE_DEADLINE`].
    fn fresh(&self, now: Instant) -> bool {
        matches!(self.answered, Some((at, true)) if now.duration_since(at) < PROBE_DEADLINE)
    }

    fn found(&self) -> bool {
        self.probing.is_none() && matches!(self.answered, Some((_, true)))
    }
}

/// What a folder's probe says of it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Probed {
    Found,
    Unavailable(PathBuf),
}

/// What the probes say of the folders together.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reachable {
    /// Some may still answer in time.
    Waiting,
    /// This one is unavailable or not answering.
    Missing(PathBuf),
    All,
}

impl Folders {
    pub(super) fn new(watch: Watch, resolve: Resolve, events: Sender<Event>) -> Self {
        Self {
            listed: Vec::new(),
            probes: 0,
            setups: 0,
            watch,
            resolve,
            events,
        }
    }

    pub(super) fn paths(&self) -> Vec<PathBuf> {
        self.listed.iter().map(|f| f.path.clone()).collect()
    }

    pub(super) fn contains(&self, folder: &Path) -> bool {
        self.get(folder).is_some()
    }

    fn get(&self, folder: &Path) -> Option<&Listed> {
        self.listed.iter().find(|f| f.path == folder)
    }

    fn get_mut(&mut self, folder: &Path) -> Option<&mut Listed> {
        self.listed.iter_mut().find(|f| f.path == folder)
    }

    /// Lists `paths`, keeping what is known of the ones already listed. Ones
    /// not listed before are due a rescan [`RESCAN_EVERY`] after `now`.
    pub(super) fn list(&mut self, mut paths: Vec<PathBuf>, now: SystemTime) {
        // A settings file edited by hand can repeat one.
        let mut seen = HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        let mut before = std::mem::take(&mut self.listed);
        self.listed = paths
            .into_iter()
            .map(|path| match before.iter().position(|f| f.path == path) {
                Some(known) => before.swap_remove(known),
                None => Listed {
                    path,
                    reach: Reach::default(),
                    watching: Watching::Unwatched,
                    rescan_at: now + RESCAN_EVERY,
                },
            })
            .collect();
    }

    /// Lists `folder` in place of the ones inside it. Returns false if a
    /// listed one already covers it.
    pub(super) fn add(&mut self, folder: PathBuf, now: SystemTime) -> bool {
        let mut paths = self.paths();
        let added = lune_core::add_folder(&mut paths, folder);
        if added {
            self.list(paths, now);
        }
        added
    }

    /// Returns false if it isn't listed.
    pub(super) fn remove(&mut self, folder: &Path) -> bool {
        let before = self.listed.len();
        self.listed.retain(|f| f.path != folder);
        self.listed.len() != before
    }

    /// The roots the folders' scans write under: each folder as configured,
    /// and where its links led when a probe last found it.
    pub(super) fn roots(&self) -> Vec<PathBuf> {
        self.listed
            .iter()
            .flat_map(|f| iter::once(f.path.clone()).chain(f.reach.resolved.clone()))
            .collect()
    }

    /// Resolves `folder` on a thread of its own, which sends
    /// [`Event::Probed`], unless a probe of it is running.
    pub(super) fn probe(&mut self, folder: &Path) {
        let Some(listed) = self.listed.iter_mut().find(|f| f.path == folder) else {
            return;
        };
        if listed.reach.probing.is_some() {
            return;
        }
        self.probes += 1;
        let id = self.probes;
        let (resolve, events) = (Arc::clone(&self.resolve), self.events.clone());
        let probed = folder.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("lune-probe".into())
            .spawn(move || {
                let result = resolve(&probed);
                let _ = events.send(Event::Probed(Probe {
                    folder: probed,
                    id,
                    result,
                }));
            });
        match spawned {
            Ok(_) => listed.reach.probing = Some((id, Instant::now())),
            Err(err) => {
                tracing::warn!(%err, folder = %folder.display(), "could not probe folder");
                listed.reach.answered = Some((Instant::now(), false));
            }
        }
    }

    /// Takes a probe's answer. `None` for a probe of a removed folder, or
    /// one the folder was added again after.
    pub(super) fn probed(&mut self, probe: Probe) -> Option<Probed> {
        let reach = &mut self.get_mut(&probe.folder)?.reach;
        if !matches!(reach.probing, Some((id, _)) if id == probe.id) {
            return None;
        }
        reach.probing = None;
        reach.answered = Some((Instant::now(), probe.result.is_ok()));
        match probe.result {
            Ok(resolved) => {
                reach.resolved = Some(resolved);
                Some(Probed::Found)
            }
            Err(err) => {
                tracing::warn!(%err, folder = %probe.folder.display(), "folder unavailable");
                Some(Probed::Unavailable(probe.folder))
            }
        }
    }

    /// Whether a probe just found `folder`.
    pub(super) fn answers(&self, folder: &Path, now: Instant) -> bool {
        self.get(folder).is_some_and(|f| f.reach.fresh(now))
    }

    /// Whether `folder` has kept a probe waiting past its deadline.
    pub(super) fn overdue(&self, folder: &Path, now: Instant) -> bool {
        self.get(folder).is_some_and(|f| f.reach.overdue(now))
    }

    /// Doesn't trust the last probe of `folder` any longer.
    pub(super) fn stopped_answering(&mut self, folder: &Path) {
        if let Some(listed) = self.get_mut(folder) {
            listed.reach.answered = None;
        }
    }

    pub(super) fn reachable(&self, now: Instant) -> Reachable {
        let waiting = |f: &Listed| f.reach.probing.is_some() && !f.reach.overdue(now);
        if self.listed.iter().any(waiting) {
            return Reachable::Waiting;
        }
        match self.listed.iter().find(|f| !f.reach.found()) {
            Some(missing) => Reachable::Missing(missing.path.clone()),
            None => Reachable::All,
        }
    }

    /// When the next running probe is overdue.
    pub(super) fn probe_due(&self, now: Instant) -> Option<Instant> {
        self.listed
            .iter()
            .filter_map(|f| f.reach.probing)
            .map(|(_, started)| started + PROBE_DEADLINE)
            .filter(|&due| due >= now)
            .min()
    }

    /// Watches `folder`, on a thread of its own until it is set up, which
    /// sends [`Event::Watched`]: that walks every directory on Linux, which
    /// takes minutes on a large network share and can't be stopped midway. A
    /// folder removed meanwhile drops it once it is done.
    pub(super) fn start_watching(&mut self, folder: &Path) {
        let Some(listed) = self.listed.iter_mut().find(|f| f.path == folder) else {
            return;
        };
        self.setups += 1;
        let id = self.setups;
        let (watch, events) = (Arc::clone(&self.watch), self.events.clone());
        let watched = folder.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("lune-watch-setup".into())
            .spawn(move || {
                let (folder, changes) = (watched.clone(), events.clone());
                let changed = Box::new(move |dirs| {
                    let _ = changes.send(Event::Changed {
                        folder: folder.clone(),
                        dirs,
                    });
                });
                let result = watch(&watched, changed);
                let _ = events.send(Event::Watched(WatchSetup {
                    folder: watched,
                    id,
                    result,
                }));
            });
        listed.watching = match spawned {
            Ok(_) => Watching::SettingUp(id),
            Err(err) => {
                tracing::warn!(%err, folder = %folder.display(), "could not start watching");
                Watching::Unwatched
            }
        };
    }

    /// Takes a finished watch setup. Returns the folder if it is watched
    /// from now on; the watcher of a removed folder is dropped.
    pub(super) fn watched(&mut self, setup: WatchSetup) -> Option<PathBuf> {
        let listed = self.get_mut(&setup.folder)?;
        if !matches!(listed.watching, Watching::SettingUp(id) if id == setup.id) {
            return None;
        }
        match setup.result {
            Ok(watcher) => {
                listed.watching = Watching::Watched { _watcher: watcher };
                Some(setup.folder)
            }
            Err(err) => {
                tracing::warn!(%err, folder = %setup.folder.display(), "not watching folder");
                listed.watching = Watching::Unwatched;
                None
            }
        }
    }

    pub(super) fn unwatched(&self, folder: &Path) -> bool {
        self.get(folder)
            .is_some_and(|f| matches!(f.watching, Watching::Unwatched))
    }

    /// A folder whose watching is still being set up.
    pub(super) fn setting_up(&self) -> Option<&Path> {
        self.listed
            .iter()
            .find(|f| matches!(f.watching, Watching::SettingUp(_)))
            .map(|f| f.path.as_path())
    }

    /// `folder` was scanned whole, so its next rescan is [`RESCAN_EVERY`]
    /// after `now`.
    pub(super) fn scanned(&mut self, folder: &Path, now: SystemTime) {
        if let Some(listed) = self.get_mut(folder) {
            listed.rescan_at = now + RESCAN_EVERY;
        }
    }

    /// The folders due a rescan, which are due the next one
    /// [`RESCAN_EVERY`] after `now`.
    pub(super) fn take_due_rescans(&mut self, now: SystemTime) -> Vec<PathBuf> {
        self.listed
            .iter_mut()
            .filter(|f| rescan_wait(f.rescan_at, now).is_none())
            .map(|f| {
                f.rescan_at = now + RESCAN_EVERY;
                f.path.clone()
            })
            .collect()
    }

    /// How long until a folder may be due a rescan.
    pub(super) fn next_rescan(&self, now: SystemTime) -> Duration {
        self.listed
            .iter()
            .filter_map(|f| rescan_wait(f.rescan_at, now))
            .min()
            .unwrap_or(MAX_WAIT)
    }
}

/// How long to wait for a rescan due at `due`, or `None` if it is due now.
fn rescan_wait(due: SystemTime, now: SystemTime) -> Option<Duration> {
    match due.duration_since(now) {
        Ok(left) if !left.is_zero() => Some(left.min(MAX_WAIT)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/folders_test.rs"]
mod tests;
