//! The grouping bar's list: every source the main pane can show, and which
//! one it shows.

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::Grouping;
use lune_core::Source as Shown;
use qtbridge::{QAbstractItemModel, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::services::session::{self, Change};

/// One button of the grouping bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Grouping(Grouping),
    Playlists,
}

impl Tab {
    /// What choosing it shows. A playlist source picks which playlist.
    fn source(self) -> Shown {
        match self {
            Self::Grouping(grouping) => Shown::Library(grouping),
            Self::Playlists => Shown::Playlist { id: None },
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Grouping(grouping) => match grouping {
                Grouping::AlbumArtist => "Album Artists",
                Grouping::Artist => "Artists",
                Grouping::Album => "Albums",
                Grouping::Year => "Years",
                Grouping::Genre => "Genres",
                Grouping::FileType => "File Types",
                Grouping::RecentlyAdded => "Recently Added",
                Grouping::RecentlyPlayed => "Recently Played",
            },
            Self::Playlists => "Playlists",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Grouping(grouping) => grouping.name(),
            Self::Playlists => "playlists",
        }
    }

    pub(crate) fn from_id(source_id: &str) -> Option<Tab> {
        Tab::all_tabs().find(|&t| t.id() == source_id)
    }

    pub(crate) fn all_tabs() -> impl Iterator<Item = Tab> {
        Grouping::ALL
            .into_iter()
            .map(Tab::Grouping)
            .chain([Tab::Playlists])
    }
}

/// The kind of `source`, as QML names it: `Filters.sourceKind` and each
/// row's `kind`.
pub fn kind(source: Shown) -> &'static str {
    match source {
        Shown::Library(_) => "grouping",
        Shown::Playlist { .. } => "playlists",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Source {
    tab: Tab,
    /// Whether the main pane shows it.
    current: bool,
}

/// `sourceId` is what QML passes back when a source is chosen: a grouping's
/// `Grouping::name` or "playlists".
const ROLES: &[Role<Source>] = &[
    ("title", |s| text(s.tab.title())),
    ("kind", |s| text(kind(s.tab.source()))),
    ("sourceId", |s| text(s.tab.id())),
    ("current", |s| QVariant::from(&s.current)),
];

fn sources(current: Shown) -> Vec<Source> {
    Tab::all_tabs()
        .map(|tab| Source {
            tab,
            current: shows(tab.source(), current),
        })
        .collect()
}

/// Whether `current` belongs to the tab that shows `tab`: every playlist
/// belongs to the Playlists tab.
fn shows(tab: Shown, current: Shown) -> bool {
    match (tab, current) {
        (Shown::Playlist { .. }, Shown::Playlist { .. }) => true,
        _ => tab == current,
    }
}

fn changed_rows(old: &[Source], new: &[Source]) -> Vec<i32> {
    (0..)
        .zip(old.iter().zip(new))
        .filter(|(_, (old, new))| old != new)
        .map(|(row, _)| row)
        .collect()
}

#[qobject(Base = QAbstractItemModel, ConvertToCamelCase)]
mod model {
    use super::*;

    pub struct SourcesModel {
        sources: Vec<Source>,
    }

    impl Default for SourcesModel {
        fn default() -> Self {
            Self {
                sources: sources(session::browse().source),
            }
        }
    }

    impl SourcesModel {
        /// Follows the source the main pane shows from now on.
        #[qslot]
        fn watch(&mut self) {
            session::on_change(self.get_thread_handle(), Change::Browse, Self::browsed);
        }

        fn browsed(&mut self) {
            self.show(session::browse().source);
        }

        /// Marks the chosen row current at once: the `Change::Browse` that the
        /// choice causes arrives queued, and until then the bar would still
        /// show the old source.
        #[qslot]
        fn choose(&mut self, source_id: String) {
            let Some(source) = self.sources.iter().find(|&&src| src.tab.id() == source_id) else {
                return;
            };
            let shown = source.tab.source();
            self.show(shown);
        }

        fn show(&mut self, current: Shown) {
            let sources = sources(current);
            let changed = changed_rows(&self.sources, &sources);
            if changed.is_empty() {
                return;
            }
            self.sources = sources;
            list_model::rows_changed(self, &changed);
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
            list_model::data(ROLES, list_model::item(&self.sources, index.row()), role)
        }

        fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
            list_model::role_names(ROLES)
        }
    }
}

pub use model::SourcesModel;

#[cfg(test)]
#[path = "../tests/models/sources_test.rs"]
mod tests;
