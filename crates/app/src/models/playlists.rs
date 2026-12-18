//! The playlists model: QML's view of [`Playlists`], and its edits.

use std::path::PathBuf;

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QUrl, QVariant};
use lune_core::Playlist;
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::property::set;
use crate::qt::{QtThread, indices};
use lune_ui::services::session::{self, Change};
use lune_ui::state::playlists::{self, Playlists as State};

/// `label`, `detail`, `count` and `all` are the filter pane's roles.
const ROLES: &[Role<Playlist>] = &[
    ("playlistId", |p| text(&p.id.to_string())),
    ("menuText", |p| text(&menu_text(&p.name))),
    ("label", |p| text(&p.name)),
    ("detail", |_| text("")),
    ("count", |p| {
        QVariant::from(&i32::try_from(p.track_ids.len()).unwrap_or(i32::MAX))
    }),
    ("all", |_| QVariant::from(&false)),
];

#[derive(Default)]
pub struct Playlists {
    count: i32,
    loaded: bool,
    current_row: i32,
    state: State,
}

#[qobject(Singleton, Base = QAbstractItemModel, ConvertToCamelCase)]
impl Playlists {
    qproperty!("count", Read = count, Notify = count_changed);
    qproperty!("loaded", Read = loaded, Notify = loaded_changed);
    qproperty!(
        "currentRow",
        Read = current_row,
        Notify = current_row_changed
    );

    #[qsignal]
    fn count_changed(&mut self);
    #[qsignal]
    fn loaded_changed(&mut self);
    #[qsignal]
    fn current_row_changed(&mut self);
    #[qsignal]
    fn playlist_chosen(&mut self, id: String);

    fn count(&self) -> i32 {
        self.count
    }

    fn loaded(&self) -> bool {
        self.loaded
    }

    fn current_row(&self) -> i32 {
        self.current_row
    }

    /// Lists the playlists, and follows them from now on.
    #[qslot]
    fn init(&mut self) {
        self.refresh();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Playlists,
            Self::refresh,
        )
        .detach();
        session::on_change(
            QtThread(self.get_thread_handle()),
            Change::Browse,
            |model| {
                model.state.show_current();
                model.sync();
            },
        )
        .detach();
    }

    fn refresh(&mut self) {
        let playlists = State::current();
        self.begin_reset_model();
        self.state.set(playlists);
        self.end_reset_model();
        self.sync();
    }

    fn sync(&mut self) {
        let count = i32::try_from(self.state.len()).unwrap_or(i32::MAX);
        set!(self.count, count_changed, count);
        set!(self.loaded, loaded_changed, self.state.loaded());
        let row = list_model::row(self.state.current_row());
        set!(self.current_row, current_row_changed, row);
    }

    #[qslot]
    fn select(&mut self, row: i32) {
        if let Some(id) = usize::try_from(row)
            .ok()
            .and_then(|row| self.state.select(row))
        {
            self.playlist_chosen(id.to_string());
        }
    }

    #[qslot]
    fn id_at(&self, row: i32) -> String {
        self.at(row)
            .map(|playlist| playlist.id.to_string())
            .unwrap_or_default()
    }

    #[qslot]
    fn name_at(&self, row: i32) -> String {
        self.at(row)
            .map(|playlist| playlist.name.clone())
            .unwrap_or_default()
    }

    fn at(&self, row: i32) -> Option<&Playlist> {
        self.state.get(usize::try_from(row).ok()?)
    }

    #[qslot]
    fn create(&mut self, name: String, track_ids: Vec<i64>) -> String {
        playlists::create(&name, track_ids)
            .map(|id| id.to_string())
            .unwrap_or_default()
    }

    #[qslot]
    fn rename(&mut self, id: String, name: String) {
        if let Ok(id) = id.parse() {
            playlists::rename(id, &name);
        }
    }

    #[qslot]
    fn remove(&mut self, id: String) {
        if let Ok(id) = id.parse() {
            playlists::remove(id);
        }
    }

    #[qslot]
    fn remove_tracks(&mut self, rows: Vec<i32>) {
        playlists::remove_tracks(&indices(&rows));
    }

    #[qslot]
    fn move_tracks(&mut self, rows: Vec<i32>, to: i32) {
        if let Ok(to) = usize::try_from(to) {
            playlists::move_tracks(&indices(&rows), to);
        }
    }

    /// `file` is a local `file:` URL, as a file dialog returns.
    #[qslot]
    fn export_playlist(&self, id: String, file: String) -> String {
        let (Ok(id), Some(target)) = (id.parse(), local_file(&file)) else {
            return String::new();
        };
        playlists::export(id, &target).unwrap_or_default()
    }

    /// `file` is a local `file:` URL, as a file dialog returns.
    #[qslot]
    fn import_playlist(&mut self, file: String) -> String {
        let Some(path) = local_file(&file) else {
            return String::new();
        };
        let import = playlists::import(&path);
        if let Some(id) = import.made {
            self.playlist_chosen(id.to_string());
        }
        import.message
    }

    #[qslot(qml_name = "suggestedName")]
    fn suggested_name_from_qml(&self, base: String) -> String {
        playlists::suggested_name(&base)
    }
}

impl QAbstractItemModel for Playlists {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.state.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.state.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let playlist = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.state.get(row));
        list_model::data(ROLES, playlist, role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

/// `name` as a menu item shows it: as written, so `&` isn't a mnemonic
/// and markup isn't styled. A word joiner after `<` keeps it from opening
/// a tag, and shows nothing.
fn menu_text(name: &str) -> String {
    name.replace('&', "&&").replace('<', "<\u{2060}")
}

fn local_file(url: &str) -> Option<PathBuf> {
    let path = QUrl::from(url).to_local_file()?.to_string();
    if path.is_empty() {
        tracing::warn!(url, "not a local file");
        return None;
    }
    Some(PathBuf::from(path))
}

#[cfg(test)]
#[path = "../tests/models/playlists_test.rs"]
mod tests;
