use super::*;
use crate::test_util::{
    TempDir, flac_with_comments, id3_frame, id3_tag, m4a_with_tags, mp3, ogg_opus, wav_bytes,
};

fn entry(tag: &str, key: &str, value: &str) -> TagEntry {
    TagEntry {
        tag: tag.to_owned(),
        key: key.to_owned(),
        value: Some(value.to_owned()),
        bytes: None,
    }
}

#[test]
fn a_flacs_comments_are_stored_whole_including_keys_lofty_has_no_name_for() {
    let dir = TempDir::new();
    let lyrics = "la ".repeat(100_000);
    let path = dir.write(
        "1.flac",
        &flac_with_comments(
            "enc",
            &[
                ("TITLE", "Song"),
                ("ARTIST", "A"),
                ("ARTIST", "B"),
                ("DISCOGS_RELEASE_ID", "42"),
                ("LYRICS", &lyrics),
            ],
        ),
    );

    let meta = read_track_meta(&path).unwrap();
    assert_eq!(meta.title.as_deref(), Some("Song"));
    let name = "Vorbis comments";
    assert_eq!(
        meta.details.tags,
        [
            entry(name, "Vendor", "enc"),
            entry(name, "TITLE", "Song"),
            entry(name, "ARTIST", "A"),
            entry(name, "ARTIST", "B"),
            entry(name, "DISCOGS_RELEASE_ID", "42"),
            entry(name, "LYRICS", &lyrics),
        ]
    );
    assert_eq!(meta.details.file_type, "Flac");
    assert_eq!(
        (
            meta.details.properties.sample_rate,
            meta.details.properties.channels,
            meta.details.properties.bit_depth,
        ),
        (Some(44_100), Some(2), Some(16))
    );
}

#[test]
fn an_mp3s_id3v2_frames_are_stored_with_custom_ones() {
    let dir = TempDir::new();
    let frames = [
        id3_frame(4, b"TIT2", 0, b"\x03Song\0"),
        id3_frame(4, b"TXXX", 0, b"\x03MY OWN KEY\0mine"),
    ];
    let path = dir.write("1.mp3", &mp3(id3_tag(4, 0, &frames, 0)));

    let meta = read_track_meta(&path).unwrap();
    assert_eq!(meta.title.as_deref(), Some("Song"));
    assert_eq!(
        meta.details.tags,
        [
            entry("ID3v2.4", "TIT2", "Song"),
            entry("ID3v2.4", "TXXX:MY OWN KEY", "mine"),
        ]
    );
    assert_eq!(meta.details.properties.duration_ms, meta.duration_ms);
}

#[test]
fn a_file_without_tags_has_its_properties_and_no_entries() {
    let dir = TempDir::new();
    let path = dir.write("1.wav", &wav_bytes(44_100));

    let details = read_track_meta(&path).unwrap().details;
    assert!(details.tags.is_empty() && details.pictures.is_empty());
    assert_eq!(details.file_type, "Wav");
    assert_eq!(details.properties.duration_ms, 1000);
    assert_eq!(details.properties.channels, Some(1));
}

#[test]
fn an_m4as_atoms_are_stored_with_freeform_ones() {
    let dir = TempDir::new();
    let path = dir.write(
        "1.m4a",
        &m4a_with_tags(&[(b"\xA9nam", "Song")], &[("MOOD", "calm")]),
    );

    let meta = read_track_meta(&path).unwrap();
    assert_eq!(meta.title.as_deref(), Some("Song"));
    assert_eq!(
        meta.details.tags,
        [
            entry("MP4", "©nam", "Song"),
            entry("MP4", "----:com.apple.iTunes:MOOD", "calm"),
        ]
    );
    assert_eq!(meta.details.file_type, "Mp4");
}

#[test]
fn id3v2_3_frames_are_named_as_lofty_upgrades_them() {
    let dir = TempDir::new();
    let frames = [id3_frame(3, b"TYER", 0, b"\x001999\0")];
    let path = dir.write("1.mp3", &mp3(id3_tag(3, 0, &frames, 0)));

    let tags = read_track_meta(&path).unwrap().details.tags;
    assert_eq!(tags, [entry("ID3v2.3", "TDRC", "1999")]);
}

#[test]
fn the_values_after_the_first_are_read_from_each_format() {
    let dir = TempDir::new();
    let flac = flac_with_comments(
        "enc",
        &[
            ("ARTIST", "A"),
            ("ARTIST", "B"),
            ("ARTIST", " "),
            ("ARTIST", "C"),
            ("ALBUMARTIST", "D"),
            ("ALBUMARTIST", "E"),
            ("GENRE", "Rock"),
            ("GENRE", "Jazz"),
        ],
    );
    let id3 = mp3(id3_tag(
        4,
        0,
        &[
            id3_frame(4, b"TPE1", 0, b"\x03A\0B\0 \0C"),
            id3_frame(4, b"TPE2", 0, b"\x03D\0E"),
            id3_frame(4, b"TCON", 0, b"\x03Rock\0Jazz"),
        ],
        0,
    ));
    for (name, bytes) in [("1.flac", flac), ("1.mp3", id3)] {
        let meta = read_track_meta(&dir.write(name, &bytes)).unwrap();
        assert_eq!(
            (meta.artist, meta.album_artist, meta.genre),
            (Some("A".into()), Some("D".into()), Some("Rock".into())),
            "{name}"
        );
        assert_eq!(
            meta.more,
            MoreValues {
                artists: Some("B; C".into()),
                album_artists: Some("E".into()),
                genres: Some("Jazz".into()),
            },
            "{name}"
        );
    }
    let single = flac_with_comments("enc", &[("ARTIST", "A"), ("GENRE", "Rock; Jazz")]);
    let meta = read_track_meta(&dir.write("2.flac", &single)).unwrap();
    assert_eq!(meta.genre.as_deref(), Some("Rock; Jazz"));
    assert_eq!(meta.more, MoreValues::default());
}

/// Lofty 0.26 rejects these frames as too short for their kind.
#[test]
fn a_frame_lofty_cannot_read_even_after_a_repair_is_skipped_and_the_rest_is_read() {
    let dir = TempDir::new();
    let cases = [
        ("a POPM without its play count", &b"POPM"[..], &b"\0\0"[..]),
        ("an empty IPLS", b"IPLS", b"\x01"),
    ];
    for (case, id, body) in cases {
        let frames = [
            id3_frame(3, b"TIT2", 0, b"\x00Booyah"),
            id3_frame(3, id.try_into().unwrap(), 0, body),
            // Only a repair reads its year.
            id3_frame(3, b"TYER", 0, b"\x002016\x002016\x00"),
            id3_frame(3, b"TPE1", 0, b"\x00Showtek"),
        ];
        let path = dir.write("1.mp3", &mp3(id3_tag(3, 0, &frames, 16)));

        let meta = read_track_meta(&path).unwrap_or_else(|err| panic!("{case}: {err}"));
        assert_eq!(meta.title.as_deref(), Some("Booyah"), "{case}");
        assert_eq!(meta.artist.as_deref(), Some("Showtek"), "{case}");
        assert_eq!(meta.year, Some(2016), "{case}");
    }
}

#[test]
fn an_ogg_opus_file_reads_as_opus() {
    let dir = TempDir::new();
    let path = dir.write("a.ogg", &ogg_opus());
    assert_eq!(read_track_meta(&path).unwrap().codec, "opus");
}

#[test]
fn replaygain_is_read_from_each_formats_own_keys() {
    let dir = TempDir::new();
    let flac = dir.write(
        "1.flac",
        &flac_with_comments(
            "enc",
            &[
                ("replaygain_track_gain", "-6.20 dB"),
                ("REPLAYGAIN_TRACK_PEAK", "0.988525"),
                ("R128_ALBUM_GAIN", "-512"),
            ],
        ),
    );
    let frames = [
        id3_frame(4, b"TXXX", 0, b"\x03REPLAYGAIN_TRACK_GAIN\0+1.5 dB"),
        id3_frame(4, b"TXXX", 0, b"\x03REPLAYGAIN_ALBUM_PEAK\0"),
    ];
    let mp3_path = dir.write("1.mp3", &mp3(id3_tag(4, 0, &frames, 0)));
    let m4a = dir.write(
        "1.m4a",
        &m4a_with_tags(
            &[],
            &[
                ("replaygain_album_gain", "-3 dB"),
                ("replaygain_album_peak", "1.1"),
            ],
        ),
    );
    let untagged = dir.write("1.wav", &wav_bytes(44_100));

    let gains = |path| read_track_meta(path).unwrap().replaygain;
    assert_eq!(
        gains(&flac),
        Gains {
            track_gain: Some(-6.2),
            track_peak: Some(0.988_525),
            album_gain: Some(3.0),
            album_peak: None,
        }
    );
    assert_eq!(
        gains(&mp3_path),
        Gains {
            track_gain: Some(1.5),
            ..Gains::default()
        }
    );
    assert_eq!(
        gains(&m4a),
        Gains {
            album_gain: Some(-3.0),
            album_peak: Some(1.1),
            ..Gains::default()
        }
    );
    assert_eq!(gains(&untagged), Gains::default());
}
