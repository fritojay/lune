//! The queue panel's model: QML's view of [`QueueList`]. The playing row
//! comes from the player controller through the `currentRow` property.

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, text};
use crate::property::set;
use crate::qt::QtThread;
use lune_ui::services::session::{self, Change};
use lune_ui::state::queue::{QueueList, Queued};

/// Not [`list_model::Role`], whose row type can't borrow for any lifetime.
type Role = (&'static str, fn(&Queued<'_>) -> QVariant);

const ROLES: &[Role] = &[
    ("title", |q| text(q.title())),
    ("artist", |q| {
        q.artist().map_or_else(QVariant::default, |a| text(&a))
    }),
    ("duration", |q| {
        q.duration().map_or_else(QVariant::default, |d| text(&d))
    }),
    ("cover", |q| list_model::cover(q.art_id())),
    ("missing", |q| QVariant::from(&q.is_missing())),
];

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    pub struct QueueModel {
        current_row: i32,
        count: i32,
        total_duration: String,
        list: QueueList,
    }

    impl Default for QueueModel {
        fn default() -> Self {
            Self {
                current_row: -1,
                count: 0,
                total_duration: String::new(),
                list: QueueList::default(),
            }
        }
    }

    impl QueueModel {
        qproperty!(
            "currentRow",
            Member = current_row,
            Notify = current_row_changed
        );
        qproperty!("count", Read = count, Notify = count_changed);
        qproperty!(
            "totalDuration",
            Read = total_duration,
            Notify = total_duration_changed
        );

        #[qsignal]
        fn current_row_changed(&mut self);
        #[qsignal]
        fn count_changed(&mut self);
        #[qsignal]
        fn total_duration_changed(&mut self);
        /// After each reset, which keeps the queue's place.
        #[qsignal]
        fn refreshed(&mut self);

        fn count(&self) -> i32 {
            self.count
        }

        fn total_duration(&self) -> &String {
            &self.total_duration
        }

        /// Follows the queue from now on.
        #[qslot]
        fn watch(&mut self) {
            list_model::update_covers_on_ready(QtThread(self.get_thread_handle()), |model| {
                model.list.cover_rows()
            });
            for change in [Change::Catalog, Change::Missing, Change::Queue] {
                session::on_change(QtThread(self.get_thread_handle()), change, Self::refresh)
                    .detach();
            }
        }

        fn refresh(&mut self) {
            let list = QueueList::current();
            let count = i32::try_from(list.len()).unwrap_or(i32::MAX);
            let total_duration = list.total_duration().to_owned();
            self.begin_reset_model();
            self.list = list;
            self.end_reset_model();
            set!(self.count, count_changed, count);
            set!(self.total_duration, total_duration_changed, total_duration);
            self.refreshed();
        }

        fn queued(&self, row: i32) -> Option<Queued<'_>> {
            self.list.get(usize::try_from(row).ok()?)
        }
    }

    impl QAbstractItemModel for QueueModel {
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
            list_model::data(ROLES, self.queued(index.row()).as_ref(), role)
        }

        fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
            list_model::role_names(ROLES)
        }
    }
}

pub use model::QueueModel;
