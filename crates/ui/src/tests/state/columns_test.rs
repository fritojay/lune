use super::*;

#[test]
fn every_column_is_listed_once() {
    let mut listed: Vec<SortColumn> = COLUMNS.iter().map(|column| column.column).collect();
    listed.sort_unstable();
    assert_eq!(listed, SortColumn::ALL);
}
