use std::collections::HashSet;
use std::io;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::named_params;

use super::*;
use crate::folders::prune;
use crate::query::ListTrack;
use crate::scan::read::BATCH_SIZE;
use crate::tag_details::{TagEntry, TrackDetails};
use crate::tags::READER_VERSION;
use crate::test_util::{
    TempDir, art, art_hashes, meta, missing_titles, ogg_opus, present_titles, scan_counting,
    scan_tags, scan_with, wav_bytes,
};
use crate::{db, query};

fn with_year(mut m: TrackMeta, year: Option<i32>) -> TrackMeta {
    m.year = year;
    m
}

fn with_genre(mut m: TrackMeta, genre: &str) -> TrackMeta {
    m.genre = Some(genre.to_owned());
    m
}

fn album_genres(conn: &Connection) -> Vec<Option<String>> {
    query::track_list(conn)
        .unwrap()
        .into_iter()
        .map(|t| t.album_genre)
        .collect()
}

fn genres(names: &[&str]) -> Vec<Option<String>> {
    names.iter().map(|&name| Some(name.to_owned())).collect()
}

fn with_disc(mut m: TrackMeta, disc: u32) -> TrackMeta {
    m.disc_no = Some(disc);
    m
}

fn titles(conn: &Connection, album_id: i64) -> Vec<String> {
    query::album_tracks(conn, album_id)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

#[test]
fn a_file_that_fails_to_read_is_left_out_with_why_and_the_scan_goes_on() {
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    type Reader = fn(&Path) -> Result<TrackMeta>;
    let failures: [(Reader, LeftOutReason); 2] = [
        (
            |_| panic!("simulated parser bug"),
            LeftOutReason::Tags("the tag parser panicked".into()),
        ),
        (
            |path| {
                Err(CoreError::Io {
                    path: path.to_path_buf(),
                    source: io::Error::from(io::ErrorKind::PermissionDenied),
                })
            },
            LeftOutReason::Unreadable(denied().to_string()),
        ),
    ];
    for (fail, reason) in failures {
        let dir = TempDir::new();
        dir.touch("bad.mp3");
        dir.touch("good.mp3");
        let mut conn = db::open_in_memory().unwrap();
        let report = scan_with(&mut conn, dir.path(), ScanMode::Thorough, |path: &Path| {
            if path.ends_with("bad.mp3") {
                return fail(path);
            }
            Ok(meta("Artist", "Album", 1))
        })
        .unwrap();
        let bad = std::fs::canonicalize(dir.path()).unwrap().join("bad.mp3");
        assert_eq!(report.left_out, [LeftOut { path: bad, reason }]);
        assert_eq!(report.added, 1);
    }
}

// Creating the links needs `std::os::unix`; the code under test is portable.
#[cfg(unix)]
#[test]
fn symlinks_inside_a_folder_are_not_followed() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new();
    let outside = TempDir::new();
    let real = dir.touch("music/real/01.mp3");
    outside.touch("elsewhere/02.mp3");
    symlink(&real, dir.path().join("music/link.mp3")).unwrap();
    symlink(
        outside.path().join("elsewhere"),
        dir.path().join("music/linked"),
    )
    .unwrap();
    symlink(dir.path(), dir.path().join("music/real/loop")).unwrap();
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(
        &mut conn,
        &dir.path().join("music"),
        ScanMode::Thorough,
        |_: &Path| Ok(meta("A", "B", 1)),
    )
    .unwrap();
    assert_eq!(report.added, 1, "{report:?}");
    let music = std::fs::canonicalize(dir.path().join("music")).unwrap();
    assert_eq!(
        report.left_out,
        [LeftOut {
            path: music.join("link.mp3"),
            reason: LeftOutReason::Link,
        }],
        "only the linked file is left out"
    );
    let paths: Vec<String> = conn
        .prepare("SELECT path FROM tracks")
        .unwrap()
        .query_map([], |r| r.get("path"))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(paths[0].ends_with("real/01.mp3"), "{paths:?}");
}

// Linux takes any bytes in a name; macOS refuses ones that aren't UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_name_isnt_utf8_is_left_out_by_its_path() {
    let dir = TempDir::new();
    let mut name = crate::test_util::non_utf8_name();
    name.push(".mp3");
    let path = std::fs::canonicalize(dir.path()).unwrap().join(name);
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    std::fs::write(&path, b"").unwrap();
    dir.touch("good.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(&mut conn, dir.path(), ScanMode::Thorough, |_: &Path| {
        Ok(meta("A", "B", 1))
    })
    .unwrap();
    assert_eq!(report.added, 1, "{report:?}");
    assert_eq!(
        report.left_out,
        [LeftOut {
            path,
            reason: LeftOutReason::NonUtf8Name,
        }]
    );
}

// Taking away read permission needs `std::os::unix`. Root reads the folder
// anyway, so run as root this checks nothing.
#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_listed_is_left_out_with_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    dir.touch("locked/01.mp3");
    let locked = std::fs::canonicalize(dir.path()).unwrap().join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        std::fs::read_dir(&locked).is_err(),
        "the folder is still readable: run the tests as a user other than root"
    );
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(&mut conn, dir.path(), ScanMode::Thorough, |_: &Path| {
        Ok(meta("A", "B", 1))
    });
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let report = report.unwrap();
    let [
        LeftOut {
            path,
            reason: LeftOutReason::Unreadable(why),
        },
    ] = report.left_out.as_slice()
    else {
        panic!("{report:?}");
    };
    assert_eq!(path, &locked);
    assert!(why.contains("ermission denied"), "{why}");
}

#[test]
fn what_was_left_out_is_counted_by_reason() {
    let file = |reason| LeftOut {
        path: PathBuf::from("x"),
        reason,
    };
    assert_eq!(LeftOutCounts::of(&[]), LeftOutCounts::default());
    let files = [
        file(LeftOutReason::Tags("bad".into())),
        file(LeftOutReason::Link),
        file(LeftOutReason::Unreadable("denied".into())),
        file(LeftOutReason::Link),
        file(LeftOutReason::NonUtf8Name),
        file(LeftOutReason::Tags("worse".into())),
        file(LeftOutReason::Link),
        file(LeftOutReason::UnsupportedCodec("opus".into())),
    ];
    assert_eq!(
        LeftOutCounts::of(&files),
        LeftOutCounts {
            tags: 2,
            links: 3,
            non_utf8_names: 1,
            unreadable: 1,
            unsupported_codecs: 1,
        }
    );
}

#[test]
fn a_file_in_a_codec_that_cant_play_is_left_out_and_its_old_track_removed() {
    let dir = TempDir::new();
    dir.write("music/opus.ogg", &ogg_opus());
    dir.write("music/pcm.wav", &wav_bytes(100));
    let music = dir.path().join("music");
    let opus = std::fs::canonicalize(&music).unwrap().join("opus.ogg");
    let left_out = || {
        vec![LeftOut {
            path: opus.clone(),
            reason: LeftOutReason::UnsupportedCodec("opus".into()),
        }]
    };
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(&mut conn, &music, ScanMode::Thorough, read_track_meta).unwrap();
    assert_eq!((report.added, report.left_out), (1, left_out()));

    // A track read before codecs were checked, by an older reader.
    scan_with(&mut conn, &music, ScanMode::Thorough, |_: &Path| {
        Ok(meta("Artist", "Album", 1))
    })
    .unwrap();
    conn.execute(
        "UPDATE tracks SET reader_version = :reader_version",
        named_params! { ":reader_version": READER_VERSION - 1 },
    )
    .unwrap();
    assert_eq!(query::track_list(&conn).unwrap().len(), 2);
    let report = scan_with(&mut conn, &music, ScanMode::Quick, read_track_meta).unwrap();
    assert_eq!(
        (report.removed, &report.left_out),
        (1, &left_out()),
        "{report:?}"
    );
    let codecs: Vec<String> = query::track_list(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.codec)
        .collect();
    assert_eq!(codecs, ["wav"]);
}

// Creating the links needs `std::os::unix`; the code under test is portable.
#[cfg(unix)]
#[test]
fn a_folder_that_is_itself_a_link_is_scanned() {
    let dir = TempDir::new();
    dir.touch("real/01.mp3");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("real"), &link).unwrap();
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(&mut conn, &link, ScanMode::Thorough, |_: &Path| {
        Ok(meta("A", "B", 1))
    })
    .unwrap();
    assert_eq!(report.added, 1, "{report:?}");
}

#[test]
fn same_title_by_different_album_artists_is_two_albums() {
    let dir = TempDir::new();
    dir.touch("a.mp3");
    dir.touch("b.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("a.mp3", meta("Queen", "Greatest Hits", 1)),
            ("b.mp3", meta("ABBA", "Greatest Hits", 1)),
        ],
    );
    assert_eq!(query::albums(&conn).unwrap().len(), 2);
}

#[test]
fn a_multi_disc_album_across_folders_is_one_album_in_disc_order() {
    let dir = TempDir::new();
    for rel in ["CD2/01.mp3", "CD1/02.mp3", "CD1/01.mp3"] {
        dir.touch(rel);
    }
    let mut conn = db::open_in_memory().unwrap();
    let mut d2 = with_disc(meta("Pink Floyd", "The Wall", 1), 2);
    d2.title = Some("disc 2".into());
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("CD2/01.mp3", d2),
            (
                "CD1/02.mp3",
                with_disc(meta("Pink Floyd", "The Wall", 2), 1),
            ),
            (
                "CD1/01.mp3",
                with_disc(meta("Pink Floyd", "the  wall", 1), 1),
            ),
        ],
    );
    let albums = query::albums(&conn).unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(
        titles(&conn, albums[0].id),
        ["Track 1", "Track 2", "disc 2"]
    );
}

#[test]
fn keys_ignore_case_whitespace_and_unicode_composition() {
    let dir = TempDir::new();
    dir.touch("a.mp3");
    dir.touch("b.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("a.mp3", meta("Beyonc\u{e9}", "Lemonade", 1)),
            ("b.mp3", meta("  BEYONCE\u{301} ", "lemonade", 2)),
        ],
    );
    assert_eq!(query::albums(&conn).unwrap().len(), 1);
}

#[test]
fn album_year_is_the_max_and_never_reorders_tracks() {
    let dir = TempDir::new();
    for rel in ["1.mp3", "2.mp3", "3.mp3"] {
        dir.touch(rel);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", with_year(meta("A", "Album", 1), Some(2001))),
            // A single released earlier, and a track with no year.
            ("2.mp3", with_year(meta("A", "Album", 2), Some(1995))),
            ("3.mp3", with_year(meta("A", "Album", 3), None)),
        ],
    );
    let album = &query::albums(&conn).unwrap()[0];
    assert_eq!(album.year_max, Some(2001));
    assert_eq!(titles(&conn, album.id), ["Track 1", "Track 2", "Track 3"]);
}

#[test]
fn album_genre_is_the_first_genre_in_album_order_and_tracks_keep_their_own() {
    let dir = TempDir::new();
    for rel in ["1.mp3", "2.mp3", "3.mp3"] {
        dir.touch(rel);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("3.mp3", with_genre(meta("A", "Album", 3), "Rock")),
            ("2.mp3", with_genre(meta("A", "Album", 2), "Jazz")),
            ("1.mp3", meta("A", "Album", 1)),
        ],
    );
    let list = query::track_list(&conn).unwrap();
    let track_genres: Vec<_> = list.iter().map(|t| t.genre.as_deref()).collect();
    assert_eq!(track_genres, [None, Some("Jazz"), Some("Rock")]);
    assert_eq!(album_genres(&conn), genres(&["Jazz"; 3]));
}

#[test]
fn a_missing_track_no_longer_gives_its_album_a_genre() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let m2 = with_genre(meta("A", "Album", 2), "Rock");
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", with_genre(meta("A", "Album", 1), "Jazz")),
            ("2.mp3", m2.clone()),
        ],
    );
    assert_eq!(album_genres(&conn), genres(&["Jazz"; 2]));

    dir.remove("1.mp3");
    scan_tags(&mut conn, &dir, &[("2.mp3", m2)]);
    assert_eq!(album_genres(&conn), genres(&["Rock"]));
}

#[test]
fn track_and_album_genres_follow_the_tags_on_rescan() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let m2 = with_genre(meta("A", "Album", 2), "Rock");
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", with_genre(meta("A", "Album", 1), "Jazz")),
            ("2.mp3", m2.clone()),
        ],
    );

    dir.write("1.mp3", b"retagged");
    let report = scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", with_genre(meta("A", "Album", 1), "Soul")),
            ("2.mp3", m2.clone()),
        ],
    );
    assert_eq!(report.updated, 1);
    let track_genres: Vec<_> = query::track_list(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.genre)
        .collect();
    assert_eq!(track_genres, genres(&["Soul", "Rock"]));
    assert_eq!(album_genres(&conn), genres(&["Soul"; 2]));

    dir.write("1.mp3", b"genre removed");
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", meta("A", "Album", 1)), ("2.mp3", m2)],
    );
    assert_eq!(album_genres(&conn), genres(&["Rock"; 2]));
}

#[test]
fn an_album_with_no_genres_has_none() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(album_genres(&conn), [None]);
}

#[test]
fn an_album_with_no_years_is_unknown() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(query::albums(&conn).unwrap()[0].year_max, None);
}

#[test]
fn rescans_update_years_and_hide_deleted_tracks_and_empty_albums() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let m1 = with_year(meta("A", "Album", 1), Some(2000));
    let m2 = with_year(meta("A", "Album", 2), Some(2010));
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", m1.clone()), ("2.mp3", m2.clone())],
    );
    assert_eq!(query::albums(&conn).unwrap()[0].year_max, Some(2010));

    let report = scan_tags(&mut conn, &dir, &[("1.mp3", m1.clone()), ("2.mp3", m2)]);
    assert_eq!(report.unchanged, 2);

    dir.write("2.mp3", b"changed");
    let m2 = with_year(meta("A", "Album", 2), Some(2005));
    let report = scan_tags(&mut conn, &dir, &[("1.mp3", m1.clone()), ("2.mp3", m2)]);
    assert_eq!(report.updated, 1);
    assert_eq!(query::albums(&conn).unwrap()[0].year_max, Some(2005));

    dir.remove("2.mp3");
    let report = scan_tags(&mut conn, &dir, &[("1.mp3", m1)]);
    assert_eq!(report.missing, 1);
    assert_eq!(query::albums(&conn).unwrap()[0].year_max, Some(2000));

    dir.remove("1.mp3");
    scan_tags(&mut conn, &dir, &[]);
    assert!(query::albums(&conn).unwrap().is_empty());
}

#[test]
fn unused_art_is_deleted() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let mut m = meta("A", "Album", 1);
    m.art = Some(crate::EmbeddedArt {
        hash: "abc".into(),
        mime: None,
    });
    scan_tags(&mut conn, &dir, &[("1.mp3", m)]);
    assert_eq!(query::stats(&conn).unwrap().art, 1);
    dir.write("1.mp3", b"no art now");
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(query::stats(&conn).unwrap().art, 0);
}

#[test]
fn album_display_strings_follow_the_tags_on_rescan() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", meta("the beatles", "abbey road", 1))],
    );
    dir.write("1.mp3", b"retagged");
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", meta("The Beatles", "Abbey Road", 1))],
    );
    let albums = query::albums(&conn).unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(
        (albums[0].album_artist.as_str(), albums[0].title.as_str()),
        ("The Beatles", "Abbey Road")
    );
    let hits = query::search(&conn, "abbey", 10).unwrap();
    assert_eq!(hits[0].album, "Abbey Road");
}

#[test]
fn an_empty_library_has_an_empty_track_list() {
    let conn = db::open_in_memory().unwrap();
    assert!(query::track_list(&conn).unwrap().is_empty());
}

#[test]
fn every_tag_comes_back_in_its_own_field() {
    let dir = TempDir::new();
    dir.touch("1.flac");
    let tags = TrackMeta {
        title: Some("Title".to_owned()),
        artist: Some("Artist".to_owned()),
        album_artist: Some("Album Artist".to_owned()),
        album: Some("Album".to_owned()),
        track_no: Some(3),
        disc_no: Some(2),
        year: Some(1987),
        genre: Some("Genre".to_owned()),
        more: crate::tags::MoreValues::default(),
        duration_ms: 234_567,
        codec: "flac".to_owned(),
        sample_rate: Some(48_000),
        bitrate_kbps: Some(912),
        art: Some(crate::EmbeddedArt {
            hash: "abc".into(),
            mime: None,
        }),
        replaygain: crate::Gains {
            track_gain: Some(-6.5),
            track_peak: Some(0.75),
            album_gain: None,
            album_peak: Some(1.25),
        },
        details: TrackDetails {
            file_type: "Flac".to_owned(),
            tags: vec![TagEntry {
                tag: "Vorbis comments".to_owned(),
                key: "MOOD".to_owned(),
                value: Some("calm".to_owned()),
                bytes: None,
            }],
            ..TrackDetails::default()
        },
    };
    let details = tags.details.clone();
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(&mut conn, &dir, &[("1.flac", tags)]);
    let id = query::track_list(&conn).unwrap()[0].id;
    let played = SystemTime::UNIX_EPOCH + Duration::from_secs(5);
    query::record_play(&conn, id, played).unwrap();

    let list = query::track_list(&conn).unwrap();
    let [track] = list.as_slice() else {
        panic!("{list:?}");
    };
    assert_eq!(
        *track,
        ListTrack {
            id,
            path: track.path.clone(),
            title: "Title".to_owned(),
            artist: Some("Artist".to_owned()),
            album_id: track.album_id,
            album: "Album".to_owned(),
            album_key: "album".to_owned(),
            album_artist: "Album Artist".to_owned(),
            album_artist_key: "album artist".to_owned(),
            art_id: track.art_id,
            album_year: Some(1987),
            album_genre: Some("Genre".to_owned()),
            genre: Some("Genre".to_owned()),
            disc_no: Some(2),
            track_no: Some(3),
            duration_ms: 234_567,
            codec: "flac".to_owned(),
            sample_rate: Some(48_000),
            bitrate_kbps: Some(912),
            added_ns: track.added_ns,
            played_ns: Some(unix_ns(played)),
            replaygain: crate::Gains {
                track_gain: Some(-6.5),
                track_peak: Some(0.75),
                album_gain: None,
                album_peak: Some(1.25),
            },
        }
    );
    assert!(track.path.ends_with("1.flac"));
    assert!(track.art_id.is_some());
    assert!(track.added_ns.is_some_and(|added| added != unix_ns(played)));
    assert_eq!(query::album_tracks(&conn, track.album_id).unwrap(), list);
    assert_eq!(query::search(&conn, "title", 10).unwrap(), list);
    let properties = query::track_properties(&conn, id).unwrap().unwrap();
    assert_eq!(
        properties,
        query::TrackProperties {
            id,
            path: track.path.to_str().unwrap().to_owned(),
            size: 0,
            modified_ns: properties.modified_ns,
            added_ns: track.added_ns,
            played_ns: Some(unix_ns(played)),
            missing_ns: None,
            codec: "flac".to_owned(),
            duration_ms: 234_567,
            sample_rate: Some(48_000),
            bitrate_kbps: Some(912),
            details: Some(details),
        }
    );
    assert!(properties.modified_ns.is_some());
}

#[test]
fn replaygain_is_stored_and_a_rescan_replaces_it() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let gains = |conn: &Connection| -> [Option<f64>; 4] {
        conn.query_row(
            "SELECT rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak FROM tracks",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )
        .unwrap()
    };
    let mut conn = db::open_in_memory().unwrap();
    let mut tagged = meta("A", "Album", 1);
    tagged.replaygain = crate::Gains {
        track_gain: Some(-6.5),
        track_peak: Some(0.75),
        album_gain: Some(-7.25),
        album_peak: None,
    };
    scan_tags(&mut conn, &dir, &[("1.mp3", tagged)]);
    assert_eq!(gains(&conn), [Some(-6.5), Some(0.75), Some(-7.25), None]);

    dir.write("1.mp3", b"changed");
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(gains(&conn), [None; 4]);
}

#[test]
fn the_track_list_groups_albums_by_key_in_album_order() {
    let dir = TempDir::new();
    let files = ["1.mp3", "2.mp3", "3.mp3", "4.mp3", "5.mp3", "6.mp3"];
    for f in files {
        dir.touch(f);
    }
    let mut no_title = meta("beta", "Greatest Hits", 1);
    no_title.title = None;
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            (
                "1.mp3",
                with_year(meta("Gamma", "Greatest Hits", 1), Some(1990)),
            ),
            ("2.mp3", with_disc(meta("alpha", "Live", 1), 2)),
            ("3.mp3", meta("alpha", "Live", 2)),
            (
                "4.mp3",
                with_year(meta("Gamma", "Greatest Hits", 2), Some(2001)),
            ),
            ("5.mp3", no_title),
            ("6.mp3", meta("alpha", "Live", 1)),
        ],
    );

    let list = query::track_list(&conn).unwrap();
    let rows: Vec<(&str, &str, &str, Option<i32>)> = list
        .iter()
        .map(|t| {
            (
                t.album_artist.as_str(),
                t.album.as_str(),
                t.title.as_str(),
                t.album_year,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("alpha", "Live", "Track 1", None),
            ("alpha", "Live", "Track 2", None),
            ("alpha", "Live", "Track 1", None),
            ("beta", "Greatest Hits", "5.mp3", None),
            ("Gamma", "Greatest Hits", "Track 1", Some(2001)),
            ("Gamma", "Greatest Hits", "Track 2", Some(2001)),
        ]
    );
    assert_eq!(list[2].disc_no, Some(2), "disc 2 comes after disc 1");
    assert_eq!(list[0].duration_ms, 1000);
    assert_eq!(list[0].artist.as_deref(), Some("alpha"));
}

#[test]
fn scanning_never_modifies_music_files() {
    let dir = TempDir::new();
    let paths: Vec<PathBuf> = (0..4)
        .map(|i| dir.write(&format!("{i}.wav"), &wav_bytes(1000 + i)))
        .collect();
    let fingerprint = |p: &PathBuf| {
        let meta = std::fs::metadata(p).unwrap();
        let bytes = std::fs::read(p).unwrap();
        (blake3::hash(&bytes), meta.len(), meta.modified().unwrap())
    };
    let before: Vec<_> = paths.iter().map(fingerprint).collect();
    let mut conn = db::open_in_memory().unwrap();
    let report = scan(&mut conn, dir.path(), ScanMode::Thorough, &mut |_| {}).unwrap();
    assert_eq!(report.added, 4);
    scan(&mut conn, dir.path(), ScanMode::Quick, &mut |_| {}).unwrap();
    let after: Vec<_> = paths.iter().map(fingerprint).collect();
    assert_eq!(before, after);
}

#[test]
fn the_track_list_orders_an_artists_albums_by_year_with_unknown_last() {
    let dir = TempDir::new();
    for f in ["1.mp3", "2.mp3", "3.mp3"] {
        dir.touch(f);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", meta("Artist", "Apple", 1)),
            ("2.mp3", with_year(meta("Artist", "Zebra", 1), Some(1990))),
            ("3.mp3", with_year(meta("Artist", "Mango", 1), Some(2000))),
        ],
    );
    let albums: Vec<String> = query::track_list(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.album)
        .collect();
    assert_eq!(albums, ["Zebra", "Mango", "Apple"]);
}

#[test]
fn search_ids_returns_every_match_and_nothing_for_empty_input() {
    let dir = TempDir::new();
    for f in ["1.mp3", "2.mp3", "3.mp3"] {
        dir.touch(f);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(
        &mut conn,
        &dir,
        &[
            ("1.mp3", meta("Radiohead", "Kid A", 1)),
            ("2.mp3", meta("Radiohead", "Kid A", 2)),
            ("3.mp3", meta("Portishead", "Dummy", 1)),
        ],
    );
    assert_eq!(query::search_ids(&conn, "radio").unwrap().len(), 2);
    assert_eq!(query::search_ids(&conn, "dummy portis").unwrap().len(), 1);
    assert!(query::search_ids(&conn, "   ").unwrap().is_empty());
    assert!(query::search_ids(&conn, "nothing").unwrap().is_empty());
}

#[test]
fn a_changed_cover_drops_the_old_one_unless_another_track_still_has_it() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let with = |n, hash| TrackMeta {
        art: art(hash),
        ..meta("A", "Album", n)
    };
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", with(1, "old")), ("2.mp3", with(2, "old"))],
    );
    assert_eq!(art_hashes(&conn), ["old"]);

    dir.write("1.mp3", b"new cover");
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", with(1, "new")), ("2.mp3", with(2, "old"))],
    );
    assert_eq!(
        art_hashes(&conn),
        ["new", "old"],
        "2.mp3 still has the old one"
    );

    dir.write("2.mp3", b"new cover");
    scan_tags(
        &mut conn,
        &dir,
        &[("1.mp3", with(1, "new")), ("2.mp3", with(2, "new"))],
    );
    assert_eq!(art_hashes(&conn), ["new"]);

    dir.remove("1.mp3");
    dir.remove("2.mp3");
    scan_tags(&mut conn, &dir, &[]);
    assert_eq!(
        art_hashes(&conn),
        ["new"],
        "missing tracks keep their cover"
    );
}

#[test]
fn rescanning_a_folder_leaves_folders_that_share_its_name_prefix_alone() {
    let dir = TempDir::new();
    let mut conn = db::open_in_memory().unwrap();
    // "keep." ("keep[" on Windows) sorts just before "keep" and the separator,
    // "keeper" just after it.
    let before_sep = char::from(std::path::MAIN_SEPARATOR as u8 - 1);
    let just_before = format!("keep{before_sep}/1.mp3");
    for f in ["keep/1.mp3", &just_before, "keeper/1.mp3"] {
        dir.touch(f);
    }
    let all = [
        ("keep/1.mp3", meta("A", "Kept", 1)),
        (&just_before, meta("B", "Dot", 1)),
        ("keeper/1.mp3", meta("C", "Sibling", 1)),
    ];
    scan_tags(&mut conn, &dir, &all);
    dir.remove("keep/1.mp3");
    let report = scan_with(
        &mut conn,
        &dir.path().join("keep"),
        ScanMode::Thorough,
        |_: &Path| Ok(meta("A", "Kept", 1)),
    )
    .unwrap();
    assert_eq!(report.missing, 1, "{report:?}");
    assert_eq!(query::stats(&conn).unwrap().tracks, 2);
}

fn track_list(conn: &Connection) -> HashMap<u32, ListTrack> {
    query::track_list(conn)
        .unwrap()
        .into_iter()
        .map(|t| (t.track_no.unwrap(), t))
        .collect()
}

#[test]
fn a_new_track_is_dated_by_the_earlier_of_its_created_and_modified_times() {
    let dir = TempDir::new();
    let path = dir.touch("1.mp3");
    let modified = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(modified).unwrap();
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(track_list(&conn)[&1].added_ns, Some(unix_ns(modified)));
}

#[test]
fn a_changed_file_keeps_its_date_added_and_last_play() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    let before = track_list(&conn)[&1].clone();
    let played = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    query::record_play(&conn, before.id, played).unwrap();

    dir.write("1.mp3", b"retagged");
    let report = scan_tags(&mut conn, &dir, &[("1.mp3", meta("A", "Album", 1))]);
    assert_eq!(report.updated, 1);
    let after = &track_list(&conn)[&1];
    assert_eq!(after.added_ns, before.added_ns);
    assert_eq!(after.played_ns, Some(unix_ns(played)));
}

#[test]
fn a_rescan_dates_unchanged_tracks_from_before_dates_were_stored() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let tags = [
        ("1.mp3", meta("A", "Album", 1)),
        ("2.mp3", meta("A", "Album", 2)),
    ];
    scan_tags(&mut conn, &dir, &tags);
    let dated = track_list(&conn)[&1].added_ns;
    conn.execute("UPDATE tracks SET added_ns = NULL", [])
        .unwrap();

    let report = scan_tags(&mut conn, &dir, &tags);
    assert_eq!((report.unchanged, report.dated), (2, 2));
    assert_eq!(track_list(&conn)[&1].added_ns, dated);

    let report = scan_tags(&mut conn, &dir, &tags);
    assert_eq!(report.dated, 0);
}

#[test]
fn a_play_of_a_removed_track_is_ignored() {
    let conn = db::open_in_memory().unwrap();
    query::record_play(&conn, 42, SystemTime::now()).unwrap();
}

#[test]
fn the_track_list_has_each_files_codec_and_bit_rate() {
    let dir = TempDir::new();
    dir.write("1.wav", &wav_bytes(1000));
    let mut conn = db::open_in_memory().unwrap();
    scan(&mut conn, dir.path(), ScanMode::Thorough, &mut |_| {}).unwrap();
    let track = &query::track_list(&conn).unwrap()[0];
    // 44.1 kHz 16-bit mono is 705.6 kbps.
    assert_eq!(
        (track.codec.as_str(), track.bitrate_kbps),
        ("wav", Some(706))
    );
}

#[test]
fn a_deleted_file_is_kept_as_missing_and_hidden_from_the_library() {
    let dir = TempDir::new();
    dir.touch("keep.mp3");
    dir.touch("gone.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    dir.remove("gone.mp3");

    let (report, _) = scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    assert_eq!((report.missing, report.unchanged), (1, 1), "{report:?}");
    assert_eq!(present_titles(&conn), ["keep"]);
    assert_eq!(missing_titles(&conn), ["gone"]);
    assert_eq!(query::stats(&conn).unwrap().tracks, 1);
    let album = query::albums(&conn).unwrap()[0].clone();
    assert_eq!(album.track_count, 1);
    assert_eq!(titles(&conn, album.id), ["keep"]);
    assert!(query::search(&conn, "gone", 10).unwrap().is_empty());
    assert!(query::search_ids(&conn, "gone").unwrap().is_empty());

    let (report, _) = scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    assert_eq!(report.missing, 0, "it was already missing");
    assert_eq!(missing_titles(&conn), ["gone"]);
}

#[test]
fn a_missing_file_that_returns_unchanged_is_restored_without_rereading_it() {
    let dir = TempDir::new();
    dir.touch("music/song.mp3");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    let before = query::track_list(&conn).unwrap()[0].clone();
    let played = SystemTime::now();
    query::record_play(&conn, before.id, played).unwrap();

    dir.rename("music/song.mp3", "away/song.mp3");
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    assert!(present_titles(&conn).is_empty());

    dir.rename("away/song.mp3", "music/song.mp3");
    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Thorough);
    assert_eq!((report.restored, reads), (1, 0), "{report:?}");
    let after = query::track_list(&conn).unwrap()[0].clone();
    assert_eq!(after.id, before.id, "the queue and history refer to the id");
    assert_eq!(after.added_ns, before.added_ns);
    assert_eq!(after.played_ns, Some(unix_ns(played)));
    assert!(missing_titles(&conn).is_empty());
}

#[test]
fn a_returning_file_forgotten_before_its_scan_restores_it_is_found_by_the_next_quick_scan() {
    let dir = TempDir::new();
    dir.touch("music/sub/song.mp3");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    dir.rename("music/sub/song.mp3", "away/song.mp3");
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    dir.rename("away/song.mp3", "music/sub/song.mp3");
    dir.age("music/sub");
    dir.age("music");

    let stored = Stored::read(&conn, &music).unwrap();
    let report = stored
        .scan(
            ScanMode::Thorough,
            |_: &Path| -> Result<TrackMeta> { unreachable!("an unchanged file isn't read") },
            &mut |_| {},
            &|| false,
            &mut |write| {
                crate::folders::forget_missing(&mut conn, None).unwrap();
                apply(&mut conn, write)
            },
        )
        .unwrap();
    assert_eq!(report.restored, 0, "{report:?}");
    assert!(present_titles(&conn).is_empty());

    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!((report.added, reads), (1, 1), "{report:?}");
    assert_eq!(present_titles(&conn), ["song"]);
}

#[test]
fn a_missing_file_that_returns_changed_is_reread() {
    let dir = TempDir::new();
    dir.touch("song.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    dir.remove("song.mp3");
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);

    dir.write("song.mp3", b"re-encoded");
    let (report, reads) = scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    assert_eq!((report.updated, reads), (1, 1), "{report:?}");
    assert_eq!(present_titles(&conn), ["song"]);
    assert!(missing_titles(&conn).is_empty());
}

#[test]
fn a_folder_that_looks_empty_keeps_its_tracks_until_they_return() {
    // An unmounted share leaves an empty mount point behind.
    let dir = TempDir::new();
    dir.touch("share/x/1.mp3");
    dir.touch("share/x/2.mp3");
    let share = dir.path().join("share");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &share, ScanMode::Thorough);

    dir.rename("share/x", "offline/x");
    let (report, _) = scan_counting(&mut conn, &share, ScanMode::Quick);
    assert_eq!((report.missing, report.files_found), (2, 0), "{report:?}");
    assert_eq!(missing_titles(&conn), ["1", "2"]);

    dir.rename("offline/x", "share/x");
    let (report, reads) = scan_counting(&mut conn, &share, ScanMode::Quick);
    assert_eq!((report.restored, reads), (2, 0), "{report:?}");
    assert_eq!(present_titles(&conn), ["1", "2"]);
}

/// A library at `music` of `1.mp3` and `sub/2.mp3`, scanned after its
/// directories settled, so the next quick scan may skip them.
fn settled_library() -> (TempDir, PathBuf, Connection) {
    let dir = TempDir::new();
    dir.touch("music/1.mp3");
    dir.touch("music/sub/2.mp3");
    dir.age("music");
    dir.age("music/sub");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Thorough);
    assert_eq!(report.added, 2);
    (dir, music, conn)
}

#[test]
fn a_quick_scan_skips_unchanged_directories() {
    let (_dir, music, mut conn) = settled_library();
    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(reads, 0);
    assert_eq!(report.dirs_skipped.len(), 2, "{report:?}");
    assert_eq!((report.unchanged, report.files_found), (2, 2), "{report:?}");
    assert_eq!(report.missing, 0);
    assert_eq!(present_titles(&conn), ["1", "2"]);
}

#[test]
fn a_quick_scan_finds_a_file_added_deep_inside_an_unchanged_directory() {
    let (dir, music, mut conn) = settled_library();
    dir.touch("music/sub/3.mp3");
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(
        (report.added, report.dirs_skipped.len()),
        (1, 1),
        "{report:?}"
    );
    assert_eq!(present_titles(&conn), ["1", "2", "3"]);
}

#[test]
fn a_quick_scan_marks_the_tracks_of_a_deleted_directory_missing() {
    let (dir, music, mut conn) = settled_library();
    dir.remove_dir("music/sub");
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.missing, 1, "{report:?}");
    assert_eq!(missing_titles(&conn), ["2"]);
}

#[test]
fn a_file_rewritten_in_place_is_missed_by_a_quick_scan_and_found_by_a_thorough_one() {
    let (dir, music, mut conn) = settled_library();
    dir.write("music/1.mp3", b"retagged");
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.updated, 0, "the directory's mtime didn't change");
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Thorough);
    assert_eq!(report.updated, 1, "{report:?}");
}

#[test]
fn a_quick_scan_rereads_tracks_read_by_an_older_reader_once() {
    let (_dir, music, mut conn) = settled_library();
    let before = query::track_list(&conn).unwrap();
    conn.execute(
        "UPDATE tracks SET reader_version = :reader_version WHERE title = '2'",
        named_params! { ":reader_version": READER_VERSION - 1 },
    )
    .unwrap();

    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(
        (reads, report.updated, report.unchanged),
        (1, 1, 1),
        "{report:?}"
    );
    assert_eq!(
        report.dirs_skipped.len(),
        1,
        "only `sub` holds a stale track"
    );
    assert_eq!(query::track_list(&conn).unwrap(), before);

    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!((reads, report.dirs_skipped.len()), (0, 2), "{report:?}");
}

#[test]
fn a_thorough_scan_rereads_a_track_read_by_an_older_reader() {
    let dir = TempDir::new();
    dir.touch("1.mp3");
    dir.touch("2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    conn.execute(
        "UPDATE tracks SET reader_version = :reader_version WHERE title = '1'",
        named_params! { ":reader_version": READER_VERSION - 1 },
    )
    .unwrap();

    let (report, reads) = scan_counting(&mut conn, dir.path(), ScanMode::Thorough);
    assert_eq!(
        (reads, report.updated, report.unchanged),
        (1, 1, 1),
        "{report:?}"
    );
}

#[test]
fn a_just_modified_directory_is_not_skipped_by_the_next_quick_scan() {
    let dir = TempDir::new();
    dir.touch("music/1.mp3");
    let now = SystemTime::now();
    dir.set_mtime("music", now - Duration::from_secs(1));
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.dirs_skipped.len(), 0, "{report:?}");
    assert_eq!(report.unchanged, 1);
}

// A network share whose clock is behind ours: by our clock everything
// changed an hour ago, but `sub` changed a second before the newest file.
#[test]
fn a_directory_changed_just_before_the_newest_change_seen_is_not_skipped() {
    let dir = TempDir::new();
    dir.touch("music/sub/1.mp3");
    let newest = SystemTime::now() - Duration::from_secs(3600);
    dir.set_mtime("music/sub/1.mp3", newest);
    dir.set_mtime("music/sub", newest - Duration::from_secs(1));
    dir.set_mtime("music", newest - Duration::from_secs(3600));
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.dirs_skipped.len(), 1, "only music: {report:?}");
    assert_eq!(report.unchanged, 1);
}

// A file dated in the future doesn't make every directory look settled.
#[test]
fn a_file_dated_in_the_future_does_not_settle_a_just_modified_directory() {
    let dir = TempDir::new();
    dir.touch("music/1.mp3");
    let now = SystemTime::now();
    dir.set_mtime("music/1.mp3", now + Duration::from_secs(3600));
    dir.set_mtime("music", now - Duration::from_secs(1));
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, &music, ScanMode::Thorough);
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.dirs_skipped.len(), 0, "{report:?}");
}

#[test]
fn a_file_whose_tags_failed_is_retried_by_a_quick_scan() {
    let dir = TempDir::new();
    dir.touch("music/bad.mp3");
    dir.touch("music/good.mp3");
    dir.age("music");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    let report = scan_with(&mut conn, &music, ScanMode::Thorough, |path: &Path| {
        if path.ends_with("bad.mp3") {
            return Err(CoreError::NotADirectory(path.to_path_buf()));
        }
        Ok(meta("A", "Album", 1))
    })
    .unwrap();
    assert_eq!(report.left_out.len(), 1, "{report:?}");

    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!((report.added, reads), (1, 1), "{report:?}");
}

#[test]
fn a_file_in_a_codec_that_cant_play_is_not_read_again_by_a_quick_scan() {
    let dir = TempDir::new();
    dir.write("music/opus.ogg", &ogg_opus());
    dir.age("music");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();
    let reads = AtomicUsize::new(0);
    let reader = |path: &Path| {
        reads.fetch_add(1, Ordering::Relaxed);
        read_track_meta(path)
    };
    let report = scan_with(&mut conn, &music, ScanMode::Thorough, reader).unwrap();
    assert_eq!(report.left_out.len(), 1, "{report:?}");

    let report = scan_with(&mut conn, &music, ScanMode::Quick, reader).unwrap();
    assert_eq!(
        (reads.into_inner(), report.dirs_skipped.len()),
        (1, 1),
        "{report:?}"
    );
}

#[test]
fn a_folder_pruned_and_added_back_is_read_again_by_a_quick_scan() {
    let (_dir, music, mut conn) = settled_library();
    prune(&mut conn, &[], Some(&[])).unwrap();
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.added, 2, "{report:?}");
}

#[test]
fn tags_are_read_one_file_at_a_time() {
    let dir = TempDir::new();
    for i in 0..8 {
        dir.touch(&format!("{i}.mp3"));
    }
    let mut conn = db::open_in_memory().unwrap();
    // One thread can't read two files at once.
    let readers = std::sync::Mutex::new(HashSet::new());
    let report = scan_with(&mut conn, dir.path(), ScanMode::Thorough, |_: &Path| {
        readers.lock().unwrap().insert(std::thread::current().id());
        Ok(meta("A", "Album", 1))
    })
    .unwrap();
    assert_eq!(report.added, 8);
    assert_eq!(readers.into_inner().unwrap().len(), 1);
}

#[test]
fn progress_counts_the_files_listed_then_the_tags_read_of_a_known_total() {
    let dir = TempDir::new();
    dir.touch("a/1.mp3");
    dir.touch("a/2.mp3");
    dir.touch("b/3.mp3");
    let mut conn = db::open_in_memory().unwrap();
    let mut seen = Vec::new();
    scan_using(
        &mut conn,
        dir.path(),
        ScanMode::Thorough,
        |_: &Path| Ok(meta("A", "Album", 1)),
        &mut |p| seen.push(p),
    )
    .unwrap();
    let listed: Vec<usize> = seen
        .iter()
        .filter_map(|p| match p {
            ScanProgress::Listing { files, .. } => Some(*files),
            ScanProgress::Reading { .. } => None,
        })
        .collect();
    assert!(listed.is_sorted(), "{listed:?}");
    assert_eq!(listed.last(), Some(&3));
    let read: Vec<ScanProgress> = seen
        .iter()
        .copied()
        .filter(|p| matches!(p, ScanProgress::Reading { .. }))
        .collect();
    assert_eq!(
        read,
        (0..=3)
            .map(|done| ScanProgress::Reading { done, total: 3 })
            .collect::<Vec<_>>()
    );
    assert!(
        matches!(seen.last(), Some(ScanProgress::Reading { .. })),
        "listing comes first"
    );

    let mut seen = Vec::new();
    scan_using(
        &mut conn,
        dir.path(),
        ScanMode::Thorough,
        |_: &Path| Ok(meta("A", "Album", 1)),
        &mut |p| seen.push(p),
    )
    .unwrap();
    assert!(
        !seen
            .iter()
            .any(|p| matches!(p, ScanProgress::Reading { .. })),
        "nothing to read: {seen:?}"
    );
}

#[test]
fn a_quick_scan_counts_the_unchanged_directories_it_skips() {
    let dir = TempDir::new();
    dir.touch("a/1.mp3");
    dir.touch("b/2.mp3");
    for rel in ["a", "b", ""] {
        dir.age(rel);
    }
    let mut conn = db::open_in_memory().unwrap();
    scan_counting(&mut conn, dir.path(), ScanMode::Thorough);

    let mut seen = Vec::new();
    scan_using(
        &mut conn,
        dir.path(),
        ScanMode::Quick,
        |_: &Path| -> Result<TrackMeta> { unreachable!("nothing changed") },
        &mut |p| seen.push(p),
    )
    .unwrap();
    assert_eq!(
        seen,
        (1..=3)
            .map(|dirs| ScanProgress::Listing { dirs, files: 0 })
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_interrupted_scan_resumes_from_the_directories_it_had_not_finished() {
    // Each directory fills a fifth of a batch, so the first batch to commit
    // finishes five of the six, whatever order they're read in.
    let per_dir = BATCH_SIZE / 5;
    let dir = TempDir::new();
    for d in 0..6 {
        for f in 0..per_dir {
            dir.touch(&format!("music/{d}/{f}.mp3"));
        }
        dir.age(&format!("music/{d}"));
    }
    dir.age("music");
    let music = dir.path().join("music");
    let mut conn = db::open_in_memory().unwrap();

    // Stops the scan as the app quitting would, just after the first batch.
    let stopped = std::panic::catch_unwind(AssertUnwindSafe(|| {
        scan_using(
            &mut conn,
            &music,
            ScanMode::Quick,
            |_: &Path| Ok(meta("A", "Album", 1)),
            &mut |p| {
                if p == (ScanProgress::Reading {
                    done: BATCH_SIZE + 1,
                    total: 6 * per_dir,
                }) {
                    panic!("stopped");
                }
            },
        )
    }));
    assert!(stopped.is_err());
    assert_eq!(present_titles(&conn).len(), BATCH_SIZE);

    let (report, reads) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(reads, per_dir, "only the unfinished directory is read");
    assert_eq!(report.added, per_dir);
    assert_eq!(
        report.dirs_skipped.len(),
        6,
        "the root and five finished: {report:?}"
    );
    assert_eq!(report.missing, 0);
    assert_eq!(present_titles(&conn).len(), 6 * per_dir);
}

#[test]
fn a_subdirectory_gone_from_a_directory_whose_mtime_is_unchanged_is_marked_missing() {
    let (dir, music, mut conn) = settled_library();
    let mtime = dir.mtime("music");
    dir.remove_dir("music/sub");
    dir.set_mtime("music", mtime);
    let (report, _) = scan_counting(&mut conn, &music, ScanMode::Quick);
    assert_eq!(report.dirs_skipped.len(), 1, "{report:?}");
    assert_eq!(missing_titles(&conn), ["2"]);
}

#[test]
fn an_interrupted_scan_leaves_its_albums_up_to_date() {
    let dir = TempDir::new();
    for f in 0..=BATCH_SIZE {
        dir.touch(&format!("{f}.mp3"));
    }
    let mut conn = db::open_in_memory().unwrap();
    let stopped = std::panic::catch_unwind(AssertUnwindSafe(|| {
        scan_using(
            &mut conn,
            dir.path(),
            ScanMode::Thorough,
            |_: &Path| Ok(with_year(meta("A", "Album", 1), Some(1999))),
            &mut |p| {
                if matches!(p, ScanProgress::Reading { done, .. } if done == BATCH_SIZE + 1) {
                    panic!("stopped");
                }
            },
        )
    }));
    assert!(stopped.is_err());
    assert_eq!(query::albums(&conn).unwrap()[0].year_max, Some(1999));
}

fn titled(path: &Path) -> Result<TrackMeta> {
    let mut m = meta("A", "Album", 1);
    m.title = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    Ok(m)
}

fn stored_dir_rows(conn: &Connection) -> Vec<(String, i64)> {
    conn.prepare("SELECT path, mtime_ns FROM dirs ORDER BY path")
        .unwrap()
        .query_map([], |r| Ok((r.get("path")?, r.get("mtime_ns")?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_scan_stopped_while_listing_changes_nothing_and_marks_nothing_missing() {
    let dir = TempDir::new();
    dir.touch("a/1.mp3");
    dir.touch("b/2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    scan_with(&mut conn, dir.path(), ScanMode::Thorough, titled).unwrap();
    let (tracks, dirs) = (query::track_list(&conn).unwrap(), stored_dir_rows(&conn));
    dir.remove("b/2.mp3");
    dir.touch("c/3.mp3");

    let report = scan_until(
        &mut conn,
        dir.path(),
        ScanMode::Thorough,
        titled,
        &mut |_| {},
        &|| true,
    )
    .unwrap();
    assert!(report.stopped && !report.listed, "{report:?}");
    assert_eq!(query::track_list(&conn).unwrap(), tracks);
    assert!(missing_titles(&conn).is_empty());
    assert_eq!(stored_dir_rows(&conn), dirs);
}

#[test]
fn a_scan_stops_partway_through_listing_a_directory() {
    let dir = TempDir::new();
    for n in 0..3 {
        dir.touch(&format!("{n}.mp3"));
    }
    let mut conn = db::open_in_memory().unwrap();
    // Once for the directory, once for its first entry.
    let asked = AtomicUsize::new(0);
    let report = scan_until(
        &mut conn,
        dir.path(),
        ScanMode::Thorough,
        titled,
        &mut |_| {},
        &|| asked.fetch_add(1, Ordering::Relaxed) >= 2,
    )
    .unwrap();
    assert!(report.stopped && !report.listed, "{report:?}");
    assert_eq!(report.added, 0, "{report:?}");
}

#[test]
fn a_scan_stopped_while_reading_has_listed_everything() {
    let dir = TempDir::new();
    dir.touch("a/1.mp3");
    dir.touch("a/2.mp3");
    let mut conn = db::open_in_memory().unwrap();
    // Asked once per directory and once per entry in it while listing (5
    // times), then once per file read.
    let asked = AtomicUsize::new(0);
    let report = scan_until(
        &mut conn,
        dir.path(),
        ScanMode::Thorough,
        titled,
        &mut |_| {},
        &|| asked.fetch_add(1, Ordering::Relaxed) >= 5,
    )
    .unwrap();
    assert!(report.stopped && report.listed, "{report:?}");
    assert_eq!(report.added, 1, "{report:?}");

    let report = scan_with(&mut conn, dir.path(), ScanMode::Thorough, titled).unwrap();
    assert!(!report.stopped && report.listed, "{report:?}");
}

#[test]
fn a_scan_read_on_one_connection_and_saved_on_another_saves_as_one_in_place() {
    let dir = TempDir::new();
    for rel in ["music/a/1.wav", "music/a/2.wav", "music/b/3.wav"] {
        dir.write(rel, &wav_bytes(4410));
    }
    let music = dir.path().join("music");
    let path = dir.path().join("library.sqlite3");
    let mut writer = db::open(&path).unwrap();
    let reader = db::open_read_only(&path).unwrap();
    let mut in_place = db::open_in_memory().unwrap();
    for mode in [ScanMode::Thorough, ScanMode::Quick] {
        let report = scan_to(
            &reader,
            &music,
            mode,
            &mut |_| {},
            &|| false,
            &mut |write| apply(&mut writer, write),
        )
        .unwrap();
        let expected = scan(&mut in_place, &music, mode, &mut |_| {}).unwrap();
        assert_eq!(
            (report.added, report.unchanged),
            (expected.added, expected.unchanged),
            "{mode:?}"
        );
        assert_eq!(present_titles(&reader), present_titles(&in_place));
        assert_eq!(stored_dir_rows(&reader), stored_dir_rows(&in_place));
    }
}

#[test]
fn a_scan_write_keeps_only_what_is_under_the_roots_it_is_given() {
    let dir = TempDir::new();
    for rel in ["music/a/1.wav", "music/b/2.wav"] {
        dir.write(rel, &wav_bytes(4410));
    }
    let music = std::fs::canonicalize(dir.path().join("music")).unwrap();
    let mut conn = db::open_in_memory().unwrap();
    let scan_within = |conn: &mut Connection, roots: &[PathBuf]| {
        let stored = Stored::read(conn, &music).unwrap();
        let mut writes = Vec::new();
        stored
            .scan(
                ScanMode::Thorough,
                read_track_meta,
                &mut |_| {},
                &|| false,
                &mut |mut write| {
                    write.retain_within(roots);
                    writes.push(write);
                    Ok(ScanApplied::default())
                },
            )
            .unwrap();
        for write in writes {
            apply(conn, write).unwrap();
        }
    };
    scan_within(&mut conn, &[]);
    assert!(present_titles(&conn).is_empty());
    assert!(stored_dir_rows(&conn).is_empty());

    scan_within(&mut conn, &[music.join("a")]);
    let paths: Vec<PathBuf> = query::track_list(&conn)
        .unwrap()
        .into_iter()
        .map(|t| t.path)
        .collect();
    assert_eq!(paths, [music.join("a/1.wav")]);
    assert!(
        stored_dir_rows(&conn)
            .iter()
            .all(|(dir, _)| Path::new(dir).starts_with(music.join("a"))),
        "{:?}",
        stored_dir_rows(&conn)
    );
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(48))]

    /// Wherever a rescan stops, listing or reading, a quick scan after it
    /// leaves the library as a rescan that ran to the end.
    #[test]
    fn a_stopped_rescan_and_a_quick_one_after_it_end_as_one_full_rescan(
        before in proptest::collection::btree_set((0..4u8, 0..5u8), 0..12),
        after in proptest::collection::btree_set((0..4u8, 0..5u8), 0..12),
        stop_after in 0..30usize,
    ) {
        let rescanned = |stop_after: Option<usize>| {
            let dir = TempDir::new();
            let name = |(d, f): &(u8, u8)| format!("d{d}/{f}.mp3");
            before.iter().for_each(|file| { dir.touch(&name(file)); });
            let mut conn = db::open_in_memory().unwrap();
            scan_with(&mut conn, dir.path(), ScanMode::Thorough, titled).unwrap();
            before.difference(&after).for_each(|file| dir.remove(&name(file)));
            after.difference(&before).for_each(|file| { dir.touch(&name(file)); });
            match stop_after {
                Some(stop_after) => {
                    let asked = AtomicUsize::new(0);
                    let stop = || asked.fetch_add(1, Ordering::Relaxed) >= stop_after;
                    scan_until(&mut conn, dir.path(), ScanMode::Thorough, titled, &mut |_| {}, &stop)
                        .unwrap();
                    scan_with(&mut conn, dir.path(), ScanMode::Quick, titled).unwrap();
                }
                None => {
                    scan_with(&mut conn, dir.path(), ScanMode::Thorough, titled).unwrap();
                }
            }
            (present_titles(&conn), missing_titles(&conn))
        };
        proptest::prop_assert_eq!(rescanned(Some(stop_after)), rescanned(None));
    }
}

fn new_track(path: &str, album: &str) -> NewTrack {
    NewTrack {
        path: path.to_owned(),
        modified: None,
        size: 0,
        added: None,
        meta: meta("A", album, 1),
    }
}

#[test]
fn new_tracks_add_new_paths_and_update_the_stored_ones() {
    let mut conn = db::open_in_memory().unwrap();
    let tracks = |album| ScanWrite::new_tracks([new_track("x/1.flac", album)]);
    let added = apply(&mut conn, tracks("Old")).unwrap();
    let updated = apply(&mut conn, tracks("New")).unwrap();
    assert_eq!((added.added, added.updated), (1, 0));
    assert_eq!((updated.added, updated.updated), (0, 1));
    let albums: Vec<_> = query::albums(&conn)
        .unwrap()
        .into_iter()
        .map(|album| album.title)
        .collect();
    assert_eq!(albums, ["New"]);
}
