use lune_core::{AudioProperties, PictureInfo, TrackDetails};

use super::*;

fn track(details: Option<TrackDetails>) -> CoreProperties {
    CoreProperties {
        id: 1,
        path: "/music/a.flac".to_owned(),
        size: 4_213_334,
        modified_ns: Some(2_000_000),
        added_ns: Some(1_000_000),
        played_ns: None,
        missing_ns: None,
        codec: "flac".to_owned(),
        duration_ms: 61_000,
        sample_rate: Some(44_100),
        bitrate_kbps: Some(900),
        details,
    }
}

fn shown(rows: &[Row]) -> Vec<(&str, &str, &str)> {
    rows.iter()
        .map(|r| (r.section.as_str(), r.name.as_str(), r.value.as_str()))
        .collect()
}

#[test]
fn a_track_shows_its_file_audio_tags_and_pictures_in_that_order() {
    let details = TrackDetails {
        file_type: "Flac".to_owned(),
        properties: AudioProperties {
            duration_ms: 61_000,
            overall_bitrate_kbps: Some(910),
            sample_rate: Some(48_000),
            bit_depth: Some(24),
            channels: Some(2),
            ..AudioProperties::default()
        },
        tags: vec![
            TagEntry {
                tag: "Vorbis comments".to_owned(),
                key: "TITLE".to_owned(),
                value: Some("Song".to_owned()),
                bytes: None,
            },
            TagEntry {
                tag: "ID3v2.4".to_owned(),
                key: "PRIV:x".to_owned(),
                value: None,
                bytes: Some(2048),
            },
            TagEntry {
                tag: "ID3v2.4".to_owned(),
                key: "CHAP".to_owned(),
                value: None,
                bytes: None,
            },
        ],
        pictures: vec![PictureInfo {
            kind: "Front Cover".to_owned(),
            mime: Some("image/jpeg".to_owned()),
            description: None,
            width: Some(600),
            height: Some(600),
            bytes: 81_234,
        }],
    };

    let rows = rows(&track(Some(details)));
    assert_eq!(
        shown(&rows),
        [
            ("File", "Location", "/music/a.flac"),
            ("File", "Size", "4.2 MB"),
            ("File", "Modified", ""),
            ("File", "Added", ""),
            ("File", "Last Played", "Never"),
            ("Audio", "Format", "FLAC"),
            ("Audio", "Duration", "1:01"),
            ("Audio", "Sample Rate", "48 kHz"),
            ("Audio", "Bit Depth", "24-bit"),
            ("Audio", "Channels", "2 (stereo)"),
            ("Audio", "Bit Rate", "900 kbps"),
            ("Audio", "Overall Bit Rate", "910 kbps"),
            ("Vorbis comments", "TITLE", "Song"),
            ("ID3v2.4", "PRIV:x", "Binary data, 2.0 KB"),
            ("ID3v2.4", "CHAP", ""),
            ("Pictures", "Front Cover", "image/jpeg, 600 × 600, 81.2 KB"),
        ]
    );
    let dates: Vec<Option<f64>> = rows.iter().map(|r| r.date_ms).collect();
    assert_eq!(&dates[2..5], [Some(2.0), Some(1.0), None]);
}

#[test]
fn a_track_not_read_since_the_upgrade_says_when_its_tags_come() {
    let mut properties = track(None);
    properties.missing_ns = Some(3_000_000);

    let rows = rows(&properties);
    let shown = shown(&rows);
    assert!(shown.contains(&("File", "Unavailable Since", "")));
    assert!(
        shown.contains(&("Audio", "Sample Rate", "44.1 kHz")),
        "from the track's columns"
    );
    assert_eq!(
        shown.last(),
        Some(&("Tags", "", "Read at the next library scan"))
    );
}

#[test]
fn a_track_without_tags_says_so() {
    let rows = rows(&track(Some(TrackDetails::default())));
    assert_eq!(shown(&rows).last(), Some(&("Tags", "", "None")));
}

#[test]
fn a_track_is_shown_by_its_file_name_with_its_json() {
    let shown = Shown::of(&Ok(Some(track(None))));
    assert_eq!(
        (shown.title.as_str(), shown.message.as_str()),
        ("a.flac", "")
    );
    assert!(!shown.rows.is_empty());
    assert!(
        shown.json.contains(r#""path": "/music/a.flac""#),
        "{}",
        shown.json
    );
    assert_eq!(shown.file.as_deref(), Some(Path::new("/music/a.flac")));
}

#[test]
fn an_unavailable_track_has_no_file_to_show_in_its_folder() {
    let missing = CoreProperties {
        missing_ns: Some(3_000_000),
        ..track(None)
    };
    let shown = Shown::of(&Ok(Some(missing)));
    assert!(!shown.rows.is_empty());
    assert_eq!(shown.file, None);
}

#[test]
fn a_gone_or_unreadable_track_says_which_and_shows_nothing_else() {
    let gone = Shown::of(&Ok(None));
    let unreadable = Shown::of(&Err(lune_core::CoreError::NoHomeDir));
    assert_eq!(gone, Shown::message(GONE));
    assert_eq!(unreadable, Shown::message(UNREADABLE));
    assert!(gone.rows.is_empty() && gone.json.is_empty() && gone.file.is_none());
}

#[test]
fn ctrl_i_shows_the_pane_selected_in_last() {
    // (view, queue) as (first selected track, selected at) → the track
    // shown. A selected-at of 0 is a pane with nothing selected (or hidden);
    // a track of `None` is no longer in the library.
    let cases = [
        (((Some(1), 5), (Some(2), 3)), Some(Some(1))),
        (((Some(1), 3), (Some(2), 5)), Some(Some(2))),
        (((None, 0), (Some(2), 3)), Some(Some(2))),
        (((Some(1), 3), (None, 0)), Some(Some(1))),
        (((None, 0), (None, 0)), None),
        (((Some(0), 5), (Some(2), 3)), Some(Some(0))),
        (((Some(1), 3), (None, 5)), Some(None)),
        (((None, 5), (Some(2), 3)), Some(None)),
        (((None, 5), (None, 0)), Some(None)),
        (((Some(1), 0), (Some(2), 0)), None),
    ];
    let selected = |(track_id, selected_at)| Selected {
        track_id,
        selected_at,
    };
    for ((view, queue), shown) in cases {
        assert_eq!(
            selected_last([selected(view), selected(queue)]).map(|s| s.track_id),
            shown,
            "view {view:?}, queue {queue:?}"
        );
    }
}
