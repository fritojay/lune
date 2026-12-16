//! The Unavailable Tracks list: tracks whose files a scan no longer finds.
//! It shows a copy of the list, taken after each change.

use lune_core::MissingTrack;
use qtbridge::{QListModel, QListModelBase, QModelItem, QmlObject, qobject};

use crate::services::format;
use crate::services::session::{self, Change};

/// A row as QML reads it: each field is the role of the same name.
#[derive(Clone, Default, QModelItem)]
#[expect(non_snake_case, reason = "the fields name QML's roles")]
pub struct MissingRow {
    label: String,
    path: String,
    // A JavaScript time, so QML can show it as a local date.
    missingSince: f64,
    trackId: i64,
}

#[qobject(Base = QListModel, ConvertToCamelCase)]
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
            let qt_thread = self.get_thread_handle();
            session::subscribe(Change::Missing, move || qt_thread.invoke_mut(Self::reset));
        }
    }

    impl QListModel for MissingModel {
        type Item = MissingRow;

        fn len(&self) -> usize {
            self.rows.len()
        }

        fn get(&self, index: usize) -> Option<&MissingRow> {
            self.rows.get(index)
        }

        fn reset_unnotified(&mut self) {
            self.rows = session::missing().iter().map(row).collect();
        }
    }
}

pub use model::MissingModel;

fn row(track: &MissingTrack) -> MissingRow {
    MissingRow {
        label: label(track),
        path: track.path.display().to_string(),
        missingSince: format::epoch_ms(track.missing_ns),
        trackId: track.id,
    }
}

/// Built here rather than with QML's `arg()`, which would also fill in
/// placeholders such as `%2` that the tag text itself contains.
fn label(track: &MissingTrack) -> String {
    format!(
        "{} – {} · {}",
        track.title,
        format::artist(track.artist.as_deref().unwrap_or_default()),
        format::album(&track.album)
    )
}

#[cfg(test)]
#[path = "../tests/models/missing_test.rs"]
mod tests;
