//! The main pane's track list model: QML's view of [`AlbumList`]. A
//! track's place in the view is its album's `firstIndex` plus its position
//! in the album. With `oneAlbum` set, it shows only the view's rows of album
//! `albumId`.

use cxx_qt_lib::{
    QHash, QHashPair_i32_QByteArray, QMap, QMapPair_QString_QVariant, QModelIndex, QString,
    QStringList, QVariant,
};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, text};
use crate::property::set;
use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::albums::{Album, AlbumList};

/// Not [`list_model::Role`], whose row type can't borrow for any lifetime.
pub type Role = (&'static str, fn(&Album<'_>) -> QVariant);

pub const ROLES: &[Role] = &[
    ("albumTitle", |a| text(&a.title())),
    ("albumArtist", |a| text(&a.artist())),
    ("year", |a| text(&a.year())),
    ("genre", |a| text(a.genre())),
    ("duration", |a| text(&a.duration())),
    ("cover", |a| list_model::cover(a.cover())),
    ("albumId", |a| QVariant::from(&a.album_id())),
    ("firstIndex", |a| count(a.first_index())),
    ("trackCount", |a| count(a.track_count())),
    ("albumTrackCount", |a| count(a.album_track_count())),
    ("header", |a| QVariant::from(&a.is_header())),
    ("footer", |a| QVariant::from(&a.is_footer())),
    ("trackColumns", track_columns),
    // Of the tracks shown, or -1.
    ("playingIndex", |a| {
        QVariant::from(&list_model::row(a.playing_index()))
    }),
];

fn count(n: usize) -> QVariant {
    QVariant::from(&i32::try_from(n).unwrap_or(i32::MAX))
}

/// Each shown column's text for each track, by column name.
fn track_columns(album: &Album<'_>) -> QVariant {
    let mut columns = QMap::<QMapPair_QString_QVariant>::default();
    for (column, texts) in album.track_columns() {
        let texts: QStringList = texts.iter().map(QString::from).collect();
        columns.insert(QString::from(column.name()), QVariant::from(&texts));
    }
    QVariant::from(&columns)
}

#[derive(Default)]
pub struct AlbumListModel {
    album_count: i32,
    list: AlbumList,
}

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
impl AlbumListModel {
    qproperty!(
        "albumCount",
        Read = album_count,
        Notify = album_count_changed
    );
    qproperty!(
        "oneAlbum",
        Read = one_album,
        Write = set_one_album,
        Notify = one_album_changed
    );
    // With `oneAlbum`, the album shown; -1 shows none.
    qproperty!(
        "albumId",
        Read = album_id,
        Write = set_album_id,
        Notify = album_id_changed
    );

    #[qsignal]
    fn album_count_changed(&mut self);
    #[qsignal]
    fn one_album_changed(&mut self);
    #[qsignal]
    fn album_id_changed(&mut self);
    /// Reloaded from `session::view`. `reset` is false when the list
    /// should keep its position (a rescan).
    #[qsignal]
    fn refreshed(&mut self, reset: bool);

    fn album_count(&self) -> i32 {
        self.album_count
    }

    fn one_album(&self) -> bool {
        self.list.one_album()
    }

    fn album_id(&self) -> i64 {
        self.list.album_id().unwrap_or(-1)
    }

    /// Follows the view, the playing track, and the columns from now on.
    #[qslot]
    fn watch(&mut self) {
        list_model::update_covers_on_ready(QtThread(self.get_thread_handle()), |model| {
            model.list.cover_rows()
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
                let rows = model.list.now_playing();
                list_model::rows_changed(model, &rows);
            },
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Columns,
            |model| {
                model.list.columns_changed();
                let rows = model.list.len();
                list_model::all_rows_changed(model, rows);
            },
        )
        .detach();
    }

    fn set_one_album(&mut self, one_album: bool) {
        if self.list.one_album() != one_album {
            self.list.set_shown(one_album, self.list.album_id());
            self.one_album_changed();
            self.refresh(true);
        }
    }

    fn set_album_id(&mut self, album_id: i64) {
        let album_id = (album_id >= 0).then_some(album_id);
        if self.list.album_id() != album_id {
            self.list.set_shown(self.list.one_album(), album_id);
            self.album_id_changed();
            self.refresh(true);
        }
    }

    fn refresh(&mut self, reset: bool) {
        let list = self.list.reloaded();
        let count = i32::try_from(list.album_count()).unwrap_or(i32::MAX);
        self.begin_reset_model();
        self.list = list;
        self.end_reset_model();
        set!(self.album_count, album_count_changed, count);
        self.refreshed(reset);
    }
}

impl QAbstractItemModel for AlbumListModel {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.list.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.list.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let album = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.list.get(row));
        list_model::data(ROLES, album.as_ref(), role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

#[cfg(test)]
#[path = "../tests/models/albums_test.rs"]
mod tests;
