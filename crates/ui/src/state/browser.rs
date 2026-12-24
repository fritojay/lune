//! What the main pane shows: the source, the filter pane's values and
//! playlists, the selected one, the search, the sort, and the columns. Each
//! change works out the main pane's view again.

use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use lune_core::{
    BrowseState, Filter, FilterValue, Grouping, ListId, MenuChoice, Playlist, Sort, SortColumn,
    Source, TrackFilter, View, WindowState, menu_choice, sort_state,
};

use crate::services::changes::{Change, Changes};
use crate::services::errors::Errors;
use crate::services::library::connections::Connections;
use crate::services::ui_thread::UiThread;
use crate::services::{Services, format};
use crate::state::collection::Collection;
use crate::state::playlists::Playlists;
use crate::state::sort_menu::{Heading, SortMenu, headings, sort_menu};
use crate::state::sources::Tab;
use crate::state::window_layout::with_column_shown;

/// The sort menu and the column headings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownSort {
    pub menu: SortMenu,
    pub headings: Vec<Heading>,
}

pub struct Browser {
    loading: bool,
    current_row: usize,
    title: String,
    track_count: usize,
    shown_sort: ShownSort,
    flat: bool,
    reorderable: bool,
    empty_pane: EmptyPane,
    /// What the pane shows. Until the first rebuild, the last run's.
    state: BrowseState,
    rows: Vec<Filter>,
    /// Listed in place of `rows` on the Playlists tab.
    playlists: Playlists,
    last_playlist: Option<ListId>,
    view: Rc<View>,
    hidden_columns: BTreeSet<SortColumn>,
    /// As typed. Until the first search, the last run's.
    search_text: String,
    /// Tracks matching the search; `All` without a search.
    search: TrackFilter,
    search_generation: u64,
    searches: Option<Sender<(u64, String)>>,
    /// As the last run left them.
    saved: (BrowseState, String),
    changes: Changes,
}

impl Browser {
    /// Shows what the last run did, once the library loads.
    pub fn new(window: &WindowState, changes: Changes) -> Self {
        let state = window.browse.clone();
        Self {
            loading: true,
            current_row: 0,
            title: String::new(),
            track_count: 0,
            shown_sort: sort_of(&state),
            flat: false,
            reorderable: false,
            empty_pane: EmptyPane::Tracks,
            state,
            rows: Vec::new(),
            playlists: Playlists::default(),
            last_playlist: None,
            view: Rc::default(),
            hidden_columns: window.hidden_columns.clone(),
            search_text: window.search.clone(),
            search: TrackFilter::All,
            search_generation: 0,
            searches: None,
            saved: (window.browse.clone(), window.search.clone()),
            changes,
        }
    }

    /// Until the library first loads.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// The filter pane's selected row: a playlist's on the Playlists tab.
    pub fn current_row(&self) -> Option<usize> {
        if self.shows_playlists() {
            self.playlists.current_row()
        } else {
            Some(self.current_row)
        }
    }

    pub fn playlists(&self) -> &Playlists {
        &self.playlists
    }

    /// The main pane's track list: what a double-click puts in the queue.
    pub fn view(&self) -> Rc<View> {
        Rc::clone(&self.view)
    }

    pub fn hidden_columns(&self) -> &BTreeSet<SortColumn> {
        &self.hidden_columns
    }

    pub fn state(&self) -> &BrowseState {
        &self.state
    }

    /// The main pane's heading.
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn track_count(&self) -> usize {
        self.track_count
    }

    pub fn shown_sort(&self) -> &ShownSort {
        &self.shown_sort
    }

    /// What the main pane shows. Until the first rebuild, the last run's.
    pub fn source(&self) -> Source {
        self.state.source
    }

    pub fn shows_playlists(&self) -> bool {
        matches!(self.state.source, Source::Playlist { .. })
    }

    /// The main pane is a track list, not albums with covers.
    pub fn flat(&self) -> bool {
        self.flat
    }

    /// A playlist in its own order, with no search, so its tracks can be moved.
    pub fn reorderable(&self) -> bool {
        self.reorderable
    }

    pub fn empty_pane(&self) -> EmptyPane {
        self.empty_pane
    }

    pub fn search_text(&self) -> &str {
        &self.search_text
    }

    /// Whether the last run's view still shows: the same source, selection,
    /// sort and search.
    pub fn as_saved(&self) -> bool {
        let (state, search) = &self.saved;
        self.state == *state && self.search_text == *search
    }

    /// How many rows the filter pane has.
    pub fn len(&self) -> usize {
        if self.shows_playlists() {
            self.playlists.len()
        } else {
            self.rows.len()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The filter at `row`, unless the pane lists the playlists.
    pub fn get(&self, row: usize) -> Option<&Filter> {
        self.rows.get(row).filter(|_| !self.shows_playlists())
    }

    /// The row after the selected one, or before it; `None` at the end.
    pub fn next_row(&self, forward: bool) -> Option<usize> {
        let current = self.current_row();
        let row = match (current, forward) {
            (None, _) => 0,
            (Some(row), true) => row + 1,
            (Some(row), false) => row.checked_sub(1)?,
        };
        (row < self.len()).then_some(row)
    }

    /// Starts the search thread, which calls `matched` on `ui`'s object with
    /// each search's generation and matches, and runs the last run's search.
    pub fn start_search<T: 'static>(
        &mut self,
        services: &Services,
        ui: impl UiThread<T>,
        matched: fn(&mut T, u64, HashSet<i64>),
    ) {
        let (connections, errors) = (services.connections.clone(), services.errors.clone());
        self.searches = start_search(connections, errors, ui, matched);
        // No matches show yet, so a blank one leaves nothing to rebuild.
        self.search_for(self.search_text.clone());
    }

    /// The library loaded or changed.
    pub fn catalog_changed(&mut self, collection: &Collection) {
        let first = self.loading;
        self.rebuild(first, collection);
        self.loading = false;
        self.show_empty_pane(collection);
    }

    pub fn playlists_changed(&mut self, collection: &Collection) {
        self.playlists
            .set(collection.playlists(), self.state.source);
        if self.shows_playlists() {
            self.rebuild(false, collection);
        }
    }

    /// A track was played.
    pub fn played(&mut self, collection: &Collection) {
        if self.state.source == Source::Library(Grouping::RecentlyPlayed) {
            self.rebuild(false, collection);
        }
    }

    /// The matches of search `generation`, dropped if it isn't the latest.
    pub fn apply_search(
        &mut self,
        generation: u64,
        matches: HashSet<i64>,
        collection: &Collection,
    ) {
        if generation == self.search_generation {
            self.search = TrackFilter::Ids(Arc::new(matches));
            self.rebuild(true, collection);
        }
    }

    /// Shows a grouping bar tab.
    pub fn show_source(&mut self, tab: Tab, collection: &Collection) {
        let source = match tab {
            Tab::Grouping(grouping) => Source::Library(grouping),
            Tab::Playlists => Source::Playlist {
                id: self.last_playlist,
            },
        };
        self.show(source, FilterValue::All, collection);
    }

    pub fn show_playlist(&mut self, id: ListId, collection: &Collection) {
        let source = Source::Playlist { id: Some(id) };
        self.show(source, FilterValue::All, collection);
    }

    /// Selects track `track_id`'s album in the Albums grouping, and drops
    /// the search, which could hide it.
    pub fn show_album(&mut self, track_id: i64, collection: &Collection) {
        let album = collection
            .catalog()
            .and_then(|catalog| catalog.album_of(track_id));
        if let Some(album) = album {
            self.drop_search();
            self.changes.add(Change::SearchCleared);
            self.show(Source::Library(Grouping::Album), album, collection);
        }
    }

    fn show(&mut self, source: Source, selected: FilterValue, collection: &Collection) {
        self.state.source = source;
        self.state.selected = selected;
        self.rebuild(true, collection);
    }

    /// Selects the filter pane's `row`, and shows its tracks.
    pub fn select(&mut self, row: usize, collection: &Collection) {
        if Some(row) == self.current_row() {
            return;
        }
        if self.shows_playlists() {
            if let Some(id) = self.playlists.get(row).map(|playlist| playlist.id) {
                self.show_playlist(id, collection);
            }
        } else if let Some(value) = self.get(row).map(|filter| filter.value.clone()) {
            self.state.selected = value;
            self.current_row = row;
            self.update_view(collection);
        }
    }

    /// A click on column `column`'s heading.
    pub fn sort_by(&mut self, column: SortColumn, collection: &Collection) {
        self.state.sort = Sort::after_click(self.state.sort, column);
        self.update_view(collection);
    }

    /// A pick in the sort menu: `column` is `None` for album order.
    pub fn set_sort(
        &mut self,
        column: Option<SortColumn>,
        descending: bool,
        collection: &Collection,
    ) {
        let choice = menu_choice(
            self.state.sort,
            self.state.album_descending,
            self.state.source.has_album_direction(),
            column,
            descending,
        );
        match choice {
            Some(MenuChoice::Sort(sort)) => {
                self.state.sort = sort;
                self.update_view(collection);
            }
            Some(MenuChoice::AlbumDescending(descending)) => {
                self.state.album_descending = descending;
                self.rebuild(true, collection);
            }
            None => {}
        }
    }

    /// The search field's text. A blank one shows at once; the rest wait for
    /// the search thread's matches.
    pub fn set_search(&mut self, text: String, collection: &Collection) {
        if self.search_for(text) {
            self.rebuild(true, collection);
        }
    }

    pub fn set_column_shown(&mut self, column: SortColumn, shown: bool) {
        if let Some(hidden) = with_column_shown(self.hidden_columns.clone(), column, shown) {
            self.hidden_columns = hidden;
            self.changes.add(Change::Columns);
        }
    }

    /// A blank search is applied here rather than by the search thread, so
    /// emptying an already empty search doesn't rebuild the view. Returns
    /// whether the pane must be rebuilt.
    fn search_for(&mut self, text: String) -> bool {
        if text.trim().is_empty() {
            return self.drop_search();
        }
        self.search_text.clone_from(&text);
        let generation = self.search_generation + 1;
        self.search_generation = generation;
        if let Some(searches) = &self.searches {
            let _ = searches.send((generation, text));
        }
        false
    }

    /// Forgets the search and any still running. Returns whether it had
    /// matches, so the view needs a rebuild.
    fn drop_search(&mut self) -> bool {
        self.search_text.clear();
        self.search_generation += 1;
        !matches!(std::mem::take(&mut self.search), TrackFilter::All)
    }

    /// Rebuilds the filter pane's values, keeping the selection if it still
    /// has tracks (otherwise "All"), and then the view. `reset` is false when
    /// the main pane should keep its position. Until the library loads there
    /// is nothing to show, and the saved playlist mustn't be forgotten.
    fn rebuild(&mut self, reset: bool, collection: &Collection) {
        let Some(catalog) = collection.catalog() else {
            self.show_state();
            return;
        };
        let playlists = collection.playlists();
        if let Source::Playlist { id } = self.state.source {
            let id = Playlist::existing_or_first(id, playlists);
            self.state.source = Source::Playlist { id };
        }
        let browsed = catalog.browse(&self.state, playlists, &self.search);
        self.state.selected = browsed.filters[browsed.selected_row].value.clone();
        self.show_state();
        self.rows = browsed.filters;
        self.current_row = browsed.selected_row;
        self.show_view(browsed.view, reset, collection);
    }

    fn update_view(&mut self, collection: &Collection) {
        self.show_state();
        if let Some(catalog) = collection.catalog() {
            let view = catalog.browsed_view(&self.state, collection.playlists(), &self.search);
            self.show_view(view, true, collection);
        }
    }

    fn show_state(&mut self) {
        if let Source::Playlist { id: Some(id) } = self.state.source {
            self.last_playlist = Some(id);
        }
        self.playlists.show_current(self.state.source);
        self.shown_sort = sort_of(&self.state);
        self.changes.add(Change::Browse);
    }

    fn show_view(&mut self, view: View, reset: bool, collection: &Collection) {
        self.title = match (self.state.source, self.get(self.current_row)) {
            (Source::Playlist { id }, _) => id
                .and_then(|id| collection.playlist(id))
                .map(|playlist| playlist.name.clone())
                .unwrap_or_default(),
            (Source::Library(_), Some(filter)) => format::filter_label(filter),
            (Source::Library(grouping), None) => {
                format::filter_label(&Filter::all(grouping.field(), 0))
            }
        };
        self.track_count = view.len();
        self.flat = view.flat;
        self.reorderable = reorderable(&self.state, &self.search);
        self.view = Rc::new(view);
        self.changes.add(if reset {
            Change::View
        } else {
            Change::ViewRefreshed
        });
        self.show_empty_pane(collection);
    }

    /// Works out again why the main pane is empty, if it is.
    pub fn show_empty_pane(&mut self, collection: &Collection) {
        self.empty_pane = empty_pane(&PaneState {
            loading: self.loading,
            source: self.state.source,
            searching: !matches!(self.search, TrackFilter::All),
            tracks: self.view.len(),
            library_empty: collection
                .catalog()
                .is_none_or(|catalog| catalog.is_empty()),
            has_folders: !collection.folders().is_empty(),
        });
    }
}

/// Runs searches on their own thread and DB connection. `None` when the
/// thread couldn't start; search is then unavailable.
fn start_search<T: 'static>(
    connections: Connections,
    errors: Errors,
    ui: impl UiThread<T>,
    matched: fn(&mut T, u64, HashSet<i64>),
) -> Option<Sender<(u64, String)>> {
    let (tx, rx) = mpsc::channel::<(u64, String)>();
    let failed = errors.clone();
    let spawned = std::thread::Builder::new()
        .name("lune-search".into())
        .spawn(move || {
            let Some(library) = connections.open("Search is unavailable") else {
                return;
            };
            while let Ok(first) = rx.recv() {
                // Only the latest text matters; skip what was typed meanwhile.
                let Some((generation, text)) = std::iter::once(first).chain(rx.try_iter()).last()
                else {
                    continue;
                };
                let matches = match library.search_ids(&text) {
                    Ok(ids) => ids,
                    Err(err) => {
                        errors.report(&format!("Search failed: {err}"));
                        continue;
                    }
                };
                ui.invoke(move |object| matched(object, generation, matches));
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(err) => {
            failed.report(&format!("Search is unavailable: {err}"));
            None
        }
    }
}

fn sort_of(state: &BrowseState) -> ShownSort {
    let (column, descending) = sort_state(state.sort, state.album_descending);
    ShownSort {
        menu: sort_menu(column, descending, state.source.has_album_direction()),
        headings: headings(column, descending),
    }
}

/// What the main pane shows instead of tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyPane {
    /// Its tracks, or nothing while the library loads.
    Tracks,
    /// Why it has none, when the user can do something about it.
    Hint(&'static str),
    /// The library has no tracks: there are no folders, or their scan
    /// hasn't found music yet.
    Library { has_folders: bool },
}

impl EmptyPane {
    pub fn hint(self) -> &'static str {
        match self {
            Self::Hint(hint) => hint,
            Self::Tracks | Self::Library { .. } => "",
        }
    }

    pub fn library_heading(self) -> &'static str {
        match self {
            Self::Library { has_folders: true } => "No music found yet",
            Self::Library { has_folders: false } => "Your library is empty",
            Self::Tracks | Self::Hint(_) => "",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PaneState {
    loading: bool,
    source: Source,
    searching: bool,
    tracks: usize,
    library_empty: bool,
    has_folders: bool,
}

fn empty_pane(pane: &PaneState) -> EmptyPane {
    let hint = match (pane.source, pane.searching) {
        _ if pane.loading || pane.tracks > 0 => return EmptyPane::Tracks,
        (_, true) => "No tracks match the search.",
        (Source::Playlist { id: None }, _) => "No playlists yet. Click New Playlist to make one.",
        (Source::Playlist { id: Some(_) }, _) => {
            "This playlist is empty. Right-click tracks and choose Add to Playlist to add them here."
        }
        (Source::Library(_), false) if pane.library_empty => {
            return EmptyPane::Library {
                has_folders: pane.has_folders,
            };
        }
        (Source::Library(Grouping::RecentlyPlayed), false) => {
            "Nothing played yet. Albums you play are listed here, latest first."
        }
        (Source::Library(_), false) => "No tracks here.",
    };
    EmptyPane::Hint(hint)
}

/// Whether the main pane's tracks can be moved: a playlist in its own order,
/// with nothing hidden by a search.
fn reorderable(state: &BrowseState, search: &TrackFilter) -> bool {
    matches!(state.source, Source::Playlist { id: Some(_) })
        && state.sort.is_none()
        && matches!(search, TrackFilter::All)
}

#[cfg(test)]
#[path = "../tests/state/browser_test.rs"]
mod tests;
