use lune_core::{Gains, ListTrack, TrackRef};

use super::*;

use crate::services::library::SavedPlaylists;
use crate::test_util::{TempDir, list_track, services};

#[test]
fn a_suggested_name_is_the_first_one_not_taken() {
    let playlists = |names: &[&str]| -> Vec<Playlist> {
        (2..)
            .zip(names)
            .map(|(id, name)| Playlist {
                id: id.to_string().parse().unwrap(),
                name: (*name).to_owned(),
                track_ids: Vec::new(),
            })
            .collect()
    };
    for (names, expected) in [
        (&[][..], "Mix"),
        (&["Mix 2"][..], "Mix"),
        (&["Mix"][..], "Mix 2"),
        (&["Mix", "Mix 2", "Mix 4"][..], "Mix 3"),
        (&["mix"][..], "Mix"),
    ] {
        assert_eq!(
            numbered_name("Mix", &playlists(names)),
            expected,
            "{names:?}"
        );
    }
}

mod rows {
    use lune_core::{Catalog, Sort, SortColumn, TrackFilter, View};
    use proptest::prelude::*;

    use super::super::*;
    use crate::test_util::list_track;

    /// Tracks 1 to 5 by title "1".."5"; ids 6 and up aren't in the library.
    fn catalog() -> Catalog {
        Catalog::new(
            (1..=5)
                .map(|id| {
                    let mut track = list_track(id, id % 2, None);
                    track.title = id.to_string();
                    track
                })
                .collect(),
        )
    }

    fn ids(catalog: &Catalog, view: &View) -> Vec<i64> {
        view.tracks
            .iter()
            .map(|&i| catalog.track(i).unwrap().id)
            .collect()
    }

    fn view(catalog: &Catalog, track_ids: &[i64], sorted: bool, search: &TrackFilter) -> View {
        let view = catalog.playlist_view(track_ids, search);
        if sorted {
            let sort = Sort {
                column: SortColumn::Title,
                descending: true,
            };
            catalog.sorted(view, sort)
        } else {
            view
        }
    }

    fn playlist(track_ids: Vec<i64>) -> Playlist {
        Playlist {
            id: "2".parse().unwrap(),
            name: String::new(),
            track_ids,
        }
    }

    fn arb_search() -> impl Strategy<Value = TrackFilter> {
        prop_oneof![
            Just(TrackFilter::All),
            prop::collection::hash_set(1..=5i64, 0..5)
                .prop_map(|ids| TrackFilter::Ids(std::sync::Arc::new(ids))),
        ]
    }

    proptest! {
        #[test]
        fn removing_rows_takes_out_just_those_rows_and_keeps_tracks_not_shown(
            track_ids in prop::collection::vec(1..8i64, 0..10),
            sorted in any::<bool>(),
            search in arb_search(),
            rows in prop::collection::vec(0..12usize, 0..5),
        ) {
            let catalog = catalog();
            let before = view(&catalog, &track_ids, sorted, &search);
            let mut edited = playlist(track_ids.clone());
            let positions = catalog.playlist_positions(&before, &track_ids);
            remove_rows(&mut edited, &positions, &rows);

            let after = view(&catalog, &edited.track_ids, sorted, &search);
            let kept: Vec<i64> = (0..)
                .zip(ids(&catalog, &before))
                .filter(|(row, _)| !rows.contains(row))
                .map(|(_, id)| id)
                .collect();
            prop_assert_eq!(ids(&catalog, &after), kept);
            let hidden = |track_ids: &[i64]| track_ids.len() - catalog.playlist_view(track_ids, &search).len();
            prop_assert_eq!(hidden(&edited.track_ids), hidden(&track_ids));
        }

        #[test]
        fn moving_rows_moves_them_as_shown_in_playlist_order(
            track_ids in prop::collection::vec(1..8i64, 0..10),
            rows in prop::collection::vec(0..12usize, 0..5),
            to in 0..12usize,
        ) {
            let catalog = catalog();
            let before = view(&catalog, &track_ids, false, &TrackFilter::All);
            let mut edited = playlist(track_ids.clone());
            let positions = catalog.playlist_positions(&before, &track_ids);
            move_rows(&mut edited, &positions, &rows, to);

            let shown = ids(&catalog, &before);
            let picked = |moving: bool| -> Vec<i64> {
                (0..)
                    .zip(&shown)
                    .filter(|(row, _)| rows.contains(row) == moving)
                    .map(|(_, &id)| id)
                    .collect()
            };
            let (moved, mut expected) = (picked(true), picked(false));
            let at = (0..to.min(shown.len())).filter(|row| !rows.contains(row)).count();
            expected.splice(at..at, moved);
            let after = view(&catalog, &edited.track_ids, false, &TrackFilter::All);
            prop_assert_eq!(ids(&catalog, &after), expected);
            let mut sorted_ids = edited.track_ids.clone();
            let mut original = track_ids.clone();
            sorted_ids.sort_unstable();
            original.sort_unstable();
            prop_assert_eq!(sorted_ids, original);
        }
    }
}

fn track(id: i64, path: &Path) -> ListTrack {
    ListTrack {
        path: path.to_path_buf(),
        artist: Some("A".to_owned()),
        ..list_track(id, 1, None)
    }
}

fn missing(id: i64, path: &Path) -> MissingTrack {
    MissingTrack {
        id,
        path: path.to_path_buf(),
        title: format!("Gone {id}"),
        artist: None,
        album: String::new(),
        missing_ns: 0,
    }
}

#[test]
fn a_playlist_exported_then_imported_has_its_tracks_in_order_without_the_deleted_ones() {
    let dir = TempDir::new();
    let path = |name: &str| dir.path().join(name);
    let catalog = Catalog::new(vec![track(1, &path("1.flac")), track(2, &path("2 b.flac"))]);
    let missing = [missing(3, &path("3.flac"))];
    let playlist = Playlist {
        id: "2".parse().unwrap(),
        name: "Mix".to_owned(),
        // 9 was deleted from the library.
        track_ids: vec![2, 9, 1, 3, 2],
    };

    let (entries, gone) = export_entries(&playlist, Some(&catalog), &missing);
    assert_eq!(gone, 1);
    assert_eq!(entries[0].artist, Some("A"));
    assert_eq!((entries[2].duration_ms, entries[2].title), (None, "Gone 3"));
    let (text, unwritable) = m3u::format(entries);
    assert_eq!(unwritable, 0);
    let listed = m3u::parse(text.as_bytes(), Path::new("/elsewhere"));
    assert_eq!(import_ids(&listed, Some(&catalog), &missing), [2, 1, 3, 2]);
    assert_eq!(import_ids(&listed, None, &[]), Vec::<i64>::new());
    assert_eq!(export_entries(&playlist, None, &[]).1, 5);
}

// Creating the link needs `std::os::unix`; the code under test is portable.
#[cfg(unix)]
#[test]
fn an_imported_path_through_a_link_finds_the_track_stored_under_the_real_folder() {
    let dir = TempDir::new();
    let real = std::fs::canonicalize(dir.path()).unwrap().join("music");
    let song = dir.wav("music/song.wav");
    let song = std::fs::canonicalize(song).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let catalog = Catalog::new(vec![track(1, &song)]);
    let listed = [link.join("song.wav"), link.join("other.wav")];
    assert_eq!(import_ids(&listed, Some(&catalog), &[]), [1]);
}

#[test]
fn an_imported_playlist_is_named_after_its_file() {
    for (file, expected) in [
        ("/lists/Road Trip.m3u8", "Road Trip"),
        ("/lists/mix.tar.m3u", "mix.tar"),
        ("/lists/ .m3u8", "Imported Playlist"),
        ("/", "Imported Playlist"),
    ] {
        assert_eq!(imported_name(Path::new(file)), expected, "{file}");
    }
}

#[test]
fn an_export_says_where_it_wrote_and_how_many_tracks_were_left_out() {
    let target = Path::new("/lists/Mix.m3u8");
    assert_eq!(
        export_message(target, 4, 0),
        "Exported 4 track(s) to “/lists/Mix.m3u8”."
    );
    assert_eq!(
        export_message(target, 4, 1),
        "Exported 3 of 4 track(s) to “/lists/Mix.m3u8”. 1 weren't: they have left the library, \
         or their file name can't be saved in a playlist file."
    );
    assert_eq!(
        export_message(Path::new("/l/e.m3u8"), 0, 0),
        "Exported 0 track(s) to “/l/e.m3u8”."
    );
}

#[test]
fn an_import_makes_a_playlist_only_when_it_found_a_track() {
    let cases = [
        (
            0,
            0,
            Imported::Nothing("“a.m3u” lists no tracks.".to_owned()),
        ),
        (
            3,
            0,
            Imported::Nothing(
                "None of the 3 track(s) “a.m3u” lists are in your library.".to_owned(),
            ),
        ),
        (
            3,
            1,
            Imported::Playlist("Imported “Mix 2”: 1 of 3 track(s) found.".to_owned()),
        ),
        (
            2,
            2,
            Imported::Playlist("Imported “Mix 2”: 2 of 2 track(s) found.".to_owned()),
        ),
    ];
    for (listed, found, expected) in cases {
        assert_eq!(
            import_outcome("a.m3u", "Mix 2", listed, found),
            expected,
            "{listed} {found}"
        );
    }
}

#[test]
fn only_a_path_starting_with_two_separators_names_another_machine_and_only_on_windows() {
    let remote = [
        r"\\host\share\a.mp3",
        "//host/share/a.mp3",
        r"/\host\share",
        r"\\?\UNC\host\share\a.mp3",
        r"\\.\pipe\x",
        r"\\?\C:\a.mp3",
    ];
    for path in remote {
        assert_eq!(
            names_another_machine(Path::new(path)),
            cfg!(windows),
            "{path}"
        );
    }
    for path in [
        r"C:\Music\a.mp3",
        r"\Music\a.mp3",
        "/music/a.flac",
        "a.mp3",
        "/",
        "",
    ] {
        assert!(!names_another_machine(Path::new(path)), "{path}");
    }
}

fn id(id: &str) -> ListId {
    id.parse().unwrap()
}

fn listing(id: &str, track_ids: Vec<i64>) -> Playlist {
    Playlist {
        id: self::id(id),
        name: format!("list {id}"),
        track_ids,
    }
}

/// A collection of `playlists`, with `unused_id` for the next.
fn collection(playlists: Vec<Playlist>, unused_id: &str) -> Collection {
    let mut collection = Collection::new(services());
    collection.load_playlists(SavedPlaylists {
        playlists,
        unused_id: id(unused_id),
    });
    collection.services.changes.take();
    collection
}

#[test]
fn a_playlist_edit_shows_at_once_and_is_announced() {
    let mut collection = collection(vec![listing("2", vec![5]), listing("3", vec![1])], "4");
    collection.edit_playlists(|playlists| {
        playlists[0].track_ids.push(1);
        playlists.remove(1);
    });
    assert_eq!(collection.playlists(), [listing("2", vec![5, 1])]);
    assert_eq!(collection.services.changes.take(), [Change::Playlists]);
}

#[test]
fn before_the_playlists_load_nothing_can_change_them() {
    let mut collection = Collection::new(services());
    collection.edit_playlists(|playlists| playlists.push(listing("2", Vec::new())));
    assert_eq!(collection.create_playlist("Mix", vec![1]), None);
    assert!(collection.playlists().is_empty());
    assert_eq!(collection.services.changes.take(), []);
}

#[test]
fn new_playlists_take_the_unused_id_then_the_ones_after_it() {
    let mut collection = collection(vec![listing("2", Vec::new())], "9");
    assert_eq!(collection.create_playlist(" A ", vec![1]), Some(id("9")));
    assert_eq!(collection.create_playlist("  ", vec![1]), None);
    assert_eq!(collection.create_playlist("B", Vec::new()), Some(id("10")));
    let made: Vec<(ListId, &str, &[i64])> = collection
        .playlists()
        .iter()
        .map(|p| (p.id, p.name.as_str(), &p.track_ids[..]))
        .collect();
    assert_eq!(
        made,
        [
            (id("2"), "list 2", &[][..]),
            (id("9"), "A", &[1][..]),
            (id("10"), "B", &[][..])
        ]
    );
}

#[test]
fn listed_counts_each_track_once_and_says_what_deleting_takes_out() {
    let mut queue = Queue::default();
    let _ = queue.add([1, 1, 4].map(|id| TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains::default(),
    }));
    let lists = [
        listing("2", vec![1, 2, 2]),
        listing("3", vec![2, 9]),
        listing("4", vec![9]),
    ];
    let listed = |in_playlists, playlists, queued| Listed {
        in_playlists,
        playlists,
        queued,
    };
    let cases: [(&[i64], Listed, Option<&str>); 8] = [
        (&[], Listed::default(), None),
        (&[7], Listed::default(), None),
        (
            &[1, 1],
            listed(1, 1, 1),
            Some("1 track(s) will be taken out of 1 playlist(s), and 1 out of the queue."),
        ),
        (
            &[2],
            listed(1, 2, 0),
            Some("1 track(s) will be taken out of 2 playlist(s)."),
        ),
        (
            &[4],
            listed(0, 0, 1),
            Some("1 track(s) will be taken out of the queue."),
        ),
        (
            &[1, 2, 4, 7],
            listed(2, 2, 2),
            Some("2 track(s) will be taken out of 2 playlist(s), and 2 out of the queue."),
        ),
        (
            &[2, 9],
            listed(2, 3, 0),
            Some("2 track(s) will be taken out of 3 playlist(s)."),
        ),
        (
            &[4, 7],
            listed(0, 0, 1),
            Some("1 track(s) will be taken out of the queue."),
        ),
    ];
    for (ids, expected, summary) in cases {
        let found = Listed::of(ids, &lists, &queue);
        assert_eq!(found.summary().as_deref(), summary, "{ids:?}");
        assert_eq!(found.any(), summary.is_some(), "{ids:?}");
        assert_eq!(found, expected, "{ids:?}");
    }
}
