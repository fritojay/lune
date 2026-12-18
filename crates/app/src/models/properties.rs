//! The Properties dialog's model: QML's view of one track's [`Shown`]
//! properties, read in the background by a [`Reader`].

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::platform::clipboard;
use crate::property::set;
use crate::qt::QtThread;
use lune_ui::state::properties::{GONE, Reader, Row, Selected, Shown, UNREADABLE, selected_last};

const ROLES: &[Role<Row>] = &[
    ("section", |r| text(&r.section)),
    ("name", |r| text(&r.name)),
    ("value", |r| text(&r.value)),
    ("date", |r| {
        r.date_ms
            .map_or_else(QVariant::default, |ms| QVariant::from(&ms))
    }),
];

#[derive(Default)]
pub struct TrackProperties {
    title: String,
    loading: bool,
    found: bool,
    revealable: bool,
    message: String,
    shown: Shown,
    reader: Reader,
}

#[qobject(Singleton, Base = QAbstractItemModel, ConvertToCamelCase)]
impl TrackProperties {
    qproperty!("title", Read = title, Notify = title_changed);
    qproperty!("loading", Read = loading, Notify = loading_changed);
    qproperty!("found", Read = found, Notify = found_changed);
    qproperty!("revealable", Read = revealable, Notify = revealable_changed);
    qproperty!("message", Read = message, Notify = message_changed);

    #[qsignal]
    fn title_changed(&mut self);
    #[qsignal]
    fn loading_changed(&mut self);
    #[qsignal]
    fn found_changed(&mut self);
    #[qsignal]
    fn revealable_changed(&mut self);
    #[qsignal]
    fn message_changed(&mut self);
    #[qsignal]
    fn shown(&mut self);

    fn title(&self) -> &String {
        &self.title
    }

    fn loading(&self) -> bool {
        self.loading
    }

    fn found(&self) -> bool {
        self.found
    }

    fn revealable(&self) -> bool {
        self.revealable
    }

    fn message(&self) -> &String {
        &self.message
    }

    #[qslot]
    fn show(&mut self, track_id: i64) {
        let generation = self.open(Shown::default(), true);
        let handle = QtThread(self.get_thread_handle());
        if !self
            .reader
            .request(generation, track_id, handle, Self::read)
        {
            self.read(generation, Shown::message(UNREADABLE));
        }
    }

    #[qslot]
    fn show_selected(
        &mut self,
        view_track_id: i64,
        view_selected_at: i64,
        queue_track_id: i64,
        queue_selected_at: i64,
    ) {
        let selected = |track_id: i64, selected_at| Selected {
            track_id: (track_id >= 0).then_some(track_id),
            selected_at,
        };
        match selected_last([
            selected(view_track_id, view_selected_at),
            selected(queue_track_id, queue_selected_at),
        ]) {
            Some(Selected {
                track_id: Some(track_id),
                ..
            }) => self.show(track_id),
            Some(_) => {
                self.open(Shown::message(GONE), false);
            }
            None => {}
        }
    }

    /// Shows `shown` in the dialog, asking for it, and returns the new
    /// generation.
    fn open(&mut self, shown: Shown, loading: bool) -> u64 {
        let generation = self.reader.next_generation();
        self.display(shown);
        set!(self.loading, loading_changed, loading);
        self.shown();
        generation
    }

    fn read(&mut self, generation: u64, shown: Shown) {
        if self.reader.is_current(generation) {
            self.display(shown);
            set!(self.loading, loading_changed, false);
        }
    }

    fn display(&mut self, shown: Shown) {
        let found = shown.found();
        let revealable = shown.file.is_some();
        let title = shown.title.clone();
        let message = shown.message.clone();
        self.begin_reset_model();
        self.shown = shown;
        self.end_reset_model();
        set!(self.title, title_changed, title);
        set!(self.message, message_changed, message);
        set!(self.found, found_changed, found);
        set!(self.revealable, revealable_changed, revealable);
    }

    #[qslot]
    fn copy_json(&self) {
        if !self.shown.json.is_empty() {
            clipboard::set_text(&self.shown.json);
        }
    }

    #[qslot]
    fn show_in_folder(&self) {
        self.shown.show_in_folder();
    }
}

impl QAbstractItemModel for TrackProperties {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.shown.rows.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.shown.rows.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        list_model::data(ROLES, list_model::item(&self.shown.rows, index.row()), role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}
