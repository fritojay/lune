//! The search/filter object: QML's view of the [`Browser`], whose rows are
//! the filter pane's values.

use std::collections::HashSet;

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::{Filter, FilterValue, SortColumn};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};
use serde_json::Value;

use crate::models::list_model::{self, Role, text};
use crate::property::set;
use crate::qt::QtThread;
use lune_ui::services::format;
use lune_ui::services::session::{self, Change};
use lune_ui::services::sort_menu::{headings_json, menu_json};
use lune_ui::state::filters::{Browsed, Browser, EmptyPane, ShownSort};
use lune_ui::state::sources::{self, Tab};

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
    shown_sort: ShownSort,
    source_kind: String,
    flat: bool,
    reorderable: bool,
    empty_hint: String,
    empty_library: String,
    offer_add_folder: bool,
    browser: Browser,
}

impl Default for Filters {
    fn default() -> Self {
        let browser = Browser::default();
        let shown_sort = browser.shown_sort().clone();
        Self {
            loading: browser.loading(),
            current_row: 0,
            title: String::new(),
            track_count: 0,
            sort_menu: menu_json(&shown_sort.menu),
            sort_headings: headings_json(&shown_sort.headings),
            shown_sort,
            source_kind: sources::kind(browser.source()).to_owned(),
            flat: false,
            reorderable: false,
            empty_hint: String::new(),
            empty_library: String::new(),
            offer_add_folder: false,
            browser,
        }
    }
}

#[qobject(Singleton, Base = QAbstractItemModel, ConvertToCamelCase)]
impl Filters {
    qproperty!("loading", Read = loading, Notify = loading_changed);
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

    fn loading(&self) -> bool {
        self.loading
    }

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
        let handle = QtThread(self.get_thread_handle());
        self.browser
            .start_search(handle, |model, generation, matches| {
                model.apply_search(generation, matches);
            });
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Catalog,
            |model| {
                let first = model.browser.loading();
                model.rebuild(first);
                model.browser.loaded();
                model.sync();
            },
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Played,
            |model| {
                if model.browser.played() {
                    model.rebuild(false);
                }
            },
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Playlists,
            |model| {
                if model.browser.playlists_changed() {
                    model.rebuild(false);
                }
            },
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Folders,
            |model| {
                model.browser.show_empty_pane();
                model.sync();
            },
        )
        .detach();
    }

    fn apply_search(&mut self, generation: u64, matches: HashSet<i64>) {
        if self.browser.apply_search(generation, matches) {
            self.rebuild(true);
        }
    }

    /// Shows a grouping bar tab, going by its `SourcesModel` `sourceId`.
    #[qslot]
    fn show_source(&mut self, source_id: String) {
        if let Some(tab) = Tab::from_id(&source_id) {
            self.browser.show_source(tab);
            self.rebuild(true);
        }
    }

    /// Playlists go by their `ListId` as text.
    #[qslot]
    fn show_playlist(&mut self, id: String) {
        if let Ok(id) = id.parse() {
            self.browser.show_playlist(id);
            self.rebuild(true);
        }
    }

    /// Selects track `track_id`'s album in the Albums grouping, and clears
    /// the search, which could hide it.
    #[qslot]
    fn show_album(&mut self, track_id: i64) {
        if self.browser.show_album(track_id) {
            self.rebuild(true);
            self.search_cleared();
        }
    }

    #[qslot]
    fn select(&mut self, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.browser.select(row);
            self.sync();
        }
    }

    /// A click on column `column`'s heading, by `SortColumn::name`.
    #[qslot]
    fn sort_by(&mut self, column: String) {
        if let Some(column) = SortColumn::from_name(&column) {
            self.browser.sort_by(column);
            self.sync();
        }
    }

    /// `column` is a `SortColumn::name`, or "" for album order.
    #[qslot]
    fn set_sort(&mut self, column: String, descending: bool) {
        let column = match column.as_str() {
            "" => None,
            name => match SortColumn::from_name(name) {
                Some(column) => Some(column),
                None => return,
            },
        };
        if self.browser.set_sort(column, descending) {
            self.rebuild(true);
        } else {
            self.sync();
        }
    }

    #[qslot]
    fn set_search(&mut self, text: String) {
        if self.browser.set_search(text) {
            self.rebuild(true);
        }
    }

    /// Rebuilds the filter pane, keeping the selection if it still has
    /// tracks (otherwise "All"), and then the view.
    fn rebuild(&mut self, reset: bool) {
        let browsed = self.browser.rebuild();
        self.sync();
        let Some(Browsed {
            rows,
            selected_row,
            view,
        }) = browsed
        else {
            return;
        };
        self.begin_reset_model();
        self.browser.show_rows(rows, selected_row);
        self.end_reset_model();
        // Sent even when unchanged: the model reset can move the ListView's
        // current index, and this puts it back.
        self.current_row = list_model::row(Some(selected_row));
        self.current_row_changed();
        self.refreshed(reset);
        self.browser.show_view(view, reset);
        self.sync();
    }

    /// Tells QML what changed in the browser, in the order it changes.
    fn sync(&mut self) {
        let browser = &self.browser;
        let loading = browser.loading();
        let current_row = list_model::row(Some(browser.current_row()));
        let source_kind = sources::kind(browser.source()).to_owned();
        let sort = browser.shown_sort().clone();
        let pane = browser.empty_pane();
        let flat = browser.flat();
        let reorderable = browser.reorderable();
        let title = browser.title().to_owned();
        let count = i32::try_from(browser.track_count()).unwrap_or(i32::MAX);
        set!(self.loading, loading_changed, loading);
        set!(self.current_row, current_row_changed, current_row);
        set!(self.source_kind, source_kind_changed, source_kind);
        if sort.menu != self.shown_sort.menu {
            self.sort_menu = menu_json(&sort.menu);
            self.sort_menu_changed();
        }
        if sort.headings != self.shown_sort.headings {
            self.sort_headings = headings_json(&sort.headings);
            self.sort_headings_changed();
        }
        self.shown_sort = sort;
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
        set!(self.flat, flat_changed, flat);
        set!(self.reorderable, reorderable_changed, reorderable);
        set!(self.title, title_changed, title);
        set!(self.track_count, track_count_changed, count);
    }
}

impl QAbstractItemModel for Filters {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.browser.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.browser.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let filter = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.browser.get(row));
        list_model::data(ROLES, filter, role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}
