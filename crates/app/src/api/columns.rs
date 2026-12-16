//! The main pane's columns, in display order: what QML shows for each (the
//! `Columns` singleton) and how `WindowLayout` sizes them.

use std::collections::BTreeSet;

use lune_core::SortColumn;
use qtbridge::qobject;
use serde_json::{Value, json};

pub struct Columns {
    all: Vec<Value>,
    hideable: Vec<Value>,
    spacing: f64,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            all: entries(COLUMNS.iter()),
            hideable: entries(COLUMNS.iter().filter(|column| column.hideable)),
            spacing: SPACING,
        }
    }
}

#[qobject(Singleton, ConvertToCamelCase)]
impl Columns {
    // Every column as an entry: `{ id, title, menuTitle, alignRight,
    // marksPlaying, primary, hideable }`, `id` being its `SortColumn::name`.
    qproperty!("all", Member = all, Constant);
    qproperty!("hideable", Member = hideable, Constant);
    // Between two cells of a row.
    qproperty!("spacing", Member = spacing, Constant);

    /// The columns not in `hidden` (`SortColumn::name`s), which are the
    /// ones `WindowLayout.columnWidths` sizes. Rows build only these, so a
    /// hidden column costs nothing per row.
    #[qslot]
    fn shown(&self, hidden: Vec<String>) -> Vec<Value> {
        entries(shown(&named(&hidden)))
    }
}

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

fn entries<'a>(columns: impl Iterator<Item = &'a Column>) -> Vec<Value> {
    columns.map(entry).collect()
}

fn entry(column: &Column) -> Value {
    json!({
        "id": column.column.name(),
        "title": column.title,
        "menuTitle": column.menu_title(),
        "alignRight": column.align_right,
        "marksPlaying": column.marks_playing,
        "primary": column.primary,
        "hideable": column.hideable,
    })
}

#[cfg(test)]
#[path = "../tests/api/columns_test.rs"]
mod tests;
