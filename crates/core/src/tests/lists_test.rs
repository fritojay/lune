use proptest::prelude::*;
use proptest::sample::Index;

use super::*;
use crate::db;
use crate::test_util::library_with_tracks;

const LIBRARY: [i64; 5] = [1, 2, 3, 4, 5];

fn save(conn: &mut Connection, id: ListId, track_ids: &[i64]) {
    let tx = conn.transaction().unwrap();
    save_items(&tx, id, track_ids).unwrap();
    tx.commit().unwrap();
}

fn stored(conn: &Connection, id: ListId) -> Vec<(i64, i64)> {
    conn.prepare("SELECT position, track_id FROM list_items WHERE list_id = ?1 ORDER BY position")
        .unwrap()
        .query_map([id.0], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn stored_ids(conn: &Connection, id: ListId) -> Vec<i64> {
    stored(conn, id)
        .into_iter()
        .map(|(_, track_id)| track_id)
        .collect()
}

/// How many items `a` and `b` share at their start, and then at their end.
fn same_ends(a: &[i64], b: &[i64]) -> (usize, usize) {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    (start, end)
}

proptest! {
    #[test]
    fn a_save_stores_the_list_and_writes_only_the_items_between_its_unchanged_ends(
        // Few distinct ids, so lists repeat tracks.
        first in prop::collection::vec(0..3i64, 0..20),
        // Each save follows one or two splices: an insert, a removal, a
        // replacement, or a move as a removal and an insert.
        edits in prop::collection::vec(
            prop::collection::vec(
                (any::<Index>(), 0..4usize, prop::collection::vec(0..3i64, 0..4)),
                1..3,
            ),
            0..12,
        ),
    ) {
        let mut conn = db::open_in_memory().unwrap();
        let mut list = first;
        save(&mut conn, ListId::QUEUE, &list);
        prop_assert_eq!(stored_ids(&conn, ListId::QUEUE), list.clone());
        for splices in edits {
            for (at, remove, insert) in splices {
                let at = at.index(list.len() + 1);
                let end = (at + remove).min(list.len());
                list.splice(at..end, insert);
            }
            let before = stored(&conn, ListId::QUEUE);
            let before_ids: Vec<i64> = before.iter().map(|&(_, id)| id).collect();
            let changes = conn.total_changes();
            save(&mut conn, ListId::QUEUE, &list);
            let written = conn.total_changes() - changes;
            let after = stored(&conn, ListId::QUEUE);

            prop_assert_eq!(stored_ids(&conn, ListId::QUEUE), list.clone());
            let (start, end) = same_ends(&before_ids, &list);
            prop_assert_eq!(&after[..start], &before[..start]);
            prop_assert_eq!(&after[after.len() - end..], &before[before.len() - end..]);
            let gone = before.len() - start - end;
            let added = list.len() - start - end;
            prop_assert_eq!(written, (gone + added) as u64);
        }
    }
}

#[test]
fn saving_again_and_again_between_the_same_two_items_keeps_every_item() {
    let mut conn = db::open_in_memory().unwrap();
    let mut list = vec![1, 2];
    save(&mut conn, ListId::QUEUE, &list);
    // Far more than the gap between two items can be halved.
    for n in 0..100 {
        list.insert(1, n);
        save(&mut conn, ListId::QUEUE, &list);
        assert_eq!(stored_ids(&conn, ListId::QUEUE), list, "after {n}");
    }
}

#[test]
fn a_list_saved_without_gaps_takes_items_between_and_after_its_own() {
    let mut conn = db::open_in_memory().unwrap();
    // As migration v12 and saves before gaps left them: positions 0, 1, 2.
    for (position, track_id) in [(0, 7), (1, 8), (2, 9)] {
        conn.execute(
            "INSERT INTO list_items (list_id, position, track_id) VALUES (1, ?1, ?2)",
            [position, track_id],
        )
        .unwrap();
    }
    save(&mut conn, ListId::QUEUE, &[7, 8, 9, 10]);
    assert_eq!(stored_ids(&conn, ListId::QUEUE), [7, 8, 9, 10]);
    save(&mut conn, ListId::QUEUE, &[7, 1, 8, 9, 10]);
    assert_eq!(stored_ids(&conn, ListId::QUEUE), [7, 1, 8, 9, 10]);
    save(&mut conn, ListId::QUEUE, &[1, 9]);
    assert_eq!(stored_ids(&conn, ListId::QUEUE), [1, 9]);
}

#[test]
fn a_new_database_has_an_empty_queue_list() {
    let conn = db::open_in_memory().unwrap();
    assert!(load_items(&conn, ListId::QUEUE).unwrap().is_empty());
}

proptest! {
    #[test]
    fn items_load_as_last_saved_and_keep_their_place_when_tracks_are_forgotten_and_others_added(
        earlier in prop::collection::vec(0..8i64, 0..10),
        // Ids up to the library's; 0 was never a track's.
        track_ids in prop::collection::vec(0..=5i64, 0..20),
        forgotten in prop::sample::subsequence(LIBRARY.to_vec(), 0..=LIBRARY.len()),
        added in 0..4usize,
    ) {
        let mut conn = db::open_in_memory().unwrap();
        library_with_tracks(&conn, &LIBRARY);
        save(&mut conn, ListId::QUEUE, &earlier);
        save(&mut conn, ListId::QUEUE, &track_ids);
        let playlist = Playlist { id: ListId(2), name: "Mix".to_owned(), track_ids: track_ids.clone() };
        let tx = conn.transaction().unwrap();
        save_playlists(&tx, &[], std::slice::from_ref(&playlist)).unwrap();
        tx.commit().unwrap();
        for id in &forgotten {
            conn.execute("UPDATE tracks SET missing_ns = 1 WHERE id = ?1", [id]).unwrap();
        }
        crate::folders::forget_missing(&mut conn, None).unwrap();
        // Tracks found later never take a forgotten track's place.
        conn.execute(
            "INSERT INTO albums (id, album_artist, album_artist_key, title, title_key)
             VALUES (2, 'B', 'b', 'New', 'new')",
            [],
        )
        .unwrap();
        for n in 0..added {
            conn.execute(
                "INSERT INTO tracks (path, mtime_ns, size, album_id, duration_ms, codec)
                 VALUES (?1, 0, 0, 2, 1000, 'mp3')",
                [format!("new-{n}.mp3")],
            )
            .unwrap();
        }

        let expected: Vec<(i64, Option<TrackRef>)> = track_ids
            .iter()
            .map(|&id| {
                let in_library = LIBRARY.contains(&id) && !forgotten.contains(&id);
                let track = TrackRef {
                    id,
                    path: PathBuf::from(format!("{id}.mp3")),
                    replaygain: Gains::default(),
                };
                (id, in_library.then_some(track))
            })
            .collect();
        prop_assert_eq!(load_items(&conn, ListId::QUEUE).unwrap(), expected);
        // Playlists lose the forgotten tracks; the queue's rows wait for its next save.
        let kept: Vec<i64> = track_ids.iter().copied().filter(|id| !forgotten.contains(id)).collect();
        prop_assert_eq!(load_playlists(&conn).unwrap(), [Playlist { track_ids: kept, ..playlist }]);
    }
}

proptest! {
    #[test]
    fn playlists_load_oldest_first_with_their_items_and_without_the_queue(
        playlists in prop::collection::vec(
            (prop::option::of("[a-z ]{0,6}"), 0..3i64, prop::collection::vec(0..8i64, 0..10)),
            0..5,
        ),
        queued in prop::collection::vec(0..8i64, 0..10),
    ) {
        let mut conn = db::open_in_memory().unwrap();
        save(&mut conn, ListId::QUEUE, &queued);
        let mut expected = Vec::new();
        for (id, (name, created_ns, track_ids)) in (2..).zip(&playlists) {
            conn.execute(
                "INSERT INTO lists (id, kind, name, created_ns)
                 VALUES (:id, 'playlist', :name, :created_ns)",
                named_params! { ":id": id, ":name": name, ":created_ns": created_ns },
            )
            .unwrap();
            save(&mut conn, ListId(id), track_ids);
            expected.push((*created_ns, Playlist {
                id: ListId(id),
                name: name.clone().unwrap_or_default(),
                track_ids: track_ids.clone(),
            }));
        }
        expected.sort_by_key(|(created_ns, playlist)| (*created_ns, playlist.id.0));
        let expected: Vec<Playlist> = expected.into_iter().map(|(_, p)| p).collect();
        prop_assert_eq!(load_playlists(&conn).unwrap(), expected);
    }
}

/// Ids 1 to 6, so some snapshots claim the queue's id.
fn arb_playlists() -> impl Strategy<Value = Vec<Playlist>> {
    prop::collection::btree_map(
        1..7i64,
        ("[a-zA-Z ]{0,5}", prop::collection::vec(0..8i64, 0..5)),
        0..5,
    )
    .prop_map(|playlists| {
        playlists
            .into_iter()
            .map(|(id, (name, track_ids))| Playlist {
                id: ListId(id),
                name,
                track_ids,
            })
            .collect()
    })
}

proptest! {
    #[test]
    fn saved_playlists_load_as_the_last_snapshot_and_the_queue_is_never_touched(
        snapshots in prop::collection::vec(arb_playlists(), 1..5),
        queued in prop::collection::vec(0..8i64, 0..5),
    ) {
        let mut conn = db::open_in_memory().unwrap();
        save(&mut conn, ListId::QUEUE, &queued);
        let mut saved = Vec::new();
        for snapshot in &snapshots {
            let tx = conn.transaction().unwrap();
            save_playlists(&tx, &saved, snapshot).unwrap();
            tx.commit().unwrap();
            saved = snapshot.clone();

            let mut loaded = load_playlists(&conn).unwrap();
            loaded.sort_by_key(|p| p.id.0);
            let expected: Vec<&Playlist> =
                snapshot.iter().filter(|p| p.id != ListId::QUEUE).collect();
            prop_assert_eq!(loaded.iter().collect::<Vec<_>>(), expected);
            let queue: Vec<i64> =
                load_items(&conn, ListId::QUEUE).unwrap().into_iter().map(|(id, _)| id).collect();
            prop_assert_eq!(&queue, &queued);
        }
    }

    #[test]
    fn by_name_is_every_playlist_ordered_by_name_ignoring_case_then_id(
        playlists in arb_playlists(),
    ) {
        let sorted = Playlist::by_name(&playlists);
        let mut ids: Vec<i64> = sorted.iter().map(|p| p.id.0).collect();
        let keys: Vec<(String, i64)> =
            sorted.iter().map(|p| (crate::normalize::key(&p.name), p.id.0)).collect();
        prop_assert!(keys.is_sorted());
        ids.sort_unstable();
        prop_assert_eq!(ids, playlists.iter().map(|p| p.id.0).collect::<Vec<_>>());
    }

    #[test]
    fn saving_what_is_already_saved_writes_nothing(playlists in arb_playlists()) {
        let mut conn = db::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        save_playlists(&tx, &[], &playlists).unwrap();
        tx.commit().unwrap();
        let before = conn.total_changes();
        let tx = conn.transaction().unwrap();
        save_playlists(&tx, &playlists, &playlists).unwrap();
        tx.commit().unwrap();
        prop_assert_eq!(conn.total_changes(), before);
    }

    #[test]
    fn an_unused_id_belongs_to_no_stored_list_of_any_kind(
        lists in prop::collection::btree_map(2..50i64, "[a-z_]{1,8}", 0..6),
    ) {
        let conn = db::open_in_memory().unwrap();
        for (id, kind) in &lists {
            conn.execute(
                "INSERT INTO lists (id, kind, created_ns) VALUES (:id, :kind, 0)",
                named_params! { ":id": id, ":kind": kind },
            )
            .unwrap();
        }
        let id = unused_id(&conn).unwrap();
        prop_assert_ne!(id, ListId::QUEUE);
        prop_assert!(lists.keys().all(|&stored| ListId(stored) != id));
    }

    #[test]
    fn a_shown_playlist_stays_while_it_exists_and_else_is_the_first_by_name(
        playlists in arb_playlists(),
        id in prop::option::of(1..9i64),
    ) {
        let id = id.map(ListId);
        let expected = match id {
            Some(id) if playlists.iter().any(|p| p.id == id) => Some(id),
            _ => Playlist::by_name(&playlists).first().map(|p| p.id),
        };
        prop_assert_eq!(Playlist::existing_or_first(id, &playlists), expected);
    }
}

fn playlist(track_ids: Vec<i64>) -> Playlist {
    Playlist {
        id: ListId(2),
        name: String::new(),
        track_ids,
    }
}

proptest! {
    #[test]
    fn removing_keeps_the_other_tracks_in_order(
        track_ids in prop::collection::vec(0..5i64, 0..10),
        positions in prop::collection::vec(0..12usize, 0..6),
    ) {
        let mut edited = playlist(track_ids.clone());
        edited.remove(&positions);
        let kept: Vec<i64> = track_ids
            .iter()
            .enumerate()
            .filter(|(position, _)| !positions.contains(position))
            .map(|(_, &id)| id)
            .collect();
        prop_assert_eq!(edited.track_ids, kept);
    }

    #[test]
    fn moving_puts_the_tracks_together_in_order_before_the_target_and_keeps_the_rest(
        track_ids in prop::collection::vec(0..5i64, 0..10),
        positions in prop::collection::vec(0..12usize, 0..6),
        to in 0..12usize,
    ) {
        let mut edited = playlist(track_ids.clone());
        edited.move_to(&positions, to);
        let picked = |moving: bool| -> Vec<i64> {
            track_ids
                .iter()
                .enumerate()
                .filter(|(position, _)| positions.contains(position) == moving)
                .map(|(_, &id)| id)
                .collect()
        };
        let (moved, rest) = (picked(true), picked(false));
        let to = to.min(track_ids.len());
        let at = (0..to).filter(|position| !positions.contains(position)).count();
        let mut expected = rest;
        expected.splice(at..at, moved);
        prop_assert_eq!(edited.track_ids, expected);
    }
}

proptest! {
    #[test]
    fn a_list_id_parses_back_from_how_it_is_shown(id in any::<i64>()) {
        prop_assert_eq!(ListId(id).to_string().parse::<ListId>().unwrap(), ListId(id));
    }
}
