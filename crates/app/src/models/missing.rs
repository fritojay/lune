//! The Unavailable Tracks model: QML's view of [`missing::rows`], a copy of
//! the list taken after each change.

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::missing::{self, MissingRow};

const ROLES: &[Role<MissingRow>] = &[
    ("label", |r| text(&r.label)),
    ("path", |r| text(&r.path)),
    // A JavaScript time, so QML can show it as a local date.
    ("missingSince", |r| QVariant::from(&r.missing_since_ms)),
    ("trackId", |r| QVariant::from(&r.track_id)),
];

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    #[derive(Default)]
    pub struct MissingModel {
        rows: Vec<MissingRow>,
    }

    impl MissingModel {
        /// Follows the session's list from now on.
        #[qslot]
        fn watch(&mut self) {
            session::on_change(
                QtThread(self.get_thread_handle()),
                Change::Missing,
                Self::refresh,
            )
            .detach();
        }

        fn refresh(&mut self) {
            let rows = missing::rows();
            self.begin_reset_model();
            self.rows = rows;
            self.end_reset_model();
        }
    }

    impl QAbstractItemModel for MissingModel {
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
            list_model::data(ROLES, list_model::item(&self.rows, index.row()), role)
        }

        fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
            list_model::role_names(ROLES)
        }
    }
}

pub use model::MissingModel;
