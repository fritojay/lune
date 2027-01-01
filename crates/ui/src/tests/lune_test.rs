use std::path::PathBuf;

use lune_core::{Catalog, Gains, Grouping, Playlist, Queue, ScanMode, Settings, SortOrder};

use super::*;
use crate::services::library::{Folder, SavedPlaylists};
use crate::test_util::{TempDir, config, list_track};

fn queue(track_ids: &[i64]) -> Queue {
    let mut queue = Queue::default();
    let track = |&id: &i64| TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains::default(),
    };
    let _ = queue.replace(track_ids.iter().map(track).collect::<Vec<_>>(), 0);
    queue
}

fn playlist(id: &str, track_ids: &[i64]) -> Playlist {
    Playlist {
        id: id.parse().unwrap(),
        name: format!("list {id}"),
        track_ids: track_ids.to_vec(),
    }
}

/// Tracks 1 to `tracks`, each an album of its own.
fn catalog(tracks: i64) -> Catalog {
    Catalog::new((1..=tracks).map(|id| list_track(id, id, None)).collect())
}

/// Tracks 1 to 5, of which 1, 2 and 3 are queued, and playlists 2 and 3.
fn loaded(dir: &TempDir) -> Lune {
    let mut lune = Lune::new(config(dir.path()));
    lune.apply(Update::Loaded(
        catalog(5),
        queue(&[1, 2, 3]),
        Some(SavedPlaylists {
            playlists: vec![playlist("2", &[1, 5, 2, 5]), playlist("3", &[2, 3])],
            unused_id: "4".parse().unwrap(),
        }),
    ));
    lune
}

fn queued(lune: &Lune) -> Vec<i64> {
    let queue = lune.player().queue();
    queue.items().iter().map(|item| item.track_id).collect()
}

fn viewed(lune: &Lune) -> Vec<i64> {
    let catalog = lune.collection().catalog().unwrap();
    let view = lune.browser().view();
    let tracks = view.tracks.iter().map(|&i| catalog.track(i).unwrap().id);
    tracks.collect()
}

#[test]
fn the_loaded_library_shows_in_every_part_and_each_change_is_told_once() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    assert_eq!(viewed(&lune), [1, 2, 3, 4, 5]);
    assert!(!lune.browser().loading());
    assert_eq!(lune.browser().playlists().len(), 2);
    assert_eq!(lune.player().title(), "Track 1");
    let changes = lune.take_changes();
    for change in [
        Change::Catalog,
        Change::Playlists,
        Change::View,
        Change::NowPlaying,
        Change::Playback,
    ] {
        let told = changes.iter().filter(|&&told| told == change).count();
        assert_eq!(told, 1, "{change:?} in {changes:?}");
    }
    assert_eq!(lune.take_changes(), []);

    lune.apply(Update::Library(catalog(6)));
    assert_eq!(viewed(&lune).len(), 6);
    let changes = lune.take_changes();
    assert!(changes.contains(&Change::ViewRefreshed), "{changes:?}");
    assert!(!changes.contains(&Change::View), "the list keeps its place");
}

#[test]
fn deleted_tracks_leave_the_playlists_and_the_queue_and_the_rest_keep_their_order() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    assert!(
        lune.collection()
            .missing_is_listed(2, &lune.player().queue())
    );
    lune.show_playlist("2".parse().unwrap());
    lune.take_changes();

    lune.apply(Update::Deleted(vec![5, 3, 9]));
    assert_eq!(
        lune.collection().playlists(),
        [playlist("2", &[1, 2]), playlist("3", &[2])]
    );
    assert_eq!(queued(&lune), [1, 2]);
    assert_eq!(viewed(&lune), [1, 2], "the playlist shown");
    let changes = lune.take_changes();
    assert!(changes.contains(&Change::Playlists) && changes.contains(&Change::Queue));

    lune.apply(Update::Deleted(vec![5, 7]));
    let changes = lune.take_changes();
    assert!(!changes.contains(&Change::Playlists) && !changes.contains(&Change::Queue));
}

#[test]
fn a_play_shows_in_recently_played_at_once_in_the_catalog_the_lists_hold() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    lune.show_source(Tab::Grouping(Grouping::RecentlyPlayed));
    assert!(viewed(&lune).is_empty());
    let held = lune.collection().catalog().unwrap();
    lune.record_play(2);
    assert_eq!(viewed(&lune), [2]);
    assert!(std::rc::Rc::ptr_eq(
        &held,
        &lune.collection().catalog().unwrap()
    ));
}

#[test]
fn rows_play_and_go_to_playlists_from_the_view_or_the_queue() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    lune.play(TrackSource::View, 3);
    assert_eq!(queued(&lune), [1, 2, 3, 4, 5]);
    assert_eq!(lune.player().current_track_id(), Some(4));
    lune.play(TrackSource::Queue, 1);
    assert_eq!(lune.player().current_track_id(), Some(2));
    lune.play_next(TrackSource::View, &[4]);
    assert_eq!(queued(&lune), [1, 2, 5, 3, 4, 5]);
    lune.add_to_queue(TrackSource::Queue, &[0]);
    assert_eq!(queued(&lune), [1, 2, 5, 3, 4, 5, 1]);
    lune.insert_in_queue(TrackSource::View, &[3, 1], 1);
    assert_eq!(queued(&lune), [1, 2, 4, 2, 5, 3, 4, 5, 1]);
    assert_eq!(lune.player().queue_index(), Some(3), "still track 2's slot");
    lune.player_mut().remove_queue_rows(&[1, 2]);

    let id = "3".parse().unwrap();
    lune.show_playlist(id);
    lune.add_to_playlist(TrackSource::Queue, &[4, 2], id);
    assert_eq!(viewed(&lune), [2, 3, 5, 4]);
    lune.move_in_playlist(&[3], 0);
    lune.remove_from_playlist(&[1]);
    assert_eq!(viewed(&lune), [4, 3, 5]);
}

#[test]
fn the_window_opens_as_the_last_run_left_it() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    lune.show_source(Tab::Grouping(Grouping::Album));
    lune.select(2);
    lune.set_search("song".to_owned());
    lune.set_column_shown(SortColumn::Artist, false);
    lune.player_mut().set_volume(0.4);
    lune.player_mut().toggle_mute();
    let window = Window {
        width: 900.,
        height: 700.,
        maximized: true,
        filter_pane_width: 200.,
        queue_pane_width: 310.,
        queue_shown: false,
        album_grid: true,
        open_album: Some(7),
    };
    lune.quit(Some(&window));

    let mut next = Lune::new(config(dir.path()));
    assert_eq!(
        *next.saved_window(),
        window.state(&lune.browser, &lune.player)
    );
    assert_eq!(next.saved_window().open_album, Some(7));
    assert_eq!(next.browser().state(), lune.browser().state());
    assert_eq!(next.browser().search_text(), "song");
    assert!(
        next.browser()
            .hidden_columns()
            .contains(&SortColumn::Artist)
    );
    assert!((next.player().volume() - 0.4).abs() < 1e-9 && next.player().muted());

    // The library loading keeps what was selected.
    next.apply(Update::Loaded(catalog(5), Queue::default(), None));
    assert!(next.browser().as_saved());
    assert_eq!(viewed(&next), viewed(&lune));
}

#[test]
fn quitting_without_a_window_keeps_the_last_one() {
    let dir = TempDir::new();
    let config = config(dir.path());
    let path = config.window_state_path.clone();
    Lune::new(config).quit(None);
    assert!(!path.exists());
}

#[test]
fn preferences_and_folders_are_saved_in_one_settings_file() {
    let dir = TempDir::new();
    let mut lune = loaded(&dir);
    lune.change_preferences(|preferences| {
        preferences.set_sort_order(SortOrder::Natural);
        preferences.set_thorough_startup_scan(true);
    });
    assert!(lune.take_changes().contains(&Change::Preferences));
    lune.apply(Update::Folders(vec![Folder {
        path: PathBuf::from("/music"),
        scan: None,
    }]));
    let path = config(dir.path()).config_path;
    let saved = Settings::load(&path).unwrap().unwrap();
    assert_eq!(saved.sort_order, SortOrder::Natural);
    assert_eq!(saved.startup_scan, ScanMode::Thorough);
    assert_eq!(saved.library_folders, [PathBuf::from("/music")]);
    assert_eq!(lune.error(), None);
}

#[test]
fn an_unreadable_settings_file_and_the_library_thread_s_errors_show_until_dismissed() {
    let dir = TempDir::new();
    dir.write("config.toml", b"library_folders = [");
    let mut lune = Lune::new(config(dir.path()));
    assert!(lune.error().is_some());
    lune.clear_error();
    assert_eq!(lune.error(), None);
    lune.take_changes();
    lune.apply(Update::Error("the disk is on fire".to_owned()));
    assert_eq!(lune.error(), Some("the disk is on fire"));
    assert_eq!(lune.take_changes(), [Change::Errors]);
}
