use lune_core::SortColumn;

use super::*;

#[test]
fn saved_hidden_columns_reach_qml_by_name() {
    let state = WindowState {
        hidden_columns: [SortColumn::Artist, SortColumn::BitRate].into(),
        ..WindowState::default()
    };
    assert_eq!(
        WindowLayout::from(&state).hidden_columns,
        ["artist", "bit_rate"]
    );
}

#[test]
fn the_saved_album_grid_reaches_qml() {
    let state = WindowState {
        album_grid: true,
        ..WindowState::default()
    };
    assert!(WindowLayout::from(&state).album_grid);
}
