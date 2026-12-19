//! The search and filter state: the source, the filter pane's values, the
//! selected value, the search text, and the column sort. Each change
//! recomputes the main pane's view (`session::set_view`).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use lune_core::{
    BrowseState, Filter, FilterValue, Grouping, ListId, MenuChoice, Playlist, Sort, SortColumn,
    Source, TrackFilter, View, menu_choice, sort_state,
};

use crate::services::format;
use crate::services::library::connections;
use crate::services::session;
use crate::services::sort_menu::{Heading, SortMenu, headings, sort_menu};
use crate::services::ui_thread::UiThread;
use crate::state::sources::Tab;

/// The sort menu and the column headings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownSort {
    pub menu: SortMenu,
    pub headings: Vec<Heading>,
}

/// The filter pane's values after a rebuild, and the view of the selected one.
pub struct Browsed {
    pub rows: Vec<Filter>,
    pub selected_row: usize,
    pub view: View,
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
    last_playlist: Option<ListId>,
    /// As typed. Until the first search, the last run's.
    search_text: String,
    /// Tracks matching the search; `All` without a search.
    search: TrackFilter,
    search_generation: u64,
    searches: Option<Sender<(u64, String)>>,
}

impl Default for Browser {
    fn default() -> Self {
        let state = session::browse();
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
            last_playlist: None,
            search_text: session::saved_window().search.clone(),
            search: TrackFilter::All,
            search_generation: 0,
            searches: None,
        }
    }
}

impl Browser {
    /// Until the library first loads.
    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn current_row(&self) -> usize {
        self.current_row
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
        let saved = session::saved_window();
        self.state == saved.browse && self.search_text == saved.search
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, row: usize) -> Option<&Filter> {
        self.rows.get(row)
    }

    /// Starts the search thread, which calls `matched` on `ui`'s object with
    /// each search's generation and matches, and runs the last run's search.
    pub fn start_search<T: 'static>(
        &mut self,
        ui: impl UiThread<T>,
        matched: fn(&mut T, u64, HashSet<i64>),
    ) {
        self.searches = start_search(ui, matched);
        self.set_search(self.search_text.clone());
    }

    /// The library loaded.
    pub fn loaded(&mut self) {
        self.loading = false;
        self.show_empty_pane();
    }

    /// Returns whether the pane must be rebuilt.
    pub fn apply_search(&mut self, generation: u64, matches: HashSet<i64>) -> bool {
        if generation != self.search_generation {
            return false;
        }
        self.search = TrackFilter::Ids(Arc::new(matches));
        true
    }

    /// Shows a grouping bar tab; the pane must then be rebuilt.
    pub fn show_source(&mut self, tab: Tab) {
        let source = match tab {
            Tab::Grouping(grouping) => Source::Library(grouping),
            Tab::Playlists => Source::Playlist {
                id: self.last_playlist,
            },
        };
        self.show(source, FilterValue::All);
    }

    /// Shows playlist `id`; the pane must then be rebuilt.
    pub fn show_playlist(&mut self, id: ListId) {
        self.show(Source::Playlist { id: Some(id) }, FilterValue::All);
    }

    /// Selects track `track_id`'s album in the Albums grouping, and drops
    /// the search, which could hide it. Returns whether it did, and so the
    /// pane must be rebuilt.
    pub fn show_album(&mut self, track_id: i64) -> bool {
        let Some(album) = session::catalog().and_then(|catalog| catalog.album_of(track_id)) else {
            return false;
        };
        self.drop_search();
        self.show(Source::Library(Grouping::Album), album);
        true
    }

    fn show(&mut self, source: Source, selected: FilterValue) {
        self.state.source = source;
        self.state.selected = selected;
    }

    /// Selects the value at `row`, and shows its tracks.
    pub fn select(&mut self, row: usize) {
        if row == self.current_row {
            return;
        }
        let Some(value) = self.get(row).map(|f| f.value.clone()) else {
            return;
        };
        self.state.selected = value;
        self.current_row = row;
        self.update_view();
    }

    /// A track was played. Returns whether the pane must be rebuilt.
    pub fn played(&self) -> bool {
        self.state.source == Source::Library(Grouping::RecentlyPlayed)
    }

    /// Returns whether the pane must be rebuilt.
    pub fn playlists_changed(&self) -> bool {
        self.shows_playlists()
    }

    /// A click on column `column`'s heading.
    pub fn sort_by(&mut self, column: SortColumn) {
        self.state.sort = Sort::after_click(self.state.sort, column);
        self.update_view();
    }

    /// A pick in the sort menu: `column` is `None` for album order. Returns
    /// whether the pane must be rebuilt.
    pub fn set_sort(&mut self, column: Option<SortColumn>, descending: bool) -> bool {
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
                self.update_view();
                false
            }
            Some(MenuChoice::AlbumDescending(descending)) => {
                self.state.album_descending = descending;
                true
            }
            None => false,
        }
    }

    /// A blank search is applied here rather than by the search thread, so
    /// emptying an already empty search doesn't rebuild the view. Returns
    /// whether the pane must be rebuilt.
    pub fn set_search(&mut self, text: String) -> bool {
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
    /// has tracks (otherwise "All"). `None` until the library loads. Show
    /// them with [`Self::show_rows`].
    pub fn rebuild(&mut self) -> Option<Browsed> {
        let playlists = session::playlists();
        // Only once the library has loaded: until then there are no
        // playlists, and the saved one would be forgotten.
        if let Source::Playlist { id } = self.state.source
            && session::catalog().is_some()
        {
            let id = Playlist::existing_or_first(id, &playlists);
            self.state.source = Source::Playlist { id };
        }
        let browsed =
            session::catalog().map(|catalog| catalog.browse(&self.state, &playlists, &self.search));
        if let Some(browsed) = &browsed {
            let selected = browsed.filters[browsed.selected_row].value.clone();
            self.state.selected = selected;
        }
        self.show_state();
        browsed.map(|browsed| Browsed {
            rows: browsed.filters,
            selected_row: browsed.selected_row,
            view: browsed.view,
        })
    }

    /// Shows the values [`Self::rebuild`] made. Their view comes next, with
    /// [`Self::show_view`].
    pub fn show_rows(&mut self, rows: Vec<Filter>, selected_row: usize) {
        self.rows = rows;
        self.current_row = selected_row;
    }

    fn update_view(&mut self) {
        self.show_state();
        let Some(catalog) = session::catalog() else {
            return;
        };
        let view = catalog.browsed_view(&self.state, &session::playlists(), &self.search);
        self.show_view(view, true);
    }

    fn show_state(&mut self) {
        let state = self.state.clone();
        if let Source::Playlist { id: Some(id) } = state.source {
            self.last_playlist = Some(id);
        }
        self.shown_sort = sort_of(&state);
        session::set_browse(state);
    }

    /// Makes `view` the main pane's. `reset` is false when the pane should
    /// keep its position.
    pub fn show_view(&mut self, view: View, reset: bool) {
        self.title = match (self.state.source, self.get(self.current_row)) {
            (Source::Playlist { id }, _) => id.map(playlist_name).unwrap_or_default(),
            (Source::Library(_), Some(filter)) => format::filter_label(filter),
            (Source::Library(grouping), None) => {
                format::filter_label(&Filter::all(grouping.field(), 0))
            }
        };
        self.track_count = view.len();
        self.flat = view.flat;
        self.reorderable = reorderable(&self.state, &self.search);
        session::set_view(view, reset);
        self.show_empty_pane();
    }

    pub fn show_empty_pane(&mut self) {
        self.empty_pane = empty_pane(&PaneState {
            loading: self.loading,
            source: self.state.source,
            searching: !matches!(self.search, TrackFilter::All),
            tracks: session::view().len(),
            library_empty: session::catalog().is_none_or(|catalog| catalog.is_empty()),
            has_folders: session::has_folders(),
        });
    }
}

/// Runs searches on their own thread and DB connection. `None` when the
/// thread couldn't start; search is then unavailable.
fn start_search<T: 'static>(
    ui: impl UiThread<T>,
    matched: fn(&mut T, u64, HashSet<i64>),
) -> Option<Sender<(u64, String)>> {
    let (tx, rx) = mpsc::channel::<(u64, String)>();
    let spawned = std::thread::Builder::new()
        .name("lune-search".into())
        .spawn(move || {
            let Some(library) = connections::open("Search is unavailable") else {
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
                        session::report_error(&format!("Search failed: {err}"));
                        continue;
                    }
                };
                ui.invoke(move |object| matched(object, generation, matches));
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(err) => {
            session::report_error(&format!("Search is unavailable: {err}"));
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

fn playlist_name(id: ListId) -> String {
    let playlists = session::playlists();
    let playlist = playlists.iter().find(|p| p.id == id);
    playlist.map(|p| p.name.clone()).unwrap_or_default()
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
#[path = "../tests/state/filters_test.rs"]
mod tests;
