use super::*;

#[test]
fn a_columns_name_is_the_one_it_is_saved_under() {
    for column in SortColumn::ALL {
        assert_eq!(
            toml::Value::try_from(column).unwrap().as_str(),
            Some(column.name())
        );
        assert_eq!(SortColumn::from_name(column.name()), Some(column));
    }
}

/// No wildcard arm, so a new column doesn't compile until it's counted here.
fn column_count() -> usize {
    match SortColumn::TrackNumber {
        SortColumn::TrackNumber
        | SortColumn::Title
        | SortColumn::Artist
        | SortColumn::Duration
        | SortColumn::FileType
        | SortColumn::BitRate => 6,
    }
}

#[test]
fn all_has_every_column_once_in_declaration_order() {
    assert_eq!(SortColumn::ALL.len(), column_count());
    for (i, column) in SortColumn::ALL.into_iter().enumerate() {
        assert_eq!(column as usize, i, "{column:?}");
    }
}

#[test]
fn an_unknown_column_name_is_no_column() {
    assert_eq!(SortColumn::from_name(""), None);
    assert_eq!(SortColumn::from_name("BitRate"), None);
    assert_eq!(SortColumn::from_name("bit_rate "), None);
}

#[test]
fn clicking_a_heading_sorts_ascending_then_descending_then_restores_album_order() {
    let states = SortColumn::ALL
        .into_iter()
        .flat_map(|column| [false, true].map(|descending| Some(Sort { column, descending })));
    for current in states.chain([None]) {
        for column in SortColumn::ALL {
            let ascending = Some(Sort {
                column,
                descending: false,
            });
            let descending = Some(Sort {
                column,
                descending: true,
            });
            let next = Sort::after_click(current, column);
            let expected = match current {
                Some(sort) if sort.column != column => ascending,
                _ if current == ascending => descending,
                _ if current == descending => None,
                _ => ascending,
            };
            assert_eq!(next, expected, "{current:?} then {column:?}");
        }
    }
}

fn sort(column: SortColumn, descending: bool) -> Option<Sort> {
    Some(Sort { column, descending })
}

fn every_sort() -> impl Iterator<Item = Option<Sort>> {
    SortColumn::ALL
        .into_iter()
        .flat_map(|column| [false, true].map(|descending| sort(column, descending)))
        .chain([None])
}

/// Album order (`None`) and every column.
fn every_column() -> impl Iterator<Item = Option<SortColumn>> {
    std::iter::once(None).chain(SortColumn::ALL.map(Some))
}

#[test]
fn the_menu_reaches_what_was_picked_and_reports_only_changes() {
    let album = |descending| Some(MenuChoice::AlbumDescending(descending));
    let column = |sort| Some(MenuChoice::Sort(sort));
    assert_eq!(menu_choice(None, false, true, None, true), album(true));
    assert_eq!(menu_choice(None, false, true, None, false), None);
    assert_eq!(menu_choice(None, false, false, None, true), None);
    let title = sort(SortColumn::Title, true);
    assert_eq!(menu_choice(title, false, true, None, true), column(None));
    assert_eq!(
        menu_choice(None, true, false, Some(SortColumn::Artist), true),
        column(sort(SortColumn::Artist, true))
    );

    for current in every_sort() {
        for album_descending in [false, true] {
            for directional in [false, true] {
                for picked_column in every_column() {
                    for descending in [false, true] {
                        let case = format!(
                            "{current:?} {album_descending} {directional} {picked_column:?} {descending}"
                        );
                        let choice = menu_choice(
                            current,
                            album_descending,
                            directional,
                            picked_column,
                            descending,
                        );
                        let picked = picked_column.map(|column| Sort { column, descending });
                        let picked_direction =
                            if picked.is_none() && current.is_none() && directional {
                                descending
                            } else {
                                album_descending
                            };
                        let after = match choice {
                            Some(MenuChoice::Sort(sort)) => (sort, album_descending),
                            Some(MenuChoice::AlbumDescending(d)) => (current, d),
                            None => (current, album_descending),
                        };
                        assert_eq!(after, (picked, picked_direction), "{case}");
                        assert_eq!(
                            choice.is_some(),
                            after != (current, album_descending),
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_saved_sort_or_album_direction_maps_back_to_itself() {
    for saved in every_sort() {
        for album_descending in [false, true] {
            let (column, descending) = sort_state(saved, album_descending);
            assert_eq!(sort_of(column, descending), saved);
            if saved.is_none() {
                assert_eq!((column, descending), (None, album_descending));
            }
        }
    }
}
