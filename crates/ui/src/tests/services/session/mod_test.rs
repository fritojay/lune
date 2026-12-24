use super::playlists::Listed;
use super::*;
use std::path::PathBuf;

use lune_core::{Gains, Grouping, Library, Queue, SortColumn, TrackFilter, TrackRef};

use crate::test_util::{QueuedCalls, list_track};

const ALL: [Change; 14] = [
    Change::Catalog,
    Change::View,
    Change::ViewRefreshed,
    Change::Missing,
    Change::LeftOut,
    Change::Playlists,
    Change::Queue,
    Change::Played,
    Change::Browse,
    Change::Columns,
    Change::OutputDevice,
    Change::ReplayGain,
    Change::Folders,
    Change::NowPlaying,
];

/// The changes sent from now on, in order.
fn recorded() -> Rc<RefCell<Vec<Change>>> {
    let changes = Rc::new(RefCell::new(Vec::new()));
    for change in ALL {
        let sink = Rc::clone(&changes);
        subscribe(change, move || sink.borrow_mut().push(change)).detach();
    }
    changes
}

#[test]
fn each_setter_sends_its_change() {
    let changes = recorded();
    set_catalog(Catalog::new(Vec::new()));
    set_view(View::default(), false);
    set_view(View::default(), true);
    set_missing(Vec::new());
    set_left_out(Arc::default());
    load_playlists(Vec::new(), id("2"));
    notify(Change::Queue);
    set_browse(BrowseState::default());
    set_browse(BrowseState::default());
    set_hidden_columns(BTreeSet::from([SortColumn::Artist]));
    set_hidden_columns(BTreeSet::from([SortColumn::Artist]));
    set_has_folders(true);
    set_has_folders(true);
    set_has_folders(false);
    set_now_playing(Some(4));
    set_now_playing(Some(4));
    set_now_playing(None);
    replaygain_changed();
    assert_eq!(
        *changes.borrow(),
        [
            Change::Catalog,
            Change::ViewRefreshed,
            Change::View,
            Change::Missing,
            Change::LeftOut,
            Change::Playlists,
            Change::Queue,
            Change::Browse,
            Change::Columns,
            Change::Folders,
            Change::Folders,
            Change::NowPlaying,
            Change::NowPlaying,
            Change::ReplayGain,
        ]
    );
}

#[test]
fn only_the_listeners_of_a_change_hear_it_in_the_order_they_subscribed() {
    let order = Rc::new(RefCell::new(Vec::new()));
    for (listener, change) in [(0, Change::Queue), (1, Change::Missing), (2, Change::Queue)] {
        let order = Rc::clone(&order);
        subscribe(change, move || order.borrow_mut().push(listener)).detach();
    }
    notify(Change::Queue);
    notify(Change::Queue);
    assert_eq!(*order.borrow(), [0, 2, 0, 2]);
}

#[test]
fn on_change_queues_its_call_for_the_ui_thread_rather_than_running_it_in_the_change() {
    let ui = QueuedCalls::default();
    on_change(ui.clone(), Change::Folders, |heard: &mut u32| *heard += 1).detach();
    set_has_folders(true);
    set_has_folders(false);
    let mut heard = 0;
    assert_eq!(ui.run(&mut heard), 2);
    assert_eq!(heard, 2);
}

#[test]
fn a_listener_can_read_the_new_state_and_subscribe() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    subscribe(Change::Catalog, move || {
        sink.borrow_mut().push(catalog().map_or(0, |c| c.len()));
        subscribe(Change::Catalog, || {}).detach();
    })
    .detach();
    set_catalog(Catalog::new(vec![list_track(1, 1, None)]));
    assert_eq!(*seen.borrow(), [1]);
}

#[test]
fn a_dropped_subscription_hears_nothing_more_and_is_forgotten() {
    let heard = Rc::new(RefCell::new(0));
    let sink = Rc::clone(&heard);
    let subscription = subscribe(Change::Queue, move || *sink.borrow_mut() += 1);
    notify(Change::Queue);
    drop(subscription);
    notify(Change::Queue);
    assert_eq!(*heard.borrow(), 1);
    assert_eq!(Rc::strong_count(&heard), 1);
}

#[test]
fn a_play_updates_the_catalog_the_list_models_hold_rather_than_a_copy() {
    set_catalog(Catalog::new(vec![
        list_track(1, 1, None),
        list_track(2, 2, None),
    ]));
    let held = catalog().unwrap();
    let changes = recorded();
    record_play(2);
    assert!(Rc::ptr_eq(&held, &catalog().unwrap()));
    assert_eq!(*changes.borrow(), [Change::Played]);
    let played = held.view(Grouping::RecentlyPlayed, &TrackFilter::All);
    assert_eq!(
        played
            .tracks
            .iter()
            .map(|&i| held.track(i).unwrap().id)
            .collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn nothing_is_sent_without_a_change() {
    let changes = recorded();
    let _ = (catalog(), view(), missing(), left_out());
    assert!(changes.borrow().is_empty());
}

fn id(id: &str) -> ListId {
    id.parse().unwrap()
}

fn playlist(id: &str, track_ids: Vec<i64>) -> Playlist {
    Playlist {
        id: self::id(id),
        name: format!("list {id}"),
        track_ids,
    }
}

#[test]
fn a_playlist_edit_shows_at_once_and_is_announced() {
    load_playlists(
        vec![playlist("2", vec![5]), playlist("3", vec![1])],
        id("4"),
    );
    let changes = recorded();
    edit_playlists(|playlists| {
        playlists[0].track_ids.push(1);
        playlists.remove(1);
    });
    assert_eq!(*playlists(), [playlist("2", vec![5, 1])]);
    assert_eq!(*changes.borrow(), [Change::Playlists]);
}

#[test]
fn deleted_tracks_leave_the_playlists_and_the_queue_and_the_rest_keep_their_order() {
    load_playlists(
        vec![playlist("2", vec![1, 5, 2, 5]), playlist("3", vec![2, 3])],
        id("4"),
    );
    let track = |id: i64| TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains::default(),
    };
    let mut saved = Queue::default();
    let _ = saved.replace([5, 1, 5, 2].map(track), 2);
    let queue = QueueManager::default();
    queue.load(saved);
    let changes = recorded();

    forget_tracks(&[5, 3, 9], &queue);

    assert_eq!(
        *playlists(),
        [playlist("2", vec![1, 2]), playlist("3", vec![2])]
    );
    let queued: Vec<i64> = queue.get().items().iter().map(|i| i.track_id).collect();
    assert_eq!(queued, [1, 2]);
    assert_eq!(*changes.borrow(), [Change::Playlists, Change::Queue]);

    changes.borrow_mut().clear();
    forget_tracks(&[5, 7], &queue);
    assert!(changes.borrow().is_empty(), "nothing held them");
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
        playlist("2", vec![1, 2, 2]),
        playlist("3", vec![2, 9]),
        playlist("4", vec![9]),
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

#[test]
fn before_the_playlists_load_nothing_can_change_them() {
    let changes = recorded();
    edit_playlists(|playlists| playlists.push(playlist("2", Vec::new())));
    assert_eq!(create_playlist("Mix".to_owned(), vec![1]), None);
    assert!(playlists().is_empty());
    assert!(changes.borrow().is_empty());
}

#[test]
fn new_playlists_take_the_unused_id_then_the_ones_after_it() {
    load_playlists(vec![playlist("2", Vec::new())], id("9"));
    assert_eq!(create_playlist("A".to_owned(), vec![1]), Some(id("9")));
    assert_eq!(create_playlist("B".to_owned(), Vec::new()), Some(id("10")));
    let all = playlists();
    let made: Vec<(ListId, &str, &[i64])> = all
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

/// A library with one track, and its id.
fn library_with_a_track(dir: &crate::test_util::TempDir) -> (Library, i64) {
    dir.wav("music/1.wav");
    let mut library = Library::open(&dir.path().join("library.sqlite3")).unwrap();
    library
        .scan(
            &dir.path().join("music"),
            lune_core::ScanMode::Thorough,
            |_| {},
        )
        .unwrap();
    let id = library.track_list().unwrap()[0].id;
    (library, id)
}

#[test]
fn a_batch_of_saves_records_every_play_and_the_last_playlists() {
    let dir = crate::test_util::TempDir::new();
    let (mut library, track) = library_with_a_track(&dir);
    let at = |secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let mut saver = Saver::new(&library);
    saver.write(
        &mut library,
        &[
            Save::Playlists(vec![playlist("2", vec![track])]),
            Save::Play(track, at(10)),
            Save::Playlists(vec![playlist("3", vec![track, track])]),
            Save::Play(track, at(20)),
        ],
    );
    assert_eq!(
        library.playlists().unwrap(),
        [playlist("3", vec![track, track])]
    );
    assert_eq!(
        library.track_list().unwrap()[0].played_ns,
        Some(20_000_000_000)
    );

    // Saved against what is stored now, so dropping the last one deletes it.
    saver.write(&mut library, &[Save::Playlists(Vec::new())]);
    assert!(library.playlists().unwrap().is_empty());
}
