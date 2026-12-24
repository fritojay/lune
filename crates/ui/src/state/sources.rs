//! The grouping bar: every source the main pane can show, and which one it
//! shows.

use lune_core::Grouping;
use lune_core::Source as Shown;

/// One button of the grouping bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Grouping(Grouping),
    Playlists,
}

impl Tab {
    /// What choosing it shows. A playlist source picks which playlist.
    pub fn source(self) -> Shown {
        match self {
            Self::Grouping(grouping) => Shown::Library(grouping),
            Self::Playlists => Shown::Playlist { id: None },
        }
    }

    pub fn title(self) -> &'static str {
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

    pub fn id(self) -> &'static str {
        match self {
            Self::Grouping(grouping) => grouping.name(),
            Self::Playlists => "playlists",
        }
    }

    pub fn all_tabs() -> impl Iterator<Item = Tab> {
        Grouping::ALL
            .into_iter()
            .map(Tab::Grouping)
            .chain([Tab::Playlists])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub tab: Tab,
    /// Whether the main pane shows it.
    pub current: bool,
}

/// Every tab, with the one that shows `current` marked.
pub fn sources(current: Shown) -> Vec<Source> {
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

#[cfg(test)]
#[path = "../tests/state/sources_test.rs"]
mod tests;
