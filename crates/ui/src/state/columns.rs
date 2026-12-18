//! The main pane's columns, in display order: how each shows, and how wide.

use std::collections::BTreeSet;

use lune_core::SortColumn;

pub struct Column {
    pub column: SortColumn,
    pub title: &'static str,
    /// In menus, where a heading's short title wouldn't say enough.
    pub menu_title: Option<&'static str>,
    pub align_right: bool,
    /// Shows the now-playing mark in place of its text.
    pub marks_playing: bool,
    /// Its text stands out from the others'.
    pub primary: bool,
    pub width: f64,
    /// The most of the row it takes, when that is less than `width`.
    pub max_share: Option<f64>,
    pub hideable: bool,
}

impl Column {
    pub fn menu_title(&self) -> &'static str {
        self.menu_title.unwrap_or(self.title)
    }
}

const PLAIN: Column = Column {
    column: SortColumn::Title,
    title: "",
    menu_title: None,
    align_right: false,
    marks_playing: false,
    primary: false,
    width: 0.0,
    max_share: None,
    hideable: false,
};

pub const COLUMNS: [Column; 6] = [
    Column {
        column: SortColumn::TrackNumber,
        title: "#",
        menu_title: Some("Track Number"),
        align_right: true,
        marks_playing: true,
        width: 32.0,
        ..PLAIN
    },
    Column {
        column: SortColumn::Title,
        title: "Title",
        primary: true,
        width: 120.0,
        ..PLAIN
    },
    Column {
        column: SortColumn::Artist,
        title: "Artist",
        width: 220.0,
        max_share: Some(0.25),
        hideable: true,
        ..PLAIN
    },
    Column {
        column: SortColumn::FileType,
        title: "File Type",
        width: 76.0,
        hideable: true,
        ..PLAIN
    },
    Column {
        column: SortColumn::BitRate,
        title: "Bit Rate",
        align_right: true,
        width: 72.0,
        hideable: true,
        ..PLAIN
    },
    Column {
        column: SortColumn::Duration,
        title: "Time",
        align_right: true,
        width: 56.0,
        ..PLAIN
    },
];

pub const SPACING: f64 = 10.0;

pub fn shown(hidden: &BTreeSet<SortColumn>) -> impl Iterator<Item = &'static Column> + '_ {
    COLUMNS
        .iter()
        .filter(|column| !hidden.contains(&column.column))
}

/// Names of no column are left out.
pub fn named(names: &[String]) -> BTreeSet<SortColumn> {
    names
        .iter()
        .filter_map(|name| SortColumn::from_name(name))
        .collect()
}

#[cfg(test)]
#[path = "../tests/state/columns_test.rs"]
mod tests;
