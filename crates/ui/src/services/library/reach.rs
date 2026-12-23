//! Watching each folder and probing whether it answers, each on a thread of
//! its own, as a call into a network share that stopped answering can block
//! for good.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lune_core::{FolderWatcher, ScanMode};

use super::coordinator::Coordinator;
use super::status::watch_status;
use super::{Event, Probe, Update, WatchSetup};

/// How long a folder's probe has to answer before the folder counts as not
/// answering: its scans wait, and a prune removes nothing. Also how long a
/// probe's answer is trusted when a scan starts.
pub(super) const PROBE_DEADLINE: Duration = Duration::from_secs(5);

pub(super) enum Watching {
    /// Set up on a thread of its own, which sends a [`WatchSetup`] with
    /// this id. A setup whose id isn't its folder's is dropped.
    SettingUp(u64),
    /// Watching stops when it is dropped.
    Watched { _watcher: FolderWatcher },
    /// Tried again before the folder's next scan, if it is there then.
    Unwatched,
}

/// What a folder's probes found. Only probes read the folder, each on a
/// thread of its own, as a call into a network share that stopped answering
/// can block for good.
#[derive(Default)]
pub(super) struct Reach {
    pub(super) probing: Option<(u64, Instant)>,
    /// When the last probe answered, and whether it found the folder.
    pub(super) answered: Option<(Instant, bool)>,
    /// Where the folder's links led when a probe last found it.
    pub(super) resolved: Option<PathBuf>,
}

impl Reach {
    pub(super) fn overdue(&self, now: Instant) -> bool {
        self.probing
            .is_some_and(|(_, started)| now.duration_since(started) >= PROBE_DEADLINE)
    }

    /// Found by a probe that answered within [`PROBE_DEADLINE`].
    pub(super) fn fresh(&self, now: Instant) -> bool {
        matches!(self.answered, Some((at, true)) if now.duration_since(at) < PROBE_DEADLINE)
    }

    pub(super) fn found(&self) -> bool {
        self.probing.is_none() && matches!(self.answered, Some((_, true)))
    }
}

impl Coordinator {
    /// Resolves `folder` on a thread of its own, unless a probe of it is
    /// running.
    pub(super) fn probe(&mut self, folder: &Path) {
        if self
            .reach
            .get(folder)
            .is_none_or(|reach| reach.probing.is_some())
        {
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
        let Some(reach) = self.reach.get_mut(folder) else {
            return;
        };
        match spawned {
            Ok(_) => reach.probing = Some((id, Instant::now())),
            Err(err) => {
                tracing::warn!(%err, folder = %folder.display(), "could not probe folder");
                reach.answered = Some((Instant::now(), false));
            }
        }
    }

    pub(super) fn probed(&mut self, probe: Probe) {
        let Some(reach) = self.reach.get_mut(&probe.folder) else {
            return;
        };
        // A probe of a removed folder, or one the folder was added again
        // after, is dropped.
        if !matches!(reach.probing, Some((id, _)) if id == probe.id) {
            return;
        }
        reach.probing = None;
        let found = probe.result.is_ok();
        reach.answered = Some((Instant::now(), found));
        match probe.result {
            Ok(resolved) => {
                reach.resolved = Some(resolved);
                self.send_folders();
            }
            // A folder that is gone (e.g. an unmounted drive) keeps its
            // tracks until it is removed from the list.
            Err(err) => {
                tracing::warn!(%err, folder = %probe.folder.display(), "folder unavailable");
                self.queue.retain(|scan| scan.folder != probe.folder);
            }
        }
        self.try_prune();
    }

    pub(super) fn start_watching(&mut self, folder: PathBuf) {
        // Watching walks every directory on Linux, which takes minutes on a
        // large network share and can't be stopped midway, so it runs on a
        // thread of its own, and a folder removed meanwhile drops it once it
        // is done.
        (self.notify)(Update::Status(Some(watch_status(&folder))));
        self.setups += 1;
        let id = self.setups;
        let (watch, events) = (Arc::clone(&self.watch), self.events.clone());
        let watched = folder.clone();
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
        let watching = match spawned {
            Ok(_) => Watching::SettingUp(id),
            Err(err) => {
                tracing::warn!(%err, folder = %folder.display(), "could not start watching");
                Watching::Unwatched
            }
        };
        self.watching.insert(folder, watching);
    }

    pub(super) fn watched(&mut self, setup: WatchSetup) {
        let current = matches!(
            self.watching.get(&setup.folder),
            Some(Watching::SettingUp(id)) if *id == setup.id
        );
        // Dropping the watcher of a removed folder stops it.
        if !current {
            return;
        }
        match setup.result {
            Ok(watcher) => {
                self.watching.insert(
                    setup.folder.clone(),
                    Watching::Watched { _watcher: watcher },
                );
                // A change in a directory scanned before its watch was added
                // was seen by neither.
                self.enqueue(&setup.folder, &setup.folder, ScanMode::Quick, true);
            }
            Err(err) => {
                tracing::warn!(%err, folder = %setup.folder.display(), "not watching folder");
                self.watching.insert(setup.folder, Watching::Unwatched);
            }
        }
    }
}
