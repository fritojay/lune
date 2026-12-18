//! Cover thumbnails for the UI. [`Covers::path`] never blocks: an unknown
//! cover is queued for background workers, and subscribers are told when it
//! is ready. The most recent requests are served first, so the covers in
//! view after a fast scroll appear before ones scrolled past.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::services::library::connections;
use crate::services::ui_thread::UiThread;

/// Longest side, in pixels: album covers are 160 logical pixels, and this
/// keeps them sharp on 2x displays. The now-playing cover can be larger, so
/// it is slightly soft there.
pub const THUMBNAIL_SIZE: u32 = 320;
const WORKERS: usize = 2;
/// Requests kept waiting. Older ones are dropped: after a fast scroll they
/// are covers no longer in view, and are asked for again if they come back.
const MAX_PENDING: usize = 256;

type Listener = Arc<dyn Fn(i64) + Send + Sync>;

pub struct Covers {
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    /// `None`: the cover couldn't be made, so it isn't retried this session.
    done: HashMap<i64, Option<PathBuf>>,
    /// Made before the library last changed, so made again on the next
    /// request; meanwhile it is still shown, so covers don't blink.
    stale: HashSet<i64>,
    queued: HashSet<i64>,
    pending: VecDeque<i64>,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
}

/// A cover listener, which hears of finished covers until this is dropped.
#[must_use = "dropping it stops the listener: `detach` keeps it for good"]
pub struct Subscription {
    covers: Arc<Covers>,
    id: Option<u64>,
}

impl Subscription {
    /// Keeps the listener for as long as the app runs.
    pub fn detach(mut self) {
        self.id = None;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.covers
                .lock()
                .listeners
                .retain(|(heard, _)| *heard != id);
        }
    }
}

impl Covers {
    pub fn start<M>(workers: usize, make: impl Fn() -> M + Send + Sync + 'static) -> Arc<Self>
    where
        M: FnMut(i64) -> Option<PathBuf>,
    {
        let covers = Arc::new(Self {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let make = Arc::new(make);
        for n in 0..workers {
            let covers = Arc::clone(&covers);
            let make = Arc::clone(&make);
            let spawned = std::thread::Builder::new()
                .name(format!("lune-covers-{n}"))
                .spawn(move || covers.work(make()));
            if let Err(err) = spawned {
                tracing::error!(%err, "could not start a cover worker");
            }
        }
        covers
    }

    /// The thumbnail of `art_id` if it is ready; otherwise queues it.
    pub fn path(&self, art_id: i64) -> Option<PathBuf> {
        let mut state = self.lock();
        let done = state.done.get(&art_id).cloned();
        if done.is_none() || state.stale.remove(&art_id) {
            self.queue(&mut state, art_id);
        }
        done.flatten()
    }

    fn queue(&self, state: &mut State, art_id: i64) {
        if state.queued.insert(art_id) {
            state.pending.push_back(art_id);
            if state.pending.len() > MAX_PENDING
                && let Some(oldest) = state.pending.pop_front()
            {
                state.queued.remove(&oldest);
                // A stale cover dropped unmade is still stale.
                if state.done.contains_key(&oldest) {
                    state.stale.insert(oldest);
                }
            }
            self.wake.notify_one();
        }
    }

    /// After a rescan a cover id may name a different image, so each cover
    /// is made again when next asked for. Failures are retried at once.
    pub fn forget(&self) {
        let mut state = self.lock();
        state.done.retain(|_, path| path.is_some());
        state.stale = state.done.keys().copied().collect();
    }

    /// `listener` is called from a worker thread with each finished cover id.
    pub fn subscribe(
        self: &Arc<Self>,
        listener: impl Fn(i64) + Send + Sync + 'static,
    ) -> Subscription {
        let mut state = self.lock();
        let id = state.next_listener;
        state.next_listener += 1;
        state.listeners.push((id, Arc::new(listener)));
        Subscription {
            covers: Arc::clone(self),
            id: Some(id),
        }
    }

    fn work(&self, mut make: impl FnMut(i64) -> Option<PathBuf>) {
        loop {
            let art_id = {
                let mut state = self.lock();
                loop {
                    if let Some(id) = state.pending.pop_back() {
                        break id;
                    }
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let path = make(art_id);
            // Called without the lock held, so a listener may call `path`.
            let listeners = {
                let mut state = self.lock();
                state.queued.remove(&art_id);
                state.done.insert(art_id, path);
                state.listeners.clone()
            };
            for (_, listener) in &listeners {
                listener(art_id);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Plain maps; a panic elsewhere can't leave them inconsistent.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The rows of a model showing each cover, so a finished cover updates only
/// those.
pub type CoverRows = HashMap<i64, Vec<usize>>;

/// For each cover in `covers` (one entry per model row), the rows showing it.
pub fn rows_by_cover(covers: impl IntoIterator<Item = Option<i64>>) -> CoverRows {
    let mut rows: CoverRows = HashMap::new();
    for (row, art_id) in covers.into_iter().enumerate() {
        if let Some(art_id) = art_id {
            rows.entry(art_id).or_default().push(row);
        }
    }
    rows
}

/// Calls `ready` with the object behind `ui` and each finished cover id.
pub fn on_ready<T: 'static>(
    ui: impl UiThread<T>,
    ready: impl Fn(&mut T, i64) + Copy + Send + Sync + 'static,
) -> Subscription {
    covers().subscribe(move |art_id| ui.invoke(move |object| ready(object, art_id)))
}

/// The app's cover cache, reading the library at the configured path.
pub fn covers() -> &'static Arc<Covers> {
    static COVERS: OnceLock<Arc<Covers>> = OnceLock::new();
    COVERS.get_or_init(|| {
        let dir = crate::config().thumbnail_dir.clone();
        Covers::start(WORKERS, move || {
            let library = connections::open("Covers are unavailable");
            let dir = dir.clone();
            move |art_id| {
                library
                    .as_ref()?
                    .thumbnail(art_id, &dir, THUMBNAIL_SIZE)
                    .map_err(|err| tracing::warn!(%err, art_id, "no thumbnail"))
                    .ok()
                    .flatten()
            }
        })
    })
}

#[cfg(test)]
#[path = "../tests/services/covers_test.rs"]
mod tests;
