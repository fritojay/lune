use lune_core::{Grouping, Sort, SortColumn, TrackFilter};
use proptest::prelude::*;

use super::*;

use crate::test_util::{arb_hidden_columns, list_track as track};

#[test]
fn cover_rows_lists_every_album_showing_each_cover() {
    // Albums 1 and 3 share cover 7; album 2 has none; album 4 has cover 8.
    let catalog = Catalog::new(vec![
        track(1, 1, Some(7)),
        track(2, 1, Some(7)),
        track(3, 2, None),
        track(4, 3, Some(7)),
        track(5, 4, Some(8)),
    ]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    let rows = cover_rows(
        &catalog,
        &view,
        &shown_rows(Some(&catalog), &view, false, None),
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[&7], [0, 2]);
    assert_eq!(rows[&8], [3]);
}

#[test]
fn cover_rows_numbers_only_the_albums_shown() {
    let catalog = Catalog::new(vec![
        track(1, 1, Some(7)),
        track(2, 2, Some(8)),
        track(3, 3, Some(9)),
    ]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    let rows = cover_rows(
        &catalog,
        &view,
        &shown_rows(Some(&catalog), &view, true, Some(3)),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[&9], [0]);
}

#[test]
fn cover_rows_of_an_empty_view_is_empty() {
    let catalog = Catalog::new(Vec::new());
    assert!(
        cover_rows(
            &catalog,
            &View::default(),
            &shown_rows(Some(&catalog), &View::default(), false, None)
        )
        .is_empty()
    );
}

fn albums(rows: &[Row]) -> Vec<usize> {
    rows.iter().map(|row| row.album).collect()
}

proptest! {
    #[test]
    fn rows_cover_each_album_in_order_in_parts_of_at_most_the_limit_and_one_album_whole(
        sizes in prop::collection::vec(1..=3 * MAX_ROW_TRACKS, 0..6),
    ) {
        let mut id = 0;
        let tracks: Vec<ListTrack> = sizes
            .iter()
            .zip(1..)
            .flat_map(|(&size, album)| {
                (0..size).map(move |_| album)
            })
            .map(|album| {
                id += 1;
                track(id, album, Some(album))
            })
            .collect();
        let catalog = Catalog::new(tracks);
        let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
        let rows = shown_rows(Some(&catalog), &view, false, None);
        let covered: Vec<usize> = rows.iter().flat_map(|row| row.tracks.clone()).collect();
        prop_assert_eq!(covered, (0..view.len()).collect::<Vec<_>>());
        for row in &rows {
            prop_assert!((1..=MAX_ROW_TRACKS).contains(&row.tracks.len()));
            prop_assert!(view.albums[row.album].start <= row.tracks.start);
            prop_assert!(row.tracks.end <= view.albums[row.album].end);
        }
        let headers: Vec<usize> =
            rows.iter().filter(|row| is_header(&view, row)).map(|row| row.album).collect();
        prop_assert_eq!(headers, (0..view.albums.len()).collect::<Vec<_>>());
        let covers = cover_rows(&catalog, &view, &rows);
        prop_assert_eq!(covers.values().map(Vec::len).sum::<usize>(), view.albums.len());
        for album in 0..view.albums.len() {
            let album_id = catalog.track(view.tracks[view.albums[album].start]).unwrap().album_id;
            let whole = shown_rows(Some(&catalog), &view, true, Some(album_id));
            prop_assert_eq!(whole, vec![Row { album, tracks: view.albums[album].clone() }]);
        }
    }
}

#[test]
fn every_album_is_shown_unless_one_album_is_asked_for() {
    let catalog = Catalog::new(vec![
        track(1, 1, None),
        track(2, 2, None),
        track(3, 2, None),
    ]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    assert_eq!(
        albums(&shown_rows(Some(&catalog), &view, false, None)),
        [0, 1]
    );
}

#[test]
fn an_album_id_shows_only_that_albums_rows() {
    let catalog = Catalog::new(vec![
        track(1, 1, None),
        track(2, 2, None),
        track(3, 2, None),
    ]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    assert_eq!(
        albums(&shown_rows(Some(&catalog), &view, true, Some(2))),
        [1]
    );
}

#[test]
fn no_album_id_shows_nothing_rather_than_every_album() {
    let catalog = Catalog::new(vec![track(1, 1, None), track(2, 2, None)]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    assert!(shown_rows(Some(&catalog), &view, true, None).is_empty());
}

#[test]
fn an_album_not_in_the_view_or_without_a_catalog_shows_nothing() {
    let catalog = Catalog::new(vec![track(1, 1, None)]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    assert!(shown_rows(Some(&catalog), &view, true, Some(9)).is_empty());
    assert!(shown_rows(None, &view, true, Some(1)).is_empty());
}

#[test]
fn a_sorted_view_shows_no_covers() {
    let catalog = Catalog::new(vec![track(1, 1, Some(7)), track(2, 2, Some(8))]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    let sort = Sort {
        column: SortColumn::Title,
        descending: false,
    };
    let view = catalog.sorted(view, sort);
    let rows = shown_rows(Some(&catalog), &view, false, None);
    assert!(cover_rows(&catalog, &view, &rows).is_empty());
}

#[test]
fn first_track_is_none_past_the_last_album_or_without_a_catalog() {
    let catalog = Catalog::new(vec![track(1, 1, None), track(2, 2, None)]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    assert_eq!(first_track(Some(&catalog), &view, 1).map(|t| t.id), Some(2));
    assert!(first_track(Some(&catalog), &view, 2).is_none());
    assert!(first_track(None, &view, 0).is_none());
}

fn lasting(ms: u64) -> ListTrack {
    ListTrack {
        duration_ms: ms,
        ..track(1, 1, None)
    }
}

#[test]
fn an_albums_duration_adds_up_its_tracks() {
    let (a, b) = (lasting(200_000), lasting(185_500));
    assert_eq!(total_duration(&[&a, &b]), "6:25");
}

#[test]
fn an_albums_duration_shows_hours_once_there_are_any() {
    let (a, b) = (lasting(3_000_000), lasting(600_000));
    assert_eq!(total_duration(&[&a, &b]), "1:00:00");
}

#[test]
fn tracks_of_unknown_length_add_nothing() {
    let (a, b) = (lasting(0), lasting(61_000));
    assert_eq!(total_duration(&[&a, &b]), "1:01");
}

#[test]
fn an_album_with_no_known_length_shows_no_duration() {
    let a = lasting(0);
    assert_eq!(total_duration(&[&a]), "");
    assert_eq!(total_duration(&[]), "");
}

#[test]
fn a_track_shows_its_own_artist_even_when_it_is_the_album_artist() {
    let mut t = track(1, 1, None);
    t.artist = Some("A".to_owned());
    assert_eq!(track_artist(&t), "A");
    t.artist = Some("Guest".to_owned());
    assert_eq!(track_artist(&t), "Guest");
}

#[test]
fn a_track_without_an_artist_shows_the_album_artist_or_unknown() {
    let mut t = track(1, 1, None);
    for blank in [None, Some("  ".to_owned())] {
        t.artist = blank;
        assert_eq!(track_artist(&t), "A");
    }
    t.album_artist = String::new();
    assert_eq!(track_artist(&t), "Unknown Artist");
}

fn assert_column_texts(track: &ListTrack, texts: [(SortColumn, &str); SortColumn::ALL.len()]) {
    assert_eq!(texts.map(|(column, _)| column), SortColumn::ALL);
    for (column, text) in texts {
        assert_eq!(column_text(column, track, true), text, "{column:?}");
    }
}

#[test]
fn every_column_has_its_text() {
    let mut t = track(1, 1, None);
    t.disc_no = Some(2);
    t.track_no = Some(7);
    t.artist = Some("Guest".to_owned());
    t.duration_ms = 185_500;
    t.bitrate_kbps = Some(320);
    assert_column_texts(
        &t,
        [
            (SortColumn::TrackNumber, "2.7"),
            (SortColumn::Title, "Track 1"),
            (SortColumn::Artist, "Guest"),
            (SortColumn::Duration, "3:05"),
            (SortColumn::FileType, "FLAC"),
            (SortColumn::BitRate, "320 kbps"),
        ],
    );
}

#[test]
fn unknown_values_have_empty_or_placeholder_text() {
    let mut t = track(1, 1, None);
    t.album_artist = String::new();
    assert_column_texts(
        &t,
        [
            (SortColumn::TrackNumber, ""),
            (SortColumn::Title, "Track 1"),
            (SortColumn::Artist, "Unknown Artist"),
            (SortColumn::Duration, "0:00"),
            (SortColumn::FileType, "FLAC"),
            (SortColumn::BitRate, ""),
        ],
    );
}

/// Albums of `sizes` tracks, track ids counting from 1.
fn catalog_of(sizes: &[usize]) -> Catalog {
    let mut id = 0;
    let tracks = sizes
        .iter()
        .zip(1..)
        .flat_map(|(&size, album)| (0..size).map(move |_| album))
        .map(|album| {
            id += 1;
            track(id, album, None)
        })
        .collect();
    Catalog::new(tracks)
}

proptest! {
    #[test]
    fn only_the_row_holding_the_playing_track_marks_it_and_only_that_row_changes(
        sizes in prop::collection::vec(1..=2 * MAX_ROW_TRACKS, 0..5),
        playing in prop::option::of(0..400i64),
    ) {
        let catalog = catalog_of(&sizes);
        let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
        let rows = shown_rows(Some(&catalog), &view, false, None);
        let ids: Vec<i64> = playing.into_iter().collect();
        let mut marked = Vec::new();
        for (index, row) in (0..).zip(&rows) {
            let expected = view.tracks[row.tracks.clone()]
                .iter()
                .position(|&i| Some(catalog.track(i).unwrap().id) == playing);
            let album = row_at(Some(&catalog), &view, row, playing, &[]).unwrap();
            prop_assert_eq!(album.playing_index(), expected);
            if expected.is_some() {
                marked.push(index);
            }
        }
        let in_library = playing.is_some_and(|id| (1..=catalog.len() as i64).contains(&id));
        prop_assert_eq!(marked.len(), usize::from(in_library));
        prop_assert_eq!(rows_showing(Some(&catalog), &view, &rows, &ids), marked.clone());
        let albums: Vec<usize> = marked.iter().map(|&row| rows[row].album).collect();
        prop_assert_eq!(albums_showing(Some(&catalog), &view, &ids), albums);
    }
}

proptest! {
    #[test]
    fn track_columns_hold_a_text_per_track_for_the_shown_columns_only(
        sizes in prop::collection::vec(1..=2 * MAX_ROW_TRACKS, 1..4),
        hidden in arb_hidden_columns(),
    ) {
        let catalog = catalog_of(&sizes);
        let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
        let shown: Vec<SortColumn> =
            SortColumn::ALL.into_iter().filter(|c| !hidden.contains(c)).collect();
        for row in &shown_rows(Some(&catalog), &view, false, None) {
            let album = row_at(Some(&catalog), &view, row, None, &shown).unwrap();
            let texts = album.track_columns();
            prop_assert_eq!(texts.iter().map(|(column, _)| *column).collect::<Vec<_>>(), shown.clone());
            for (column, texts) in texts {
                prop_assert_eq!(texts.len(), row.tracks.len(), "{}", column.name());
            }
        }
    }
}

proptest! {
    #[test]
    fn each_disc_of_a_multi_disc_album_has_one_heading_and_a_flat_view_numbers_discs_instead(
        albums in prop::collection::vec(
            prop::collection::vec(prop::option::of(1..4u32), 1..=2 * MAX_ROW_TRACKS),
            1..4,
        ),
    ) {
        let mut tracks = Vec::new();
        for (mut discs, album) in albums.into_iter().zip(1..) {
            discs.sort_by_key(|disc| disc.unwrap_or(1));
            for (disc_no, no) in discs.into_iter().zip(1..) {
                tracks.push(ListTrack {
                    disc_no,
                    track_no: Some(no),
                    ..track(tracks.len() as i64 + 1, album, None)
                });
            }
        }
        let catalog = Catalog::new(tracks);
        let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
        let numbers = |view: &View, row: &Row| {
            let album = row_at(Some(&catalog), view, row, None, &[SortColumn::TrackNumber]).unwrap();
            (album.disc_starts(), album.track_columns().remove(0).1)
        };

        let mut headings = vec![Vec::new(); view.albums.len()];
        for row in &shown_rows(Some(&catalog), &view, false, None) {
            let (starts, texts) = numbers(&view, row);
            let shown = catalog_tracks(&catalog, &view, row);
            let multi_disc = catalog.is_multi_disc(shown[0].album_id);
            for (i, track) in shown.iter().enumerate() {
                if let Some((_, disc)) = starts.iter().find(|(start, _)| *start == i) {
                    headings[row.album].push(*disc);
                }
                let under = multi_disc.then(|| track.disc_no.unwrap_or(1));
                prop_assert_eq!(headings[row.album].last().copied(), under);
                prop_assert_eq!(&texts[i], &track.track_no.unwrap().to_string());
            }
        }
        for discs in headings {
            prop_assert!(discs.is_sorted_by(|a, b| a < b), "{:?}", discs);
        }

        let sort = Sort { column: SortColumn::Title, descending: false };
        let flat = catalog.sorted(view, sort);
        for row in &shown_rows(Some(&catalog), &flat, false, None) {
            let (starts, texts) = numbers(&flat, row);
            prop_assert!(starts.is_empty());
            for (track, text) in catalog_tracks(&catalog, &flat, row).iter().zip(texts) {
                let no = track.track_no.unwrap();
                let expected = if catalog.is_multi_disc(track.album_id) {
                    format!("{}.{no}", track.disc_no.unwrap_or(1))
                } else {
                    no.to_string()
                };
                prop_assert_eq!(text, expected);
            }
        }
    }
}

fn catalog_tracks<'a>(catalog: &'a Catalog, view: &View, row: &Row) -> Vec<&'a ListTrack> {
    view.tracks[row.tracks.clone()]
        .iter()
        .map(|&i| catalog.track(i).unwrap())
        .collect()
}

#[test]
fn nothing_is_marked_without_a_catalog_or_a_track() {
    let catalog = catalog_of(&[2, 3]);
    let view = catalog.view(Grouping::AlbumArtist, &TrackFilter::All);
    let rows = shown_rows(Some(&catalog), &view, false, None);
    assert!(rows_showing(None, &view, &rows, &[1]).is_empty());
    assert!(rows_showing(Some(&catalog), &view, &rows, &[]).is_empty());
    assert_eq!(rows_showing(Some(&catalog), &view, &rows, &[1, 5]), [0, 1]);
    assert!(albums_showing(None, &view, &[1]).is_empty());
}
