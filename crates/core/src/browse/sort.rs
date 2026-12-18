//! Column sorts of the main pane: heading clicks and the sort menu.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::{from_serde_name, serde_names};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    TrackNumber,
    Title,
    Artist,
    Duration,
    FileType,
    BitRate,
}

impl SortColumn {
    /// In declaration order, so `name` can index by discriminant.
    pub const ALL: [Self; 6] = [
        Self::TrackNumber,
        Self::Title,
        Self::Artist,
        Self::Duration,
        Self::FileType,
        Self::BitRate,
    ];

    /// The name it's saved under, which QML also uses for the column.
    pub fn name(self) -> &'static str {
        static NAMES: LazyLock<Vec<String>> = LazyLock::new(|| serde_names(&SortColumn::ALL));
        NAMES.get(self as usize).map_or("", String::as_str)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        from_serde_name(name)
    }
}

/// A column sort of the main pane, which replaces album order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

impl Sort {
    /// The sort after clicking `column`'s heading: ascending, then
    /// descending, then back to album order (`None`).
    pub fn after_click(current: Option<Sort>, column: SortColumn) -> Option<Sort> {
        match current {
            Some(sort) if sort.column == column && sort.descending => None,
            Some(sort) if sort.column == column => Some(Sort {
                column,
                descending: true,
            }),
            _ => Some(Sort {
                column,
                descending: false,
            }),
        }
    }
}

/// The sort that sort menu column `column` and `descending` describe:
/// `None` is album order.
fn sort_of(column: Option<SortColumn>, descending: bool) -> Option<Sort> {
    column.map(|column| Sort { column, descending })
}

/// The sort menu's column and direction for `sort`, or for album order
/// (`None`) in direction `album_descending`.
pub fn sort_state(sort: Option<Sort>, album_descending: bool) -> (Option<SortColumn>, bool) {
    sort.map_or((None, album_descending), |sort| {
        (Some(sort.column), sort.descending)
    })
}

/// The sort picked from the menu, or `None` for the sort already in effect.
fn chosen(
    current: Option<Sort>,
    column: Option<SortColumn>,
    descending: bool,
) -> Option<Option<Sort>> {
    let sort = sort_of(column, descending);
    (sort != current).then_some(sort)
}

/// What a pick from the sort menu changes.
#[derive(Debug, PartialEq, Eq)]
pub enum MenuChoice {
    Sort(Option<Sort>),
    /// Album order's direction, where descending puts the newest albums first.
    AlbumDescending(bool),
}

/// What picking `column` and `descending` from the sort menu changes, or
/// `None` for what's already in effect. `None` is album order: from a
/// column sort it comes back in the direction it had, and in album order it
/// sets that direction if it is `directional`.
pub fn menu_choice(
    current: Option<Sort>,
    album_descending: bool,
    directional: bool,
    column: Option<SortColumn>,
    descending: bool,
) -> Option<MenuChoice> {
    if column.is_some() || current.is_some() {
        return chosen(current, column, descending).map(MenuChoice::Sort);
    }
    (directional && descending != album_descending)
        .then_some(MenuChoice::AlbumDescending(descending))
}

#[cfg(test)]
#[path = "../tests/browse/sort_test.rs"]
mod tests;
