//! The queue panel. It shows a copy of the queue's track ids, taken on
//! `refresh()` after every edit; the playing row comes from the player
//! controller through the `currentRow` property. Queued tracks whose files
//! are missing are flagged, as playback skips them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::{Catalog, ListTrack, MissingTrack};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, text};
use crate::services::covers::{self, CoverRows};
use crate::services::format;
use crate::services::property::set;
use crate::services::session::{self, Change};

/// A queued track: in the library, missing its file, or removed from the
/// library (still listed until the queue is loaded again).
enum Queued<'a> {
    Listed(&'a ListTrack),
    Missing(&'a MissingTrack),
    Removed,
}

/// Not [`list_model::Role`], whose row type can't borrow for any lifetime.
type Role = (&'static str, fn(&Queued<'_>) -> QVariant);

const ROLES: &[Role] = &[
    ("title", |q| match q {
        Queued::Listed(t) => text(&t.title),
        Queued::Missing(t) => text(&t.title),
        Queued::Removed => text("(missing)"),
    }),
    ("artist", |q| match q {
        Queued::Listed(ListTrack { artist, .. }) | Queued::Missing(MissingTrack { artist, .. }) => {
            text(&format::artist(artist.as_deref().unwrap_or_default()))
        }
        Queued::Removed => QVariant::default(),
    }),
    ("duration", |q| match q {
        Queued::Listed(t) => text(&format::duration(t.duration_ms)),
        _ => QVariant::default(),
    }),
    ("cover", |q| match q {
        Queued::Listed(t) => covers::url(t.art_id),
        _ => QVariant::default(),
    }),
    ("missing", |q| {
        QVariant::from(&matches!(q, Queued::Missing(_)))
    }),
];

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    pub struct QueueModel {
        current_row: i32,
        count: i32,
        total_duration: String,
        track_ids: Vec<i64>,
        catalog: Option<Rc<Catalog>>,
        /// The queued tracks whose files are missing (not in the catalog).
        missing: HashMap<i64, MissingTrack>,
        /// The rows showing each cover, so a finished cover doesn't scan the queue.
        cover_rows: CoverRows,
    }

    impl Default for QueueModel {
        fn default() -> Self {
            Self {
                current_row: -1,
                count: 0,
                total_duration: String::new(),
                track_ids: Vec::new(),
                catalog: None,
                missing: HashMap::new(),
                cover_rows: CoverRows::new(),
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
            covers::update_rows_on_ready(self.get_thread_handle(), |model| &model.cover_rows);
            for change in [Change::Catalog, Change::Missing, Change::Queue] {
                session::on_change(self.get_thread_handle(), change, Self::refresh);
            }
        }

        fn refresh(&mut self) {
            let track_ids: Vec<i64> = session::lock_queue()
                .items()
                .iter()
                .map(|item| item.track_id)
                .collect();
            let catalog = session::catalog();
            let total: u64 = catalog.as_ref().map_or(0, |c| {
                track_ids
                    .iter()
                    .filter_map(|&id| c.by_id(id))
                    .map(|t| t.duration_ms)
                    .sum()
            });
            let cover_rows = cover_rows(catalog.as_deref(), &track_ids);
            let missing = queued_missing(&session::missing(), &track_ids);
            let count = i32::try_from(track_ids.len()).unwrap_or(i32::MAX);
            self.begin_reset_model();
            self.track_ids = track_ids;
            self.catalog = catalog;
            self.missing = missing;
            self.cover_rows = cover_rows;
            self.end_reset_model();
            set!(self.count, count_changed, count);
            set!(
                self.total_duration,
                total_duration_changed,
                format::long_duration(total)
            );
            self.refreshed();
        }

        fn queued(&self, row: i32) -> Option<Queued<'_>> {
            let &id = list_model::item(&self.track_ids, row)?;
            Some(
                if let Some(track) = self.catalog.as_ref().and_then(|c| c.by_id(id)) {
                    Queued::Listed(track)
                } else if let Some(track) = self.missing.get(&id) {
                    Queued::Missing(track)
                } else {
                    Queued::Removed
                },
            )
        }
    }

    impl QAbstractItemModel for QueueModel {
        fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
            list_model::index(self, row, column, parent, self.track_ids.len())
        }

        fn parent(&self, _child: &QModelIndex) -> QModelIndex {
            QModelIndex::default()
        }

        fn row_count(&self, parent: &QModelIndex) -> i32 {
            list_model::row_count(self.track_ids.len(), parent)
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

fn cover_rows(catalog: Option<&Catalog>, track_ids: &[i64]) -> CoverRows {
    covers::rows_by_cover(track_ids.iter().map(|&id| catalog?.by_id(id)?.art_id))
}

fn queued_missing(missing: &[MissingTrack], track_ids: &[i64]) -> HashMap<i64, MissingTrack> {
    if missing.is_empty() {
        return HashMap::new();
    }
    let queued: HashSet<i64> = track_ids.iter().copied().collect();
    missing
        .iter()
        .filter(|track| queued.contains(&track.id))
        .map(|track| (track.id, track.clone()))
        .collect()
}

#[cfg(test)]
#[path = "../tests/models/queue_test.rs"]
mod tests;
