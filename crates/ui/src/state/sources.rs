//! The grouping bar: every source the main pane can show, and which one it
//! shows.

use lune_core::Grouping;
use lune_core::Source as Shown;

use crate::services::session;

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

    pub fn from_id(source_id: &str) -> Option<Tab> {
        Tab::all_tabs().find(|&t| t.id() == source_id)
    }

    pub fn all_tabs() -> impl Iterator<Item = Tab> {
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
pub struct Source {
    pub tab: Tab,
    /// Whether the main pane shows it.
    pub current: bool,
}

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

pub struct Sources {
    sources: Vec<Source>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            sources: sources(session::browse().source),
        }
    }
}

impl Sources {
    pub fn get(&self, row: usize) -> Option<&Source> {
        self.sources.get(row)
    }

    pub fn len(&self) -> usize {
        self.sources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Marks the source the main pane shows now current. Returns the rows
    /// that changed.
    pub fn browsed(&mut self) -> Vec<i32> {
        self.show(session::browse().source)
    }

    /// Marks the chosen source current at once: the `Change::Browse` that the
    /// choice causes arrives queued, and until then the bar would still show
    /// the old source. Returns the rows that changed.
    pub fn choose(&mut self, source_id: &str) -> Vec<i32> {
        match Tab::from_id(source_id) {
            Some(tab) => self.show(tab.source()),
            None => Vec::new(),
        }
    }

    fn show(&mut self, current: Shown) -> Vec<i32> {
        let sources = sources(current);
        let changed = changed_rows(&self.sources, &sources);
        self.sources = sources;
        changed
    }
}

#[cfg(test)]
#[path = "../tests/state/sources_test.rs"]
mod tests;
