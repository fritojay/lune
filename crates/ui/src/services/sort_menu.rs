//! The sort menu's items and the column headings' sort marks, for a column
//! sort or album order. A pick goes back through `lune_core::menu_choice`.

use lune_core::SortColumn;

use crate::state::columns::COLUMNS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortItem {
    pub text: &'static str,
    /// What a pick sends: `None` for album order.
    pub column: Option<SortColumn>,
    pub descending: bool,
    pub checked: bool,
    pub enabled: bool,
}

/// Album order, the columns, then the two directions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortMenu {
    pub album_order: SortItem,
    pub columns: Vec<SortItem>,
    pub directions: [SortItem; 2],
}

/// The menu for the sort `column` (`None` in album order) and its
/// direction. `album_directional` says whether album order has a direction
/// to pick.
pub fn sort_menu(
    column: Option<SortColumn>,
    descending: bool,
    album_directional: bool,
) -> SortMenu {
    let sorted = column.is_some();
    let directional = sorted || album_directional;
    let direction = |text, down: bool| SortItem {
        text,
        column,
        descending: down,
        checked: directional && descending == down,
        enabled: directional,
    };
    SortMenu {
        album_order: SortItem {
            text: "Album Order",
            column: None,
            // Album order's direction is its own, kept apart from a column
            // sort's.
            descending,
            checked: !sorted,
            enabled: true,
        },
        columns: COLUMNS
            .iter()
            .map(|def| SortItem {
                text: def.menu_title(),
                column: Some(def.column),
                descending: sorted && descending,
                checked: Some(def.column) == column,
                enabled: true,
            })
            .collect(),
        directions: [direction("Ascending", false), direction("Descending", true)],
    }
}

/// A column heading: its text, the sorted one marked with its direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub column: SortColumn,
    pub text: String,
    /// It is the sorted one.
    pub active: bool,
}

/// Each column's heading for the sort `column` (`None` in album order).
pub fn headings(column: Option<SortColumn>, descending: bool) -> Vec<Heading> {
    COLUMNS
        .iter()
        .map(|def| {
            let active = Some(def.column) == column;
            let mark = match (active, descending) {
                (false, _) => "",
                (true, false) => " ▲",
                (true, true) => " ▼",
            };
            Heading {
                column: def.column,
                text: format!("{}{mark}", def.title),
                active,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "../tests/services/sort_menu_test.rs"]
mod tests;
