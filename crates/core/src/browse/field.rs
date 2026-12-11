//! What a grouping's values are, how each track's value is found, and the
//! filters that select tracks by their values.

use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::query::ListTrack;

/// How a codec name is shown, in the filter pane and the File Type column.
pub fn file_type(codec: &str) -> String {
    codec.to_uppercase()
}

/// What a grouping's values are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    AlbumArtist,
    Artist,
    Album,
    /// The album's max year.
    Year,
    Genre,
    FileType,
}

impl Field {
    /// In declaration order, so [`Catalog`](super::Catalog) can index its
    /// keys by discriminant.
    pub const ALL: [Self; 6] = [
        Self::AlbumArtist,
        Self::Artist,
        Self::Album,
        Self::Year,
        Self::Genre,
        Self::FileType,
    ];

    pub(super) fn def(self) -> FieldDef {
        match self {
            Self::AlbumArtist => FieldDef {
                key: KeyKind::Stored(|t| &t.album_artist_key),
                label: |t| t.album_artist.clone(),
                missing: "Unknown Artist",
                ignores_articles: true,
                ..FieldDef::TEXT
            },
            Self::Artist => FieldDef {
                key: KeyKind::Text(|t| t.artist.as_deref().unwrap_or_default()),
                label: |t| t.artist.clone().unwrap_or_default(),
                missing: "Unknown Artist",
                ignores_articles: true,
                ..FieldDef::TEXT
            },
            Self::Album => FieldDef {
                key: KeyKind::Album,
                label: |t| t.album.clone(),
                values: ValueOrder::ByGrouping,
                detail: Some(|t| t.album_artist.clone()),
                reversible: false,
                missing: "Unknown Album",
                ignores_articles: false,
            },
            Self::Year => FieldDef {
                key: KeyKind::AlbumYear,
                label: |t| t.album_year.map(|y| y.to_string()).unwrap_or_default(),
                reversible: true,
                missing: "Unknown",
                ..FieldDef::TEXT
            },
            Self::Genre => FieldDef {
                key: KeyKind::Text(|t| t.genre.as_deref().unwrap_or_default()),
                label: |t| t.genre.clone().unwrap_or_default(),
                missing: "Unknown Genre",
                ..FieldDef::TEXT
            },
            Self::FileType => FieldDef {
                // The scanner stores codecs lowercase, which is their key.
                key: KeyKind::Stored(|t| &t.codec),
                label: |t| file_type(&t.codec),
                missing: "Unknown",
                ..FieldDef::TEXT
            },
        }
    }

    pub fn missing(self) -> &'static str {
        self.def().missing
    }

    pub(super) fn label(self, track: &ListTrack) -> String {
        (self.def().label)(track)
    }
}

#[derive(Clone, Copy)]
pub(super) struct FieldDef {
    pub(super) key: KeyKind,
    /// Empty when the tag is missing.
    pub(super) label: fn(&ListTrack) -> String,
    pub(super) values: ValueOrder,
    /// Shown under the label in the filter pane.
    pub(super) detail: Option<fn(&ListTrack) -> String>,
    /// Whether
    /// [`Catalog::filters_newest_first`](super::Catalog::filters_newest_first)
    /// lists the values in reverse.
    pub(super) reversible: bool,
    pub(super) missing: &'static str,
    /// Whether [`SortOrder::Natural`](crate::SortOrder::Natural) lists the
    /// values without a leading article, for [`ValueOrder::ByValue`].
    pub(super) ignores_articles: bool,
}

impl FieldDef {
    /// The defaults of a tag field; `key`, `label` and `missing` are
    /// placeholders every entry replaces.
    const TEXT: Self = Self {
        key: KeyKind::Text(|_| ""),
        label: |_| String::new(),
        values: ValueOrder::ByValue,
        detail: None,
        reversible: false,
        missing: "",
        ignores_articles: false,
    };
}

#[derive(Clone, Copy)]
pub(super) enum KeyKind {
    /// [`crate::normalize::key`] of this text, computed when the catalog is built.
    Text(fn(&ListTrack) -> &str),
    /// A normalized key the track already has.
    Stored(fn(&ListTrack) -> &str),
    Album,
    AlbumYear,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ValueOrder {
    ByValue,
    /// In the order the grouping lists their first tracks.
    ByGrouping,
}

/// A value of a grouping; the grouping's [`Field`] says what it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterValue {
    #[default]
    All,
    /// A tag key; tracks without the tag have the key "". The aliases read
    /// window state saved when each field had its own variant.
    #[serde(alias = "album_artist", alias = "artist", alias = "genre")]
    Text(String),
    Album(i64),
    Year(i32),
    /// TOML has no null, so this isn't `Year(None)`. After `Year` so it
    /// sorts last.
    UnknownYear,
}

impl FilterValue {
    /// Whether it's the value of tracks missing the tag.
    pub(super) fn is_unknown(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::UnknownYear => true,
            Self::All | Self::Album(_) | Self::Year(_) => false,
        }
    }

    /// `None` for `All`.
    pub(super) fn key(&self) -> Option<Key<'_>> {
        match self {
            Self::All => None,
            Self::Text(text) => Some(Key::Text(text)),
            Self::Album(id) => Some(Key::Album(*id)),
            Self::Year(year) => Some(Key::Year(Some(*year))),
            Self::UnknownYear => Some(Key::Year(None)),
        }
    }
}

/// A [`FilterValue`] borrowed from the catalog, so matching tracks against
/// one doesn't allocate per track.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Key<'a> {
    Text(&'a str),
    Album(i64),
    Year(Option<i32>),
}

impl Key<'_> {
    pub(super) fn to_value(self) -> FilterValue {
        match self {
            Self::Text(text) => FilterValue::Text(text.to_owned()),
            Self::Album(id) => FilterValue::Album(id),
            Self::Year(Some(year)) => FilterValue::Year(year),
            Self::Year(None) => FilterValue::UnknownYear,
        }
    }
}

/// Which tracks a view or filter pane counts.
#[derive(Debug, Clone, Default)]
pub enum TrackFilter {
    #[default]
    All,
    /// Shared, since the filter pane and the view use the same search results.
    Ids(Arc<HashSet<i64>>),
    /// [`FilterValue::All`] passes every track.
    Field(Field, FilterValue),
    And(Vec<TrackFilter>),
}

impl TrackFilter {
    pub fn and(self, other: Self) -> Self {
        Self::And(vec![self, other])
    }
}

#[cfg(test)]
#[path = "../tests/browse/field_test.rs"]
mod tests;
