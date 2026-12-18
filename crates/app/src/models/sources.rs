//! The grouping bar's model: QML's view of [`Sources`].

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use qtbridge::{QAbstractItemModel, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::sources::{Source, Sources, Tab, kind};

/// `sourceId` is what QML passes back when a source is chosen: a grouping's
/// `Grouping::name` or "playlists".
const ROLES: &[Role<Source>] = &[
    ("title", |s| text(s.tab.title())),
    ("kind", |s| text(kind(s.tab.source()))),
    ("sourceId", |s| text(s.tab.id())),
    ("current", |s| QVariant::from(&s.current)),
];

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    #[derive(Default)]
    pub struct SourcesModel {
        sources: Sources,
    }

    impl SourcesModel {
        /// Follows the source the main pane shows from now on.
        #[qslot]
        fn watch(&mut self) {
            session::on_change(
                QtThread(self.get_thread_handle()),
                Change::Browse,
                |model| {
                    let changed = model.sources.browsed();
                    list_model::rows_changed(model, &changed);
                },
            )
            .detach();
        }

        #[qslot]
        fn choose(&mut self, source_id: String) {
            if let Some(tab) = Tab::from_id(&source_id) {
                let changed = self.sources.choose(tab);
                list_model::rows_changed(self, &changed);
            }
        }
    }

    impl QAbstractItemModel for SourcesModel {
        fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
            list_model::index(self, row, column, parent, self.sources.len())
        }

        fn parent(&self, _child: &QModelIndex) -> QModelIndex {
            QModelIndex::default()
        }

        fn row_count(&self, parent: &QModelIndex) -> i32 {
            list_model::row_count(self.sources.len(), parent)
        }

        fn column_count(&self, parent: &QModelIndex) -> i32 {
            list_model::column_count(parent)
        }

        fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
            let source = usize::try_from(index.row())
                .ok()
                .and_then(|row| self.sources.get(row));
            list_model::data(ROLES, source, role)
        }

        fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
            list_model::role_names(ROLES)
        }
    }
}

pub use model::SourcesModel;
