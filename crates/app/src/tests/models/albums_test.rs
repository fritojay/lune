use cxx_qt_lib::QStringList;
use lune_core::{Catalog, Grouping, SortColumn, TrackFilter};

use super::*;

use crate::test_util::entry_value;
use lune_ui::state::albums::{Row, row_at};
use lune_ui::test_util::list_track as track;

#[test]
fn track_columns_map_each_shown_column_name_to_its_texts() {
    let catalog = Catalog::new(vec![track(1, 1, None), track(2, 1, None)]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    let row = Row {
        album: 0,
        tracks: view.albums[0].clone(),
    };
    let shown = [SortColumn::Title, SortColumn::Duration];
    let album = row_at(Some(&catalog), &view, &row, None, &shown).unwrap();
    let map = track_columns(&album);
    for (column, texts) in album.track_columns() {
        let read: Vec<String> = entry_value(&map, column.name())
            .unwrap()
            .value::<QStringList>()
            .unwrap()
            .iter()
            .map(|text| text.to_string())
            .collect();
        assert_eq!(read, texts);
    }
    assert!(entry_value(&map, SortColumn::Artist.name()).is_none());
}
