//! State shared by the UI objects. QML creates those objects without
//! constructor arguments, so what they share lives here: the catalog and
//! current view (UI thread only), and the queue (shared with the output
//! buffer handler thread through [`EngineQueue`]). Objects that show it
//! subscribe to its [`Change`]s with [`on_change`].
//!
//! This file holds the UI thread's state and its notifications. The rest is
//! split by the threads that use it: the [`playlists`] (UI thread), the
//! [`queue`] (UI and the engine's buffer thread), [`saves`] (saved on the
//! library writer's thread), and [`errors`] (any thread). All of it is
//! re-exported here, so callers use `session::` alone.

mod errors;
mod playlists;
mod queue;
mod saves;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use lune_core::{
    BrowseState, Catalog, LeftOut, ListId, MissingTrack, Playlist, SortColumn, View, WindowState,
};

pub use self::errors::{report_error, subscribe_errors};
pub use self::playlists::{
    create_playlist, edit_playlists, forget_tracks, listed, load_playlists, playlists,
    playlists_loaded,
};
pub use self::queue::{EngineQueue, entry, lock_queue, queue_edited, set_gain_source};
pub use self::saves::{Save, Saver, finish_saving, save, set_writes};
use crate::services::ui_thread::UiThread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The library loaded or changed.
    Catalog,
    /// [`view`] shows something else, from its start.
    View,
    /// [`view`] is the same selection with the library changed underneath
    /// (a rescan), so the list keeps its position.
    ViewRefreshed,
    Missing,
    /// [`left_out`] changed.
    LeftOut,
    Playlists,
    /// Its contents, order, or shuffle. The current item is `Player.queueIndex`.
    Queue,
    /// [`forget_tracks`] took tracks out of the queue: the player tells the
    /// engine and saves it, as after its own edits.
    QueueForgot,
    Played,
    Browse,
    Columns,
    OutputDevice,
    Gapless,
    ReplayGain,
    Folders,
    NowPlaying,
}

#[derive(Default)]
struct UiState {
    catalog: Option<Rc<Catalog>>,
    view: Rc<View>,
    missing: Rc<Vec<MissingTrack>>,
    left_out: Arc<Vec<LeftOut>>,
    playlists: Rc<Vec<Playlist>>,
    /// For the next new playlist; `None` until the playlists have loaded.
    unused_playlist_id: Option<ListId>,
    browse: Option<BrowseState>,
    hidden_columns: Option<BTreeSet<SortColumn>>,
    /// The level (0.0 to 1.0) and whether it is muted.
    volume: Option<(f64, bool)>,
    has_folders: bool,
    now_playing: Option<i64>,
    listeners: Vec<Listener>,
    next_listener: u64,
}

thread_local! {
    // Only the getters and setters below touch it, and none of them calls
    // into Qt while it is borrowed (Qt can call back into a model).
    static UI: RefCell<UiState> = RefCell::default();
}

pub fn catalog() -> Option<Rc<Catalog>> {
    UI.with_borrow(|ui| ui.catalog.clone())
}

pub fn set_catalog(catalog: Catalog) {
    UI.with_borrow_mut(|ui| ui.catalog = Some(Rc::new(catalog)));
    notify(Change::Catalog);
}

pub fn missing() -> Rc<Vec<MissingTrack>> {
    UI.with_borrow(|ui| Rc::clone(&ui.missing))
}

pub fn set_missing(tracks: Vec<MissingTrack>) {
    UI.with_borrow_mut(|ui| ui.missing = Rc::new(tracks));
    notify(Change::Missing);
}

/// What the scans saw but didn't add, shared with the library thread.
pub fn left_out() -> Arc<Vec<LeftOut>> {
    UI.with_borrow(|ui| Arc::clone(&ui.left_out))
}

pub fn set_left_out(files: Arc<Vec<LeftOut>>) {
    UI.with_borrow_mut(|ui| ui.left_out = files);
    notify(Change::LeftOut);
}

/// The main pane's track list: what a double-click puts in the queue.
pub fn view() -> Rc<View> {
    UI.with_borrow(|ui| Rc::clone(&ui.view))
}

pub fn set_view(view: View, reset: bool) {
    UI.with_borrow_mut(|ui| ui.view = Rc::new(view));
    notify(if reset {
        Change::View
    } else {
        Change::ViewRefreshed
    });
}

/// The window as the last run left it. `--bench` always starts from the
/// defaults, so its timings are comparable.
pub fn saved_window() -> &'static WindowState {
    static SAVED: OnceLock<WindowState> = OnceLock::new();
    SAVED.get_or_init(|| {
        let config = crate::config();
        if config.bench {
            return WindowState::default();
        }
        WindowState::load(&config.window_state_path).unwrap_or_else(|err| {
            tracing::warn!(%err, "the window opens with its default layout");
            WindowState::default()
        })
    })
}

/// What the main pane shows now; until the library loads, what it showed
/// in the last run.
pub fn browse() -> BrowseState {
    UI.with_borrow(|ui| ui.browse.clone())
        .unwrap_or_else(|| saved_window().browse.clone())
}

pub fn set_browse(browse: BrowseState) {
    let changed = UI.with_borrow_mut(|ui| ui.browse.replace(browse.clone()) != Some(browse));
    if changed {
        notify(Change::Browse);
    }
}

/// The main pane's hidden columns; until changed, as the last run left them.
pub fn hidden_columns() -> BTreeSet<SortColumn> {
    UI.with_borrow(|ui| ui.hidden_columns.clone())
        .unwrap_or_else(|| saved_window().hidden_columns.clone())
}

pub fn set_hidden_columns(hidden: BTreeSet<SortColumn>) {
    let changed =
        UI.with_borrow_mut(|ui| ui.hidden_columns.replace(hidden.clone()) != Some(hidden));
    if changed {
        notify(Change::Columns);
    }
}

/// The player's volume and mute; until changed, as the last run left them.
pub fn volume() -> (f64, bool) {
    UI.with_borrow(|ui| ui.volume).unwrap_or_else(|| {
        let saved = saved_window();
        let level = f64::from(saved.volume_percent) / f64::from(lune_core::MAX_VOLUME_PERCENT);
        (level, saved.muted)
    })
}

pub fn set_volume(level: f64, muted: bool) {
    UI.with_borrow_mut(|ui| ui.volume = Some((level, muted)));
}

/// Whether the library has any folders, as the library thread last said.
pub fn has_folders() -> bool {
    UI.with_borrow(|ui| ui.has_folders)
}

pub fn set_has_folders(has_folders: bool) {
    let changed =
        UI.with_borrow_mut(|ui| std::mem::replace(&mut ui.has_folders, has_folders) != has_folders);
    if changed {
        notify(Change::Folders);
    }
}

/// The track id of the queue's current track, which the views mark.
pub fn now_playing() -> Option<i64> {
    UI.with_borrow(|ui| ui.now_playing)
}

pub fn set_now_playing(track_id: Option<i64>) {
    let changed =
        UI.with_borrow_mut(|ui| std::mem::replace(&mut ui.now_playing, track_id) != track_id);
    if changed {
        notify(Change::NowPlaying);
    }
}

/// Playback of track `track_id` started: Recently Played changes now, and
/// the DB is updated in the background.
pub fn record_play(track_id: i64) {
    let at = SystemTime::now();
    if let Some(catalog) = catalog() {
        catalog.record_play(track_id, at);
    }
    save(Save::Play(track_id, at));
    notify(Change::Played);
}

pub fn output_device_changed() {
    notify(Change::OutputDevice);
}

pub fn gapless_changed() {
    notify(Change::Gapless);
}

pub fn replaygain_changed() {
    notify(Change::ReplayGain);
}

struct Listener {
    id: u64,
    change: Change,
    heard: Rc<dyn Fn()>,
}

/// A listener, which hears its changes until this is dropped.
#[must_use = "dropping it stops the listener: `detach` keeps it for good"]
pub struct Subscription(Option<u64>);

impl Subscription {
    /// Keeps the listener for as long as the app runs.
    pub fn detach(mut self) {
        self.0 = None;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(id) = self.0 {
            // Gone already when the thread is ending.
            let _ = UI.try_with(|ui| ui.borrow_mut().listeners.retain(|l| l.id != id));
        }
    }
}

pub fn subscribe(change: Change, listener: impl Fn() + 'static) -> Subscription {
    UI.with_borrow_mut(|ui| {
        let id = ui.next_listener;
        ui.next_listener += 1;
        ui.listeners.push(Listener {
            id,
            change,
            heard: Rc::new(listener),
        });
        Subscription(Some(id))
    })
}

/// Calls `changed` on `ui`'s object with each `change`. It is queued, so it
/// never runs inside another object's update.
pub fn on_change<T: 'static>(
    ui: impl UiThread<T>,
    change: Change,
    changed: fn(&mut T),
) -> Subscription {
    subscribe(change, move || ui.invoke(changed))
}

fn notify(change: Change) {
    // Cloned so a listener can use the state, or subscribe, while it runs.
    let listeners: Vec<_> = UI.with_borrow(|ui| {
        ui.listeners
            .iter()
            .filter(|listener| listener.change == change)
            .map(|listener| Rc::clone(&listener.heard))
            .collect()
    });
    for listener in listeners {
        listener();
    }
}

#[cfg(test)]
#[path = "../../tests/services/session/mod_test.rs"]
mod tests;
