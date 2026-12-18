//! The search/filter object: the source, the filter pane's values, the
//! selected value, the search text, and the column sort. Each change
//! recomputes the main pane's view (`session::set_view`).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::{
    BrowseState, Filter, FilterValue, Grouping, ListId, MenuChoice, Playlist, Source, TrackFilter,
    View, after_heading_click, menu_choice, sort_state,
};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};
use serde_json::Value;

use crate::models::list_model::{self, Role, text};
use crate::models::sources::{self, Tab};
use crate::services::format;
use crate::services::library::connections;
use crate::services::property::set;
use crate::services::session::{self, Change};
use crate::services::sort_menu::{SortMenu, headings, headings_json, menu_json, sort_menu};
use crate::services::ui_thread::UiThread;

const ROLES: &[Role<Filter>] = &[
    ("label", |f| text(&format::filter_label(f))),
    ("detail", |f| {
        text(&f.detail.as_deref().map(format::artist).unwrap_or_default())
    }),
    ("count", |f| {
        QVariant::from(&i32::try_from(f.tracks).unwrap_or(i32::MAX))
    }),
    ("all", |f| QVariant::from(&(f.value == FilterValue::All))),
];

pub struct Filters {
    loading: bool,
    current_row: i32,
    title: String,
    track_count: i32,
    sort_menu: Value,
    sort_headings: Value,
    /// What `sort_menu` and `sort_headings` show.
    shown_sort: (SortMenu, Vec<(&'static str, String, bool)>),
    source_kind: String,
    flat: bool,
    reorderable: bool,
    empty_hint: String,
    empty_library: String,
    offer_add_folder: bool,
    /// What the properties show. Until the first `reload`, the last run's.
    state: BrowseState,
    rows: Vec<Filter>,
    last_playlist: Option<ListId>,
    /// Tracks matching the search; `All` without a search.
    search: TrackFilter,
    search_generation: u64,
    searches: Option<Sender<(u64, String)>>,
}

impl Default for Filters {
    fn default() -> Self {
        let state = session::browse();
        let shown_sort = sort_of(&state);
        Self {
            loading: true,
            current_row: 0,
            title: String::new(),
            track_count: 0,
            sort_menu: menu_json(&shown_sort.0),
            sort_headings: headings_json(&shown_sort.1),
            shown_sort,
            source_kind: sources::kind(state.source).to_owned(),
            flat: false,
            reorderable: false,
            empty_hint: String::new(),
            empty_library: String::new(),
            offer_add_folder: false,
            state,
            rows: Vec::new(),
            last_playlist: None,
            search: TrackFilter::All,
            search_generation: 0,
            searches: None,
        }
    }
}

#[qobject(Singleton, Base = QAbstractItemModel, ConvertToCamelCase)]
impl Filters {
    qproperty!("loading", Member = loading, Notify = loading_changed);
    qproperty!(
        "currentRow",
        Read = current_row,
        Notify = current_row_changed
    );
    qproperty!("title", Read = title, Notify = title_changed);
    qproperty!(
        "trackCount",
        Read = track_count,
        Notify = track_count_changed
    );
    qproperty!("sortMenu", Read = sort_menu, Notify = sort_menu_changed);
    qproperty!(
        "sortHeadings",
        Read = sort_headings,
        Notify = sort_headings_changed
    );
    // `SourcesModel`'s `kind` of the source.
    qproperty!(
        "sourceKind",
        Read = source_kind,
        Notify = source_kind_changed
    );
    // The main pane is a track list, not albums with covers.
    qproperty!("flat", Read = flat, Notify = flat_changed);
    // A playlist in its own order, with no search, so its tracks can be moved.
    qproperty!(
        "reorderable",
        Read = reorderable,
        Notify = reorderable_changed
    );
    // Why the main pane shows no tracks, or empty; see `EmptyPane`.
    qproperty!("emptyHint", Read = empty_hint, Notify = empty_hint_changed);
    // The heading of the empty library's screen, or empty when it isn't shown.
    qproperty!(
        "emptyLibrary",
        Read = empty_library,
        Notify = empty_library_changed
    );
    // The empty library's screen offers to add a folder: there are none.
    qproperty!(
        "offerAddFolder",
        Read = offer_add_folder,
        Notify = offer_add_folder_changed
    );

    #[qsignal]
    fn loading_changed(&mut self);
    #[qsignal]
    fn current_row_changed(&mut self);
    #[qsignal]
    fn title_changed(&mut self);
    #[qsignal]
    fn track_count_changed(&mut self);
    #[qsignal]
    fn sort_menu_changed(&mut self);
    #[qsignal]
    fn sort_headings_changed(&mut self);
    #[qsignal]
    fn source_kind_changed(&mut self);
    #[qsignal]
    fn flat_changed(&mut self);
    #[qsignal]
    fn reorderable_changed(&mut self);
    #[qsignal]
    fn empty_hint_changed(&mut self);
    #[qsignal]
    fn empty_library_changed(&mut self);
    #[qsignal]
    fn offer_add_folder_changed(&mut self);
    /// The search was dropped here, so QML empties its field.
    #[qsignal]
    fn search_cleared(&mut self);
    /// The rows were rebuilt and the current row set. `reset` is false
    /// when the list should keep its position (a rescan, or a play in
    /// Recently Played).
    #[qsignal]
    fn refreshed(&mut self, reset: bool);

    fn current_row(&self) -> i32 {
        self.current_row
    }

    fn title(&self) -> &String {
        &self.title
    }

    fn track_count(&self) -> i32 {
        self.track_count
    }

    fn sort_menu(&self) -> &Value {
        &self.sort_menu
    }

    fn sort_headings(&self) -> &Value {
        &self.sort_headings
    }

    fn source_kind(&self) -> &String {
        &self.source_kind
    }

    fn flat(&self) -> bool {
        self.flat
    }

    fn reorderable(&self) -> bool {
        self.reorderable
    }

    fn empty_hint(&self) -> &String {
        &self.empty_hint
    }

    fn empty_library(&self) -> &String {
        &self.empty_library
    }

    fn offer_add_folder(&self) -> bool {
        self.offer_add_folder
    }

    /// Starts the search thread, and follows the library from now on.
    #[qslot]
    fn init(&mut self) {
        let searches = start_search(self.get_thread_handle());
        self.searches = searches;
        session::on_change(self.get_thread_handle(), Change::Catalog, Self::reload);
        session::on_change(self.get_thread_handle(), Change::Played, Self::played);
        session::on_change(
            self.get_thread_handle(),
            Change::Playlists,
            Self::playlists_changed,
        );
        session::on_change(
            self.get_thread_handle(),
            Change::Folders,
            Self::show_empty_pane,
        );
    }

    /// Rebuilds from `session::catalog`, keeping the selection if it still
    /// exists.
    fn reload(&mut self) {
        let first = self.loading;
        self.recompute(first);
        set!(self.loading, loading_changed, false);
        self.show_empty_pane();
    }

    fn apply_search(&mut self, generation: u64, matches: HashSet<i64>) {
        if generation != self.search_generation {
            return;
        }
        self.search = TrackFilter::Ids(Arc::new(matches));
        self.recompute(true);
    }

    /// Shows a grouping bar tab, going by its `SourcesModel` `sourceId`.
    #[qslot]
    fn show_source(&mut self, source_id: String) {
        let Some(tab) = Tab::from_id(&source_id) else {
            return;
        };
        match tab {
            Tab::Grouping(grouping) => self.show(Source::Library(grouping), FilterValue::All),
            Tab::Playlists => self.show_playlists(),
        }
    }

    /// Playlists go by their `ListId` as text.
    #[qslot]
    fn show_playlist(&mut self, id: String) {
        let Ok(id) = id.parse::<ListId>() else {
            return;
        };
        self.show(Source::Playlist { id: Some(id) }, FilterValue::All);
    }

    fn show_playlists(&mut self) {
        let id = self.last_playlist;
        self.show(Source::Playlist { id }, FilterValue::All);
    }

    /// Selects track `track_id`'s album in the Albums grouping, and clears
    /// the search, which could hide it.
    #[qslot]
    fn show_album(&mut self, track_id: i64) {
        let Some(album) = session::catalog().and_then(|catalog| catalog.album_of(track_id)) else {
            return;
        };
        self.drop_search();
        self.show(Source::Library(Grouping::Album), album);
        self.search_cleared();
    }

    fn show(&mut self, source: Source, selected: FilterValue) {
        self.state.source = source;
        self.state.selected = selected;
        self.recompute(true);
    }

    #[qslot]
    fn select(&mut self, row: i32) {
        if row == self.current_row {
            return;
        }
        let Some(value) = self.filter(row).map(|f| f.value.clone()) else {
            return;
        };
        self.state.selected = value;
        set!(self.current_row, current_row_changed, row);
        self.update_view();
    }

    fn played(&mut self) {
        if self.state.source == Source::Library(Grouping::RecentlyPlayed) {
            self.recompute(false);
        }
    }

    fn playlists_changed(&mut self) {
        if matches!(self.state.source, Source::Playlist { .. }) {
            self.recompute(false);
        }
    }

    /// A click on column `column`'s heading. Columns go by `SortColumn::name`.
    #[qslot]
    fn sort_by(&mut self, column: String) {
        if let Some(sort) = after_heading_click(self.state.sort, &column) {
            self.state.sort = sort;
            self.update_view();
        }
    }

    #[qslot]
    fn set_sort(&mut self, column: String, descending: bool) {
        let choice = menu_choice(
            self.state.sort,
            self.state.album_descending,
            self.state.source.has_album_direction(),
            &column,
            descending,
        );
        match choice {
            Some(MenuChoice::Sort(sort)) => {
                self.state.sort = sort;
                self.update_view();
            }
            Some(MenuChoice::AlbumDescending(descending)) => {
                self.state.album_descending = descending;
                self.recompute(true);
            }
            None => {}
        }
    }

    /// A blank search is applied here rather than by the search thread, so
    /// emptying an already empty search doesn't rebuild the view.
    #[qslot]
    fn set_search(&mut self, text: String) {
        if text.trim().is_empty() {
            if self.drop_search() {
                self.recompute(true);
            }
            return;
        }
        let generation = self.search_generation + 1;
        self.search_generation = generation;
        if let Some(searches) = &self.searches {
            let _ = searches.send((generation, text));
        }
    }

    /// Forgets the search and any still running. Returns whether it had
    /// matches, so the view needs a rebuild.
    fn drop_search(&mut self) -> bool {
        self.search_generation += 1;
        !matches!(std::mem::take(&mut self.search), TrackFilter::All)
    }

    fn filter(&self, row: i32) -> Option<&Filter> {
        list_model::item(&self.rows, row)
    }

    /// Rebuilds the filter pane, keeping the selection if it still has
    /// tracks (otherwise "All"), and then the view.
    fn recompute(&mut self, reset: bool) {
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
        let Some(browsed) = browsed else {
            return;
        };
        let row = browsed.selected_row;
        self.begin_reset_model();
        self.rows = browsed.filters;
        self.end_reset_model();
        // Sent even when unchanged: the model reset can move the ListView's
        // current index, and this puts it back.
        self.current_row = i32::try_from(row).unwrap_or(0);
        self.current_row_changed();
        self.refreshed(reset);
        self.show_view(browsed.view, reset);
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
        set!(
            self.source_kind,
            source_kind_changed,
            sources::kind(state.source).to_owned()
        );
        let sort = sort_of(&state);
        if sort.0 != self.shown_sort.0 {
            self.sort_menu = menu_json(&sort.0);
            self.sort_menu_changed();
        }
        if sort.1 != self.shown_sort.1 {
            self.sort_headings = headings_json(&sort.1);
            self.sort_headings_changed();
        }
        self.shown_sort = sort;
        session::set_browse(state);
    }

    fn show_view(&mut self, view: View, reset: bool) {
        let title = match (self.state.source, self.filter(self.current_row)) {
            (Source::Playlist { id }, _) => id.map(playlist_name).unwrap_or_default(),
            (Source::Library(_), Some(filter)) => format::filter_label(filter),
            (Source::Library(grouping), None) => {
                format::filter_label(&Filter::all(grouping.field(), 0))
            }
        };
        let count = i32::try_from(view.len()).unwrap_or(i32::MAX);
        let flat = view.flat;
        let reorderable = reorderable(&self.state, &self.search);
        session::set_view(view, reset);
        self.show_empty_pane();
        set!(self.flat, flat_changed, flat);
        set!(self.reorderable, reorderable_changed, reorderable);
        set!(self.title, title_changed, title);
        set!(self.track_count, track_count_changed, count);
    }

    fn show_empty_pane(&mut self) {
        let pane = empty_pane(&PaneState {
            loading: self.loading,
            source: self.state.source,
            searching: !matches!(self.search, TrackFilter::All),
            tracks: session::view().len(),
            library_empty: session::catalog().is_none_or(|catalog| catalog.is_empty()),
            has_folders: session::has_folders(),
        });
        set!(self.empty_hint, empty_hint_changed, pane.hint().to_owned());
        set!(
            self.empty_library,
            empty_library_changed,
            pane.library_heading().to_owned()
        );
        set!(
            self.offer_add_folder,
            offer_add_folder_changed,
            pane == EmptyPane::Library { has_folders: false }
        );
    }
}

impl QAbstractItemModel for Filters {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.rows.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.rows.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        list_model::data(ROLES, self.filter(index.row()), role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

/// Runs searches on their own thread and DB connection. `None` when the
/// thread couldn't start; search is then unavailable.
fn start_search(ui: impl UiThread<Filters>) -> Option<Sender<(u64, String)>> {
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
                ui.invoke(move |model| model.apply_search(generation, matches));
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

fn sort_of(state: &BrowseState) -> (SortMenu, Vec<(&'static str, String, bool)>) {
    let (column, descending) = sort_state(state.sort, state.album_descending);
    (
        sort_menu(column, descending, state.source.has_album_direction()),
        headings(column, descending),
    )
}

fn playlist_name(id: ListId) -> String {
    let playlists = session::playlists();
    let playlist = playlists.iter().find(|p| p.id == id);
    playlist.map(|p| p.name.clone()).unwrap_or_default()
}

/// What the main pane shows instead of tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmptyPane {
    /// Its tracks, or nothing while the library loads.
    Tracks,
    /// Why it has none, when the user can do something about it.
    Hint(&'static str),
    /// The library has no tracks: there are no folders, or their scan
    /// hasn't found music yet.
    Library { has_folders: bool },
}

impl EmptyPane {
    fn hint(self) -> &'static str {
        match self {
            Self::Hint(hint) => hint,
            Self::Tracks | Self::Library { .. } => "",
        }
    }

    fn library_heading(self) -> &'static str {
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
#[path = "../tests/models/filters_test.rs"]
mod tests;
