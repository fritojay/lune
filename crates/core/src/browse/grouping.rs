//! The groupings the quick-filter buttons pick, each a field listed in an
//! order, and where the main pane's tracks come from.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::field::Field;
use super::order::{Direction, Order};
use super::{from_serde_name, serde_names};
use crate::lists::ListId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    #[default]
    AlbumArtist,
    Artist,
    Album,
    Year,
    Genre,
    FileType,
    /// Albums by their latest added track, newest first, so an album that
    /// had singles out comes back to the top when the rest arrives.
    RecentlyAdded,
    /// Played albums by their latest played track, newest first.
    RecentlyPlayed,
}

impl Grouping {
    /// In declaration order, so `name` can index by discriminant.
    pub const ALL: [Self; 8] = [
        Self::AlbumArtist,
        Self::Artist,
        Self::Album,
        Self::Year,
        Self::Genre,
        Self::FileType,
        Self::RecentlyAdded,
        Self::RecentlyPlayed,
    ];

    /// The name it's saved under.
    pub fn name(self) -> &'static str {
        static NAMES: LazyLock<Vec<String>> = LazyLock::new(|| serde_names(&Grouping::ALL));
        NAMES.get(self as usize).map_or("", String::as_str)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        from_serde_name(name)
    }

    pub fn field(self) -> Field {
        self.def().field
    }

    /// Whether its album order lists years in a direction the user picks,
    /// which [`Catalog::newest_first`](super::Catalog::newest_first)
    /// reverses. Groupings ordered by date are always newest first.
    pub fn has_album_direction(self) -> bool {
        matches!(
            self.def().order.def().direction,
            Direction::UserPicks { .. }
        )
    }

    pub(super) fn def(self) -> GroupingDef {
        let (order, field) = match self {
            Self::AlbumArtist => (Order::Catalog, Field::AlbumArtist),
            Self::Artist => (Order::Catalog, Field::Artist),
            Self::Album => (Order::Catalog, Field::Album),
            Self::Year => (Order::Year, Field::Year),
            Self::Genre => (Order::Catalog, Field::Genre),
            Self::FileType => (Order::Catalog, Field::FileType),
            Self::RecentlyAdded => (Order::Added, Field::Album),
            Self::RecentlyPlayed => (Order::Played, Field::Album),
        };
        GroupingDef { order, field }
    }
}

/// Where the main pane's tracks come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Library(Grouping),
    /// Its filter pane lists only "All", and its album order is its own.
    /// `None` while there is no playlist to show. A struct variant, as TOML
    /// can't write a `None` tuple field.
    Playlist {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<ListId>,
    },
}

impl Default for Source {
    fn default() -> Self {
        Self::Library(Grouping::default())
    }
}

impl Source {
    /// [`Grouping::has_album_direction`]; a playlist has none.
    pub fn has_album_direction(self) -> bool {
        match self {
            Self::Library(grouping) => grouping.has_album_direction(),
            Self::Playlist { .. } => false,
        }
    }
}

pub(super) struct GroupingDef {
    pub(super) order: Order,
    pub(super) field: Field,
}

#[cfg(test)]
#[path = "../tests/browse/grouping_test.rs"]
mod tests;
