//! The album grid's model: QML's view of [`AlbumGrid`]. Each row holds up
//! to `columns` albums, so QML can open an album's tracks between two rows.

use cxx_qt_lib::{
    QHash, QHashPair_i32_QByteArray, QList, QMap, QMapPair_QString_QVariant, QModelIndex, QString,
    QVariant,
};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::albums;
use crate::models::list_model;
use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::album_grid::{AlbumGrid, Tiles};
use lune_ui::state::albums::Album;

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

type Role = (&'static str, fn(&Tiles<'_>) -> QVariant);

/// `openTile` is the open album's place in the row, or -1.
const ROLES: &[Role] = &[
    ("albums", |t| {
        let mut tiles = QList::<QVariant>::default();
        for album in &t.albums {
            tiles.append(tile(album));
        }
        QVariant::from(&tiles)
    }),
    ("openTile", |t| {
        QVariant::from(&list_model::row(t.open_tile))
    }),
];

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

#[derive(Default)]
pub struct AlbumGridModel {
    grid: AlbumGrid,
}

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
impl AlbumGridModel {
    qproperty!(
        "columns",
        Read = columns,
        Write = set_columns,
        Notify = columns_changed
    );
    // Off while the grid is hidden, so it holds no albums and skips
    // reloading on every view change.
    qproperty!(
        "active",
        Read = active,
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

    fn columns(&self) -> i32 {
        i32::try_from(self.grid.columns()).unwrap_or(i32::MAX)
    }

    fn active(&self) -> bool {
        self.grid.active()
    }

    fn open_album_id(&self) -> i64 {
        self.grid.open_album_id().unwrap_or(-1)
    }

    /// Follows the view and the playing track from now on.
    #[qslot]
    fn watch(&mut self) {
        list_model::update_covers_on_ready(QtThread(self.get_thread_handle()), |model| {
            model.grid.cover_rows()
        });
        session::on_change(QtThread(self.get_thread_handle()), Change::View, |model| {
            model.refresh(true)
        })
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::ViewRefreshed,
            |model| {
                model.refresh(false);
            },
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::NowPlaying,
            |model| {
                let rows = model.grid.now_playing();
                list_model::rows_changed(model, &rows);
            },
        )
        .detach();
    }

    fn set_columns(&mut self, columns: i32) {
        let columns = width(columns);
        if self.grid.columns() != columns {
            self.reload(columns, self.grid.active(), false);
        }
    }

    fn set_active(&mut self, active: bool) {
        if self.grid.active() != active {
            self.reload(self.grid.columns(), active, true);
        }
    }

    fn refresh(&mut self, reset: bool) {
        if self.grid.active() {
            self.reload(self.grid.columns(), true, reset);
        }
    }

    fn reload(&mut self, columns: usize, active: bool, reset: bool) {
        let grid = self.grid.reloaded(columns, active, reset);
        self.begin_reset_model();
        let old = std::mem::replace(&mut self.grid, grid);
        self.end_reset_model();
        if old.open_album_id() != self.grid.open_album_id() {
            self.open_album_id_changed();
        }
        if old.columns() != self.grid.columns() {
            self.columns_changed();
        }
        if old.active() != self.grid.active() {
            self.active_changed();
        }
        self.refreshed(reset);
    }

    #[qslot]
    fn toggle_album(&mut self, album_id: i64) {
        let rows = self.grid.toggle_album(album_id);
        self.opened(rows);
    }

    #[qslot]
    fn close_album(&mut self) {
        let rows = self.grid.close_album();
        self.opened(rows);
    }

    fn opened(&mut self, rows: Option<Vec<usize>>) {
        if let Some(rows) = rows {
            list_model::rows_changed(self, &rows);
            self.open_album_id_changed();
        }
    }

    /// The row that now holds the first album of row `row` of a grid that
    /// was `columns` wide.
    #[qslot]
    fn relaid_row(&self, row: i32, columns: i32) -> i32 {
        let row = usize::try_from(row).unwrap_or(0);
        let relaid = self.grid.relaid_row(row, width(columns));
        i32::try_from(relaid).unwrap_or(i32::MAX)
    }
}

impl QAbstractItemModel for AlbumGridModel {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.grid.row_count())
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
            .and_then(|row| self.grid.row(row));
        list_model::data(ROLES, tiles.as_ref(), role)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.grid.row_count(), parent)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

fn width(columns: i32) -> usize {
    usize::try_from(columns).unwrap_or(1).max(1)
}
