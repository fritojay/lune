//! The main pane's albums (`session::view`) as a grid: each row holds up to
//! `columns` albums, so QML can open an album's tracks between two rows.

use std::ops::Range;
use std::rc::Rc;

use cxx_qt_lib::{
    QHash, QHashPair_i32_QByteArray, QList, QMap, QMapPair_QString_QVariant, QModelIndex, QString,
    QVariant,
};
use lune_core::{Catalog, View};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::albums::{self, Album, album_at};
use crate::models::list_model;
use crate::services::covers::{self, CoverRows};
use crate::services::session::{self, Change};

/// The roles of [`albums::ROLES`] a tile shows. The track columns are
/// left out: building them for every album in view would be wasted. A tile
/// also has `nowPlaying`: whether one of its tracks plays.
const TILE_ROLES: [&str; 6] = [
    "albumTitle",
    "albumArtist",
    "cover",
    "albumId",
    "firstIndex",
    "trackCount",
];

/// A grid row: its albums' indices in the view.
type GridRow = Range<usize>;

type Role = (&'static str, fn(&Tiles<'_>) -> QVariant);

/// `openTile` is the open album's place in the row, or -1.
const ROLES: &[Role] = &[
    ("albums", |t| t.maps()),
    ("openTile", |t| QVariant::from(&t.open_tile)),
];

struct Tiles<'a> {
    catalog: Option<&'a Catalog>,
    view: &'a View,
    albums: GridRow,
    open_tile: i32,
    playing: Option<i64>,
}

impl Tiles<'_> {
    fn maps(&self) -> QVariant {
        let mut tiles = QList::<QVariant>::default();
        for album in self.albums.clone() {
            if let Some(album) = album_at(self.catalog, self.view, album, self.playing) {
                tiles.append(tile(&album));
            }
        }
        QVariant::from(&tiles)
    }
}

fn tile(album: &Album<'_>) -> QVariant {
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    for (name, value) in albums::ROLES {
        if TILE_ROLES.contains(name) {
            map.insert(QString::from(*name), value(album));
        }
    }
    map.insert(
        QString::from("nowPlaying"),
        QVariant::from(&album.playing_index().is_some()),
    );
    QVariant::from(&map)
}

pub struct AlbumGridModel {
    columns: i32,
    active: bool,
    catalog: Option<Rc<Catalog>>,
    view: Rc<View>,
    cover_rows: CoverRows,
    open_album_id: i64,
    /// The open album, of the view's albums.
    open: Option<usize>,
    playing: Option<i64>,
}

impl Default for AlbumGridModel {
    fn default() -> Self {
        Self {
            columns: 1,
            active: false,
            open_album_id: -1,
            open: None,
            playing: session::now_playing(),
            catalog: None,
            view: Rc::default(),
            cover_rows: CoverRows::new(),
        }
    }
}

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
impl AlbumGridModel {
    qproperty!(
        "columns",
        Member = columns,
        Write = set_columns,
        Notify = columns_changed
    );
    // Off while the grid is hidden, so it holds no albums and skips
    // reloading on every view change.
    qproperty!(
        "active",
        Member = active,
        Write = set_active,
        Notify = active_changed
    );
    // The album whose tracks show between two rows, or -1. It closes when
    // the grid is reset or the album leaves the view.
    qproperty!(
        "openAlbumId",
        Read = open_album_id,
        Notify = open_album_id_changed
    );

    #[qsignal]
    fn columns_changed(&mut self);
    #[qsignal]
    fn active_changed(&mut self);
    #[qsignal]
    fn open_album_id_changed(&mut self);
    /// Reloaded from `session::view`, or relaid for new `columns`.
    /// `reset` is false when the grid should keep its place. `columns`
    /// still has its old value at `modelAboutToBeReset`.
    #[qsignal]
    fn refreshed(&mut self, reset: bool);

    fn open_album_id(&self) -> i64 {
        self.open_album_id
    }

    /// Follows the view and the playing track from now on.
    #[qslot]
    fn watch(&mut self) {
        list_model::update_covers_on_ready(self.get_thread_handle(), |model| &model.cover_rows);
        session::on_change(self.get_thread_handle(), Change::View, |model| {
            model.refresh(true)
        });
        session::on_change(self.get_thread_handle(), Change::ViewRefreshed, |model| {
            model.refresh(false);
        });
        session::on_change(
            self.get_thread_handle(),
            Change::NowPlaying,
            Self::now_playing,
        );
    }

    fn set_columns(&mut self, columns: i32) {
        let columns = columns.max(1);
        if self.columns != columns {
            let active = self.active;
            self.reload(columns, active, false);
        }
    }

    fn set_active(&mut self, active: bool) {
        if self.active != active {
            let columns = self.columns;
            self.reload(columns, active, true);
        }
    }

    fn refresh(&mut self, reset: bool) {
        if self.active {
            let columns = self.columns;
            self.reload(columns, true, reset);
        }
    }

    fn reload(&mut self, columns: i32, active: bool, reset: bool) {
        let (view, catalog) = if active {
            (session::view(), session::catalog())
        } else {
            (Rc::default(), None)
        };
        let cover_rows = catalog
            .as_deref()
            .map(|catalog| grid_cover_rows(catalog, &view, width(columns)))
            .unwrap_or_default();
        let open = still_open(catalog.as_deref(), &view, self.open_id(), reset);
        self.begin_reset_model();
        let old = (self.columns, self.active, self.open_album_id);
        self.columns = columns;
        self.active = active;
        self.catalog = catalog;
        self.view = view;
        self.cover_rows = cover_rows;
        self.open = open;
        self.open_album_id = open.and_then(|album| self.album_id(album)).unwrap_or(-1);
        self.end_reset_model();
        if old.2 != self.open_album_id {
            self.open_album_id_changed();
        }
        if old.0 != columns {
            self.columns_changed();
        }
        if old.1 != active {
            self.active_changed();
        }
        self.refreshed(reset);
    }

    /// Marks the new track's tile playing and unmarks the old one's, in only
    /// the rows that hold them.
    fn now_playing(&mut self) {
        let playing = session::now_playing();
        let ids: Vec<i64> = [self.playing, playing].into_iter().flatten().collect();
        let columns = width(self.columns);
        let mut rows: Vec<i32> = albums::albums_showing(self.catalog.as_deref(), &self.view, &ids)
            .into_iter()
            .filter_map(|album| i32::try_from(album / columns).ok())
            .collect();
        rows.dedup();
        self.playing = playing;
        list_model::rows_changed(self, &rows);
    }

    #[qslot]
    fn toggle_album(&mut self, album_id: i64) {
        let open = if self.open_id() == Some(album_id) {
            None
        } else {
            album_index(self.catalog.as_deref(), &self.view, album_id)
        };
        self.set_open(open);
    }

    #[qslot]
    fn close_album(&mut self) {
        self.set_open(None);
    }

    fn set_open(&mut self, open: Option<usize>) {
        if open == self.open {
            return;
        }
        let columns = width(self.columns);
        let mut rows: Vec<i32> = [self.open, open]
            .into_iter()
            .flatten()
            .filter_map(|album| i32::try_from(album / columns).ok())
            .collect();
        rows.dedup();
        let id = open.and_then(|album| self.album_id(album)).unwrap_or(-1);
        self.open = open;
        self.open_album_id = id;
        list_model::rows_changed(self, &rows);
        self.open_album_id_changed();
    }

    fn open_id(&self) -> Option<i64> {
        (self.open_album_id >= 0).then_some(self.open_album_id)
    }

    /// The row that now holds the first album of row `row` of a grid that
    /// was `columns` wide.
    #[qslot]
    fn relaid_row(&self, row: i32, columns: i32) -> i32 {
        let row = usize::try_from(row).unwrap_or(0);
        let relaid = row_holding(row, width(columns), width(self.columns));
        i32::try_from(relaid).unwrap_or(i32::MAX)
    }

    fn album_id(&self, album: usize) -> Option<i64> {
        album_id(self.catalog.as_deref()?, &self.view, album)
    }
}

impl QAbstractItemModel for AlbumGridModel {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.row_total())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let tiles = usize::try_from(index.row())
            .ok()
            .and_then(|row| grid_row(self.view.albums.len(), width(self.columns), row))
            .map(|albums| Tiles {
                catalog: self.catalog.as_deref(),
                view: &self.view,
                open_tile: open_tile(self.open, &albums),
                playing: self.playing,
                albums,
            });
        list_model::data(ROLES, tiles.as_ref(), role)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.row_total(), parent)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

impl AlbumGridModel {
    fn row_total(&self) -> usize {
        self.view.albums.len().div_ceil(width(self.columns))
    }
}

fn album_id(catalog: &Catalog, view: &View, album: usize) -> Option<i64> {
    let first = *view.tracks.get(view.albums.get(album)?.start)?;
    Some(catalog.track(first)?.album_id)
}

fn album_index(catalog: Option<&Catalog>, view: &View, album_id: i64) -> Option<usize> {
    let catalog = catalog?;
    (0..view.albums.len()).find(|&album| self::album_id(catalog, view, album) == Some(album_id))
}

/// The open album after the grid reloads: none after a reset, else album
/// `open` wherever it now is, if it is still there.
fn still_open(
    catalog: Option<&Catalog>,
    view: &View,
    open: Option<i64>,
    reset: bool,
) -> Option<usize> {
    open.filter(|_| !reset)
        .and_then(|id| album_index(catalog, view, id))
}

/// The open album's place in the grid row of `albums`, or -1.
fn open_tile(open: Option<usize>, albums: &GridRow) -> i32 {
    open.filter(|album| albums.contains(album))
        .and_then(|album| i32::try_from(album - albums.start).ok())
        .unwrap_or(-1)
}

fn width(columns: i32) -> usize {
    usize::try_from(columns).unwrap_or(1).max(1)
}

/// The row of a grid `new_columns` wide that holds the first album of row
/// `row` of one `old_columns` wide.
fn row_holding(row: usize, old_columns: usize, new_columns: usize) -> usize {
    row.saturating_mul(old_columns) / new_columns.max(1)
}

fn grid_row(albums: usize, columns: usize, row: usize) -> Option<GridRow> {
    let start = row.checked_mul(columns)?;
    (start < albums).then(|| start..albums.min(start + columns))
}

fn grid_cover_rows(catalog: &Catalog, view: &View, columns: usize) -> CoverRows {
    let mut rows = covers::rows_by_cover(
        (0..view.albums.len()).map(|album| albums::album_cover(catalog, view, album)),
    );
    for grid_rows in rows.values_mut() {
        for row in grid_rows.iter_mut() {
            *row /= i32::try_from(columns).unwrap_or(i32::MAX);
        }
        grid_rows.dedup();
    }
    rows
}

#[cfg(test)]
#[path = "../tests/models/album_grid_test.rs"]
mod tests;
