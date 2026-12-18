//! The main pane's columns as QML reads them: the `Columns` singleton.

use qtbridge::qobject;
use serde_json::{Value, json};

use lune_ui::state::columns::{COLUMNS, Column, SPACING, named, shown};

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
