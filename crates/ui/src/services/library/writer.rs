//! The library writer: the one thread, and the one connection, that writes
//! the library, so writes never wait on SQLite's lock for one another. Saves
//! and removing unavailable tracks go ahead of scan writes, so they wait for
//! one scan batch at most. A scan writes one batch at a time and waits for
//! it, which keeps its writes from piling up.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use lune_core::{CoreError, Library, ScanApplied, ScanMode, ScanWrite};

use super::Event;
use crate::services::errors::Errors;
use crate::services::saves::{Save, Saver};

pub enum Write {
    /// Saved only where it is under a library folder, so a scan of a removed
    /// folder can't add its tracks back after they are pruned, and only for
    /// a scan not abandoned.
    Scan {
        scan: u64,
        write: ScanWrite,
        reply: Sender<lune_core::Result<ScanApplied>>,
    },
    /// The library folders from now on, and the roots their scans write
    /// under: each folder as configured and with links resolved, as the
    /// library thread last found them. The writer never reads the folders
    /// itself, so a network share that stops answering can't hold it up.
    Folders {
        folders: Vec<PathBuf>,
        roots: Vec<PathBuf>,
    },
    /// Forgets the scans of folders no longer listed, and removes the
    /// tracks under none of these roots, or none for `None` (a folder
    /// couldn't be reached); answered with [`Event::Pruned`].
    Prune(Option<Vec<PathBuf>>),
    /// Answered with [`Event::Recorded`].
    RecordScan {
        folder: PathBuf,
        at: SystemTime,
        mode: ScanMode,
        took: Duration,
    },
    /// Refuses the writes of this scan from now on, as its thread may still
    /// send them once its folder answers again; answered with
    /// [`Event::Abandoned`].
    Abandon(u64),
    /// Deletes these missing tracks, or all for `None`; answered with
    /// [`Event::Forgot`].
    ForgetMissing(Option<Vec<i64>>),
    Save(Save),
    /// Answered once the urgent writes sent before it, such as the saves,
    /// are done; bulk ones may still wait.
    Flush(Sender<()>),
}

impl Write {
    fn urgent(&self) -> bool {
        matches!(
            self,
            Self::Abandon(_) | Self::ForgetMissing(_) | Self::Save(_) | Self::Flush(_)
        )
    }
}

/// Where writes wait for the writer.
#[derive(Clone, Default)]
pub struct Writes(Arc<(Mutex<Lanes>, Condvar)>);

#[derive(Default)]
struct Lanes {
    urgent: VecDeque<Write>,
    bulk: VecDeque<Write>,
    closed: bool,
}

impl Writes {
    /// Dropped if the writes are closed.
    pub fn send(&self, write: Write) {
        let (lanes, ready) = &*self.0;
        let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
        if lanes.closed {
            return;
        }
        if write.urgent() {
            lanes.urgent.push_back(write);
        } else {
            lanes.bulk.push_back(write);
        }
        ready.notify_one();
    }

    /// Drops the writes waiting and any sent later, and ends the writer.
    pub fn close(&self) {
        let (lanes, ready) = &*self.0;
        let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
        lanes.closed = true;
        lanes.urgent.clear();
        lanes.bulk.clear();
        ready.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        let (lanes, _) = &*self.0;
        lanes.lock().unwrap_or_else(PoisonError::into_inner).closed
    }

    /// Waits until the urgent writes sent before it are done (see
    /// [`Write::Flush`]), or the writes are closed.
    pub fn flush(&self) {
        let (done, finished) = mpsc::channel();
        self.send(Write::Flush(done));
        let _ = finished.recv();
    }

    /// The next write, urgent ones first; `None` once closed.
    fn next(&self) -> Option<Write> {
        let (lanes, ready) = &*self.0;
        let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if lanes.closed {
                return None;
            }
            if let Some(write) = lanes.urgent.pop_front().or_else(|| lanes.bulk.pop_front()) {
                return Some(write);
            }
            lanes = ready.wait(lanes).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The saves waiting at the front of the urgent lane, so a burst is
    /// written as one.
    fn saves(&self) -> Vec<Save> {
        let (lanes, _) = &*self.0;
        let mut lanes = lanes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut saves = Vec::new();
        while let Some(Write::Save(_)) = lanes.urgent.front() {
            if let Some(Write::Save(save)) = lanes.urgent.pop_front() {
                saves.push(save);
            }
        }
        saves
    }
}

pub(super) fn spawn(library: Library, writes: Writes, events: Sender<Event>, errors: Errors) {
    let closed = CloseOnExit {
        writes: writes.clone(),
        events: events.clone(),
    };
    let spawned = std::thread::Builder::new()
        .name("lune-writer".into())
        .spawn(move || {
            let writes = closed.writes.clone();
            let _closed = closed;
            let mut writer = Writer {
                saver: Saver::new(&library, errors),
                library,
                folders: Vec::new(),
                roots: Vec::new(),
                abandoned: HashSet::new(),
                events,
            };
            while let Some(write) = writes.next() {
                writer.write(write, &writes);
            }
        });
    // A thread that can't start drops its closure, and `closed` with it.
    if let Err(err) = spawned {
        tracing::error!(%err, "could not start the library writer");
    }
}

/// Closes the writes and sends [`Event::WriterClosed`] when the writer ends,
/// even by panicking, or doesn't start, so no one waits for an answer that
/// can't come.
struct CloseOnExit {
    writes: Writes,
    events: Sender<Event>,
}

impl Drop for CloseOnExit {
    fn drop(&mut self) {
        self.writes.close();
        let _ = self.events.send(Event::WriterClosed);
    }
}

struct Writer {
    library: Library,
    saver: Saver,
    folders: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    abandoned: HashSet<u64>,
    events: Sender<Event>,
}

impl Writer {
    fn write(&mut self, write: Write, writes: &Writes) {
        match write {
            Write::Scan {
                scan,
                mut write,
                reply,
            } => {
                let applied = if self.abandoned.contains(&scan) {
                    Err(CoreError::Closed)
                } else {
                    write.retain_within(&self.roots);
                    self.library.apply_scan_write(write)
                };
                let _ = reply.send(applied);
            }
            Write::Abandon(scan) => {
                self.abandoned.insert(scan);
                let _ = self.events.send(Event::Abandoned);
            }
            Write::Folders { folders, roots } => {
                self.folders = folders;
                self.roots = roots;
            }
            Write::Prune(roots) => {
                let pruned = self.library.prune(&self.folders, roots.as_deref());
                let _ = self.events.send(Event::Pruned(pruned));
            }
            Write::RecordScan {
                folder,
                at,
                mode,
                took,
            } => {
                let recorded = if self.folders.contains(&folder) {
                    self.library.record_folder_scan(&folder, at, mode, took)
                } else {
                    Ok(())
                };
                let _ = self.events.send(Event::Recorded(recorded));
            }
            Write::ForgetMissing(ids) => {
                let forgot = match ids {
                    Some(ids) => self.library.forget_missing(&ids),
                    None => self.library.forget_all_missing(),
                };
                let _ = self.events.send(Event::Forgot(forgot));
            }
            Write::Save(save) => {
                let mut batch = vec![save];
                batch.extend(writes.saves());
                self.saver.write(&mut self.library, &batch);
            }
            Write::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/writer_test.rs"]
mod tests;
