//! The app without its window: [`Lune`] owns every part and all the state
//! they share. The views read the parts, and change them only through it.

use std::collections::HashSet;
use std::path::Path;

use lune_core::{ListId, SortColumn, Source, TrackRef, WindowState};

use crate::config::Config;
use crate::services::Services;
use crate::services::changes::Change;
use crate::services::library::{Options, StartupScan, Update};
use crate::services::selection::{Selection, TrackSource};
use crate::services::settings::Store;
use crate::services::ui_thread::{AnyUiThread, Part, UiThread};
use crate::state::browser::Browser;
use crate::state::collection::Collection;
use crate::state::player::{Player, Shown};
use crate::state::playlists::Import;
use crate::state::preferences::Preferences;
use crate::state::sources::Tab;
use crate::state::window_layout::{Window, pixels};

/// The only place that connects the parts: none of them changes another.
pub struct Lune {
    config: Config,
    /// As the last run left it.
    window: WindowState,
    services: Services,
    preferences: Preferences,
    collection: Collection,
    browser: Browser,
    player: Player,
    /// The last error, until it is dismissed.
    error: Option<String>,
    /// The player as [`Self::take_changes`] last found it.
    shown: Shown,
    /// Set by [`Self::start`].
    ui: Option<AnyUiThread<Self>>,
}

impl Lune {
    /// Loads the settings and the last run's window. The library and the
    /// audio output wait for [`Self::start`].
    pub fn new(config: Config) -> Self {
        let window = WindowState::load(&config.window_state_path).unwrap_or_else(|err| {
            tracing::warn!(%err, "the window opens with its default layout");
            WindowState::default()
        });
        let services = Services::new(&config);
        let mut preferences = Preferences::new(Store::load(config.config_path.clone()));
        let player = Player::new(&window, preferences.settings(), services.clone());
        Self {
            error: preferences.take_load_error(),
            collection: Collection::new(services.clone()),
            browser: Browser::new(&window, services.changes.clone()),
            shown: player.shown().clone(),
            player,
            preferences,
            services,
            window,
            config,
            ui: None,
        }
    }

    /// Loads the library, opens the audio output, and starts the threads that
    /// follow them, which call back on `ui`.
    pub fn start(&mut self, ui: impl UiThread<Self>) {
        let ui = AnyUiThread::new(ui);
        self.ui = Some(ui.clone());
        let errors = ui.clone();
        self.services.errors.listen(move |message| {
            let message = message.to_owned();
            errors.invoke(move |lune| lune.show_error(message));
        });
        let settings = self.preferences.settings();
        let options = Options {
            db_path: self.config.db_path.clone(),
            folders: self.preferences.startup_folders(),
            thumbnail_dir: Some(self.config.thumbnail_dir.clone()),
            startup_scan: StartupScan::from_settings(settings),
            sort_order: settings.sort_order,
            errors: self.services.errors.clone(),
        };
        let updates = ui.clone();
        self.collection.start(options, move |update| {
            updates.invoke(move |lune| lune.apply(update));
        });
        self.refresh_output_devices();
        self.player.start(Part::new(
            ui.clone(),
            |lune: &mut Self| &mut lune.player,
            Self::record_plays,
        ));
        self.browser
            .start_search(&self.services, ui.clone(), Self::searched);
        let covers = self.services.covers.subscribe(move |art_id| {
            ui.invoke(move |lune| {
                lune.player.cover_ready(art_id);
                lune.services.changes.add(Change::Covers);
            });
        });
        covers.detach();
    }

    /// Saves the window, unless it never opened, and the queue's position,
    /// and waits for all saves.
    pub fn quit(&self, window: Option<&Window>) {
        if let Some(window) = window {
            let state = window.state(&self.browser, &self.player);
            if let Err(err) = state.save(&self.config.window_state_path) {
                tracing::warn!(%err, "the window layout was not saved");
            }
        }
        // Before the library loads, the queue in memory is empty, not the saved one.
        if self.collection.catalog().is_some() {
            self.player.save_position();
        }
        self.services.saves.finish();
    }

    /// What changed since the last call.
    pub fn take_changes(&mut self) -> Vec<Change> {
        let mut changes = self.services.changes.take();
        let shown = self.player.shown();
        if let Some(change) = self.shown.change_to(shown) {
            self.shown = shown.clone();
            changes.push(change);
        }
        changes
    }

    /// The window as the last run left it.
    pub fn saved_window(&self) -> &WindowState {
        &self.window
    }

    /// The saved window fitted to the screen (`WindowState::fitted`).
    pub fn fitted_window(
        &self,
        available_width: u32,
        available_height: u32,
        main_pane_width: f64,
    ) -> WindowState {
        let window = self.window.clone();
        window.fitted(available_width, available_height, pixels(main_pane_width))
    }

    pub fn services(&self) -> &Services {
        &self.services
    }

    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    pub fn collection(&self) -> &Collection {
        &self.collection
    }

    pub fn browser(&self) -> &Browser {
        &self.browser
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// For the transport, the volume, and edits of the queue alone, which no
    /// other part follows.
    pub fn player_mut(&mut self) -> &mut Player {
        &mut self.player
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn clear_error(&mut self) {
        self.error = None;
        self.services.changes.add(Change::Errors);
    }

    fn show_error(&mut self, message: String) {
        self.error = Some(message);
        self.services.changes.add(Change::Errors);
    }
}

/// The library thread's updates, and what follows from them.
impl Lune {
    pub fn apply(&mut self, update: Update) {
        match update {
            Update::Loaded(catalog, queue, playlists) => {
                self.player.load_queue(queue);
                self.collection.set_catalog(catalog);
                if let Some(playlists) = playlists {
                    self.collection.load_playlists(playlists);
                    self.browser.playlists_changed(&self.collection);
                }
                self.catalog_changed();
            }
            Update::Library(catalog) => {
                self.collection.set_catalog(catalog);
                self.services.covers.forget();
                self.catalog_changed();
            }
            Update::Missing(tracks) => self.collection.set_missing(tracks),
            Update::Deleted(ids) => {
                let deleted: HashSet<i64> = ids.into_iter().collect();
                self.edit_playlists(|collection| collection.forget_tracks(&deleted));
                self.player.forget_tracks(&deleted);
            }
            Update::LeftOut(files) => self.collection.set_left_out(files),
            Update::Folders(folders) => {
                self.collection.set_folders(folders);
                self.browser.show_empty_pane(&self.collection);
                let paths = self.collection.folder_paths();
                if let Err(message) = self.preferences.save_folders(&paths) {
                    self.show_error(message);
                }
            }
            Update::Status(status) => self.collection.set_status(status),
            Update::Error(message) => self.show_error(message),
        }
    }

    fn catalog_changed(&mut self) {
        self.browser.catalog_changed(&self.collection);
        if let Some(catalog) = self.collection.catalog() {
            self.player.set_catalog(catalog);
        }
    }

    fn record_plays(&mut self) {
        for track_id in self.player.take_played() {
            self.record_play(track_id);
        }
    }

    fn record_play(&mut self, track_id: i64) {
        self.collection.record_play(track_id);
        self.browser.played(&self.collection);
    }

    fn searched(&mut self, generation: u64, matches: HashSet<i64>) {
        self.browser
            .apply_search(generation, matches, &self.collection);
    }
}

/// What the main pane shows.
impl Lune {
    pub fn show_source(&mut self, tab: Tab) {
        self.browser.show_source(tab, &self.collection);
    }

    pub fn show_playlist(&mut self, id: ListId) {
        self.browser.show_playlist(id, &self.collection);
    }

    /// Shows the album of track `track_id`, clearing the search.
    pub fn show_album(&mut self, track_id: i64) {
        self.browser.show_album(track_id, &self.collection);
    }

    /// Selects the filter pane's `row`.
    pub fn select(&mut self, row: usize) {
        self.browser.select(row, &self.collection);
    }

    pub fn set_search(&mut self, text: String) {
        self.browser.set_search(text, &self.collection);
    }

    /// A click on column `column`'s heading.
    pub fn sort_by(&mut self, column: SortColumn) {
        self.browser.sort_by(column, &self.collection);
    }

    /// A pick in the sort menu: `column` is `None` for album order.
    pub fn set_sort(&mut self, column: Option<SortColumn>, descending: bool) {
        self.browser.set_sort(column, descending, &self.collection);
    }

    pub fn set_column_shown(&mut self, column: SortColumn, shown: bool) {
        self.browser.set_column_shown(column, shown);
    }
}

/// What can be done with some rows of a track list, in any order.
impl Lune {
    /// From the main pane, replaces the queue with the whole view and plays
    /// from `row`; from the queue, plays its `row`.
    pub fn play(&mut self, source: TrackSource, row: usize) {
        match source {
            TrackSource::View => {
                let every_row = (0..self.browser.view().len()).collect();
                if let Some(tracks) = self.tracks(&Selection::View(every_row)) {
                    self.player.play_tracks(tracks, row);
                }
            }
            TrackSource::Queue => self.player.play_queue_row(row),
        }
    }

    /// Inserts the rows' tracks after the current track.
    pub fn play_next(&mut self, source: TrackSource, rows: &[usize]) {
        if let Some(tracks) = self.tracks(&Selection::new(source, rows.iter().copied())) {
            self.player.play_next(tracks);
        }
    }

    pub fn add_to_queue(&mut self, source: TrackSource, rows: &[usize]) {
        if let Some(tracks) = self.tracks(&Selection::new(source, rows.iter().copied())) {
            self.player.add_to_queue(tracks);
        }
    }

    /// Inserts the rows' tracks before the queue's row now at `to`.
    pub fn insert_in_queue(&mut self, source: TrackSource, rows: &[usize], to: usize) {
        if let Some(tracks) = self.tracks(&Selection::new(source, rows.iter().copied())) {
            self.player.insert_in_queue(tracks, to);
        }
    }

    pub fn add_to_playlist(&mut self, source: TrackSource, rows: &[usize], id: ListId) {
        let track_ids = self.track_ids(source, rows);
        if !track_ids.is_empty() {
            self.edit_playlists(|collection| {
                collection.edit_playlist(id, |playlist| playlist.track_ids.extend(track_ids));
            });
        }
    }

    /// The rows' track ids, in list order.
    pub fn track_ids(&self, source: TrackSource, rows: &[usize]) -> Vec<i64> {
        self.tracks(&Selection::new(source, rows.iter().copied()))
            .unwrap_or_default()
            .into_iter()
            .map(|track| track.id)
            .collect()
    }

    /// The track at `row`, unless it isn't in the library.
    pub fn track_id(&self, source: TrackSource, row: usize) -> Option<i64> {
        let catalog = self.collection.catalog()?;
        self.track_ids(source, &[row])
            .first()
            .copied()
            .filter(|&id| catalog.by_id(id).is_some())
    }

    /// `None` until the library has loaded.
    fn tracks(&self, selection: &Selection) -> Option<Vec<TrackRef>> {
        let catalog = self.collection.catalog()?;
        let queue = self.player.queue();
        Some(selection.tracks(&catalog, &self.browser.view(), queue.items()))
    }
}

/// Edits of the playlists, which the browser follows.
impl Lune {
    /// The new playlist's id; `None` when the name is blank or the playlists
    /// haven't loaded.
    pub fn create_playlist(&mut self, name: &str, track_ids: Vec<i64>) -> Option<ListId> {
        self.edit_playlists(|collection| collection.create_playlist(name, track_ids))
    }

    pub fn rename_playlist(&mut self, id: ListId, name: &str) {
        self.edit_playlists(|collection| collection.rename_playlist(id, name));
    }

    pub fn remove_playlist(&mut self, id: ListId) {
        self.edit_playlists(|collection| collection.remove_playlist(id));
    }

    /// Takes the main pane's `rows` out of the playlist it shows.
    pub fn remove_from_playlist(&mut self, rows: &[usize]) {
        if let Source::Playlist { id: Some(id) } = self.browser.source() {
            let view = self.browser.view();
            self.edit_playlists(|collection| collection.remove_from_playlist(id, &view, rows));
        }
    }

    /// Moves the main pane's `rows` to before its row `to` in the playlist it
    /// shows.
    pub fn move_in_playlist(&mut self, rows: &[usize], to: usize) {
        if let Source::Playlist { id: Some(id) } = self.browser.source() {
            let view = self.browser.view();
            self.edit_playlists(|collection| collection.move_in_playlist(id, &view, rows, to));
        }
    }

    /// Makes a playlist of the library's tracks that the playlist file at
    /// `path` lists, and shows it.
    pub fn import_playlist(&mut self, path: &Path) -> Import {
        let import = self.edit_playlists(|collection| collection.import_playlist(path));
        if let Some(id) = import.made {
            self.show_playlist(id);
        }
        import
    }

    fn edit_playlists<R>(&mut self, edit: impl FnOnce(&mut Collection) -> R) -> R {
        let result = edit(&mut self.collection);
        self.browser.playlists_changed(&self.collection);
        result
    }
}

impl Lune {
    /// Changes the preferences, and puts what changed into effect.
    pub fn change_preferences(&mut self, change: impl FnOnce(&mut Preferences)) {
        let before = self.preferences.settings().clone();
        change(&mut self.preferences);
        let settings = self.preferences.settings();
        self.player.apply_settings(&before, settings);
        if before.sort_order != settings.sort_order {
            self.collection.sort(settings.sort_order);
        }
        self.services.changes.add(Change::Preferences);
        self.services.changes.add(Change::Errors);
    }

    /// Lists the audio outputs again, in the background.
    pub fn refresh_output_devices(&mut self) {
        let Some(ui) = self.ui.clone() else {
            return;
        };
        self.preferences
            .refresh_output_devices(ui, |lune: &mut Self, devices| {
                lune.preferences.show_output_devices(devices.as_deref());
                lune.services.changes.add(Change::Preferences);
            });
    }
}

#[cfg(test)]
#[path = "tests/lune_test.rs"]
mod tests;
