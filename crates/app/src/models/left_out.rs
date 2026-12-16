//! The Files Not Added list: what the scans saw but didn't add, with why.

use std::sync::Arc;

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::{LeftOut, LeftOutReason};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::services::session::{self, Change};

const ROLES: &[Role<LeftOut>] = &[
    ("path", |f| text(&f.path.display().to_string())),
    ("reason", |f| text(&reason(&f.reason))),
];

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    #[derive(Default)]
    pub struct LeftOutModel {
        files: Arc<Vec<LeftOut>>,
    }

    impl LeftOutModel {
        /// Follows the session's list from now on.
        #[qslot]
        fn watch(&mut self) {
            session::on_change(self.get_thread_handle(), Change::LeftOut, Self::refresh);
        }

        fn refresh(&mut self) {
            let files = session::left_out();
            self.begin_reset_model();
            self.files = files;
            self.end_reset_model();
        }
    }

    impl QAbstractItemModel for LeftOutModel {
        fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
            list_model::index(self, row, column, parent, self.files.len())
        }

        fn parent(&self, _child: &QModelIndex) -> QModelIndex {
            QModelIndex::default()
        }

        fn row_count(&self, parent: &QModelIndex) -> i32 {
            list_model::row_count(self.files.len(), parent)
        }

        fn column_count(&self, parent: &QModelIndex) -> i32 {
            list_model::column_count(parent)
        }

        fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
            list_model::data(ROLES, list_model::item(&self.files, index.row()), role)
        }

        fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
            list_model::role_names(ROLES)
        }
    }
}

pub use model::LeftOutModel;

fn reason(reason: &LeftOutReason) -> String {
    match reason {
        LeftOutReason::Tags(cause) => format!("Tags couldn't be read: {cause}"),
        LeftOutReason::Link => "Linked file; links aren't followed".to_owned(),
        LeftOutReason::NonUtf8Name => "Name isn't valid UTF-8".to_owned(),
        LeftOutReason::Unreadable(cause) => format!("Couldn't be opened: {cause}"),
        LeftOutReason::UnsupportedCodec(codec) => {
            format!("Can't be played: {codec} isn't supported")
        }
    }
}

#[cfg(test)]
#[path = "../tests/models/left_out_test.rs"]
mod tests;
