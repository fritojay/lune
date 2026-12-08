use super::*;
use crate::error::causes;
use crate::tags::{parse_options, read_cover, read_track_meta};
use crate::test_util::{TempDir, id3_frame as frame, id3_tag as tag, mp3, mp3_audio as audio};
use proptest::prelude::*;

const COVER: &[u8] = b"not really a jpeg";
const UTF16_WITH_BOM: u8 = 1;
const UTF16_BE: u8 = 2;

/// A UTF-16 text frame body; `stray` adds the extra null some taggers write
/// after the terminator, which lofty reads past.
fn utf16(encoding: u8, text: &str, stray: bool) -> Vec<u8> {
    let mut body = vec![encoding];
    if encoding == UTF16_WITH_BOM {
        body.extend([0xFE, 0xFF]);
    }
    body.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    body.extend([0, 0]);
    if stray {
        body.push(0);
    }
    body
}

fn picture_frame(major: u8) -> Vec<u8> {
    let body = [&[0][..], b"image/jpeg\0", &[3, 0], COVER].concat();
    frame(major, b"APIC", 0, &body)
}

/// Shaped like the files in lune-871: every UTF-16 frame has the stray null.
fn odd_length_tag(major: u8, flags: u8) -> Vec<u8> {
    let frames = [
        frame(
            major,
            b"TIT2",
            0,
            &utf16(UTF16_WITH_BOM, "VIPs (Demo)", true),
        ),
        frame(
            major,
            b"TPE1",
            0,
            &utf16(UTF16_WITH_BOM, "MUST DIE! & Skrillex", true),
        ),
        frame(
            major,
            b"TALB",
            0,
            &utf16(UTF16_WITH_BOM, "Unreleased", true),
        ),
        frame(major, b"TRCK", 0, b"\x0032/37\0"),
        picture_frame(major),
    ];
    tag(major, flags, &frames, 64)
}

#[test]
fn a_file_with_odd_length_utf16_text_frames_is_read_with_its_tags_and_cover() {
    let dir = TempDir::new();
    for major in [3, 4] {
        let path = dir.write(&format!("v2.{major}.mp3"), &mp3(odd_length_tag(major, 0)));

        let meta = read_track_meta(&path).unwrap();
        assert_eq!(meta.title.as_deref(), Some("VIPs (Demo)"), "ID3v2.{major}");
        assert_eq!(meta.artist.as_deref(), Some("MUST DIE! & Skrillex"));
        assert_eq!(meta.album.as_deref(), Some("Unreleased"));
        assert_eq!(meta.track_no, Some(32));
        assert_eq!(meta.codec, "mp3");
        assert!(meta.duration_ms > 0);
        assert!(meta.art.is_some());
        assert_eq!(read_cover(&path).unwrap().as_deref(), Some(COVER));
        let tags = &meta.details.tags;
        let title = tags.iter().find(|e| e.key == "TIT2").unwrap();
        assert_eq!(title.value.as_deref(), Some("VIPs (Demo)"));
        assert_eq!(title.tag, format!("ID3v2.{major}"));
        assert_eq!(meta.details.pictures.len(), 1);
    }
}

/// A TFLT that lofty rejects and a repair drops: a UTF-8 encoding byte before
/// UTF-16 junk.
const UNREADABLE_TFLT: &[u8] = b"\x03\xff\xfePM/G";
const UNREADABLE_TFLT_CAUSE: &str = "failed to parse frame 'TFLT'";

fn unreadable_tag(major: u8, flags: u8) -> Vec<u8> {
    let frames = [
        frame(major, b"TIT2", 0, b"\x00Photon"),
        frame(major, b"TFLT", 0, UNREADABLE_TFLT),
        picture_frame(major),
    ];
    tag(major, flags, &frames, 16)
}

#[test]
fn a_tag_that_cannot_be_repaired_fails_with_its_cause_shown_once() {
    let dir = TempDir::new();
    let unrepairable = [UNSYNCHRONISATION, FOOTER];
    for flags in unrepairable {
        let file = mp3(unreadable_tag(3, flags));
        assert_eq!(repair(&file), None, "flags {flags:#x}");

        let path = dir.write("unrepairable.mp3", &file);
        let err = read_track_meta(&path).unwrap_err();
        let mut chain = err.to_string();
        let mut source = std::error::Error::source(&err);
        while let Some(cause) = source {
            chain.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        assert_eq!(
            chain.matches(UNREADABLE_TFLT_CAUSE).count(),
            1,
            "flags {flags:#x}: {chain}"
        );
        let cause = err.file_cause();
        assert!(
            cause.contains(UNREADABLE_TFLT_CAUSE) && !cause.contains("unrepairable"),
            "flags {flags:#x}: {cause}"
        );
    }
}

#[test]
fn a_tag_the_repair_cannot_fully_fix_fails_with_what_is_left() {
    let frames = [
        frame(3, b"TFLT", 0, UNREADABLE_TFLT),
        frame(3, b"COMM", 0, b"\x09eng\x00left unreadable"),
    ];
    let file = mp3(tag(3, 0, &frames, 8));
    assert!(repair(&file).is_some());

    let dir = TempDir::new();
    let cause = read_track_meta(&dir.write("partly.mp3", &file))
        .unwrap_err()
        .file_cause();
    assert!(
        cause.contains("'COMM'") && !cause.contains(UNREADABLE_TFLT_CAUSE),
        "{cause}"
    );
}

/// Shaped like the files in lune-mk1: each has one frame lofty can't read,
/// and lofty rejects the whole tag over it.
#[test]
fn frames_lofty_cannot_read_are_rewritten_or_dropped_and_the_rest_of_the_tag_is_read() {
    let two_years = [
        &[UTF16_WITH_BOM, 0xFF, 0xFE][..],
        &utf16le("2013\u{0}2014\u{0}"),
    ]
    .concat();
    let cases = [
        (
            "a UTF-8 encoding byte before UTF-16 junk",
            frame(3, b"TFLT", 0, UNREADABLE_TFLT),
            None,
            None,
        ),
        (
            "an ID3v2.3 TYER with two values",
            frame(3, b"TYER", 0, b"\x002013\x002013\x00"),
            Some(2013),
            Some(("TDRC", "2013")),
        ),
        (
            "a UTF-16 TYER with two values",
            frame(3, b"TYER", 0, &two_years),
            Some(2013),
            Some(("TDRC", "2013")),
        ),
        (
            "a WFED written as a text frame",
            frame(3, b"WFED", 0, b"\x00URBANMUSiCDAiLY.NET"),
            None,
            Some(("WFED", "URBANMUSiCDAiLY.NET")),
        ),
        (
            "an ID3v2.4 TDRC with a value that isn't a date",
            frame(4, b"TDRC", 0, b"\x00soon"),
            None,
            None,
        ),
    ];
    let dir = TempDir::new();
    for (case, bad, year, entry) in cases {
        let major = if bad.starts_with(b"TDRC") { 4 } else { 3 };
        let frames = [
            frame(major, b"TIT2", 0, b"\x00Photon"),
            bad,
            frame(major, b"TPE1", 0, b"\x00BLOQSHOT"),
            picture_frame(major),
        ];
        let path = dir.write("track.mp3", &mp3(tag(major, 0, &frames, 16)));

        let meta = read_track_meta(&path).unwrap_or_else(|err| panic!("{case}: {err}"));
        assert_eq!(meta.title.as_deref(), Some("Photon"), "{case}");
        assert_eq!(meta.artist.as_deref(), Some("BLOQSHOT"), "{case}");
        assert_eq!(meta.year, year, "{case}");
        assert_eq!(read_cover(&path).unwrap().as_deref(), Some(COVER), "{case}");
        let entries: Vec<_> = meta
            .details
            .tags
            .iter()
            .filter(|e| !["TIT2", "TPE1", "APIC"].contains(&e.key.as_str()))
            .map(|e| (e.key.as_str(), e.value.as_deref().unwrap_or_default()))
            .collect();
        assert_eq!(entries, Vec::from_iter(entry), "{case}");
    }
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn frames_lofty_reads_or_that_have_format_flags_are_left_alone() {
    let not_repaired = [
        (
            3,
            frame(3, b"TIT2", 0x80, &utf16(UTF16_WITH_BOM, "compressed", true)),
        ),
        (
            4,
            frame(
                4,
                b"TIT2",
                0x02,
                &utf16(UTF16_WITH_BOM, "unsynchronised", true),
            ),
        ),
        (3, frame(3, b"TFLT", 0x80, UNREADABLE_TFLT)),
        (
            3,
            frame(
                3,
                b"COMM",
                0,
                &utf16(UTF16_WITH_BOM, "not a text frame", true),
            ),
        ),
        (3, frame(3, b"TIT2", 0, b"\x00Latin-1 is any length")),
        (3, frame(3, b"TIT2", 0, b"\x03UTF-8 too")),
    ];
    for (major, frame) in not_repaired {
        assert_eq!(repair(&mp3(tag(major, 0, &[frame], 8))), None);
    }
}

#[test]
fn files_without_a_tag_this_rewrites_are_not_repaired() {
    let not_repaired = [
        Vec::new(),
        audio(),
        b"ID3".to_vec(),
        mp3(unreadable_tag(2, 0)),
        // lofty reads no frames after an ID3v2.3 extended header.
        mp3(unreadable_tag(3, EXTENDED_HEADER)),
        // A tag size that runs past the end of the file.
        [&b"ID3\x03\x00\x00\x7f\x7f\x7f\x7f"[..], &audio()].concat(),
        // A tag size that isn't syncsafe.
        [&b"ID3\x03\x00\x00\x00\x00\x00\x80"[..], &audio()].concat(),
    ];
    for file in not_repaired {
        assert_eq!(repair(&file), None);
    }
}

/// Frames lofty rejects, each with the frame a repair writes in its place, or
/// `None` when it drops the frame.
fn unreadable_frames(major: u8) -> [(Vec<u8>, Option<Vec<u8>>); 3] {
    let year = match major {
        3 => (
            frame(3, b"TYER", 0, b"\x002013\x002013\x00"),
            Some(frame(3, b"TYER", 0, b"\x002013")),
        ),
        _ => (frame(major, b"TDRC", 0, b"\x00soon"), None),
    };
    [
        year,
        (
            frame(major, b"WFED", 0, b"\x00URBANMUSiCDAiLY.NET"),
            Some(frame(major, b"WFED", 0, b"URBANMUSiCDAiLY.NET")),
        ),
        (frame(major, b"TFLT", 0, UNREADABLE_TFLT), None),
    ]
}

#[derive(Debug, Clone)]
enum TestFrame {
    /// UTF-16 text of either length, which lofty reads.
    Text(u8, String, bool),
    /// An index into [`unreadable_frames`].
    Unreadable(usize),
}

fn arb_frame() -> impl Strategy<Value = TestFrame> {
    prop_oneof![
        (
            prop_oneof![Just(UTF16_WITH_BOM), Just(UTF16_BE)],
            any::<String>(),
            any::<bool>(),
        )
            .prop_map(|(encoding, text, stray)| TestFrame::Text(encoding, text, stray)),
        (0..3usize).prop_map(TestFrame::Unreadable),
    ]
}

proptest! {
    #[test]
    fn a_repair_is_the_tag_with_unreadable_frames_rewritten_and_the_dropped_bytes_as_padding(
        major in 3u8..=4,
        extended in any::<bool>(),
        frames in prop::collection::vec(arb_frame(), 0..6),
        padding in 0usize..32,
    ) {
        let flags = if extended && major == 4 { EXTENDED_HEADER } else { 0 };
        let unreadable = unreadable_frames(major);
        let (original, repaired): (Vec<_>, Vec<_>) = frames
            .iter()
            .map(|test_frame| match test_frame {
                TestFrame::Text(encoding, text, stray) => {
                    let text = frame(major, b"TIT2", 0, &utf16(*encoding, text, *stray));
                    (text.clone(), Some(text))
                }
                TestFrame::Unreadable(i) => unreadable[*i].clone(),
            })
            .chain([(picture_frame(major), Some(picture_frame(major)))])
            .unzip();
        let repaired: Vec<_> = repaired.into_iter().flatten().collect();
        let dropped = original.concat().len() - repaired.concat().len();
        let file = mp3(tag(major, flags, &original, padding));

        let any_unreadable = frames.iter().any(|f| matches!(f, TestFrame::Unreadable(_)));
        let expected = any_unreadable.then(|| tag(major, flags, &repaired, padding + dropped));
        prop_assert_eq!(repair(&file), expected);
    }

    #[test]
    fn a_tag_whose_text_timestamp_and_url_frames_hold_any_bytes_is_read_once_repaired(
        major in 3u8..=4,
        frames in prop::collection::vec(
            (
                // A frame of each kind `LoftyFrame::of` dispatches, so a
                // lofty update that reads one differently fails here.
                prop::sample::select(&[
                    b"TIT2", b"TFLT", b"TYER", b"TORY", b"TDRC", b"TDEN", b"TDOR", b"TDRL",
                    b"TDTG", b"GRP1", b"MVNM", b"MVIN", b"WFED", b"WOAR",
                ][..]),
                prop::collection::vec(any::<u8>(), 0..24),
            ),
            0..6,
        ),
    ) {
        let frames: Vec<_> = frames
            .iter()
            .map(|(id, body)| frame(major, id, 0, body))
            .chain([frame(major, b"TALB", 0, b"\x00Kept")])
            .collect();
        let file = mp3(tag(major, 0, &frames, 8));
        let read = repair(&file).map_or(file.clone(), |head| [&head, &file[head.len()..]].concat());

        let parsed = crate::tags::parse(
            &mut io::Cursor::new(read),
            Some(lofty::file::FileType::Mpeg),
            parse_options(),
            crate::tags::Listing::Entries,
        );
        let parsed = parsed.map_err(|err| causes(&err));
        prop_assert!(parsed.is_ok(), "{:?}", parsed.err());
        let album = parsed.unwrap().native.into_iter().find(|e| e.key == "TALB");
        prop_assert_eq!(album.and_then(|e| e.value), Some("Kept".to_owned()));
    }

    #[test]
    fn any_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        repair(&bytes);
    }

    #[test]
    fn any_bytes_after_an_id3v2_header_never_panic(
        major in 3u8..=4,
        flags in any::<u8>(),
        size in prop::array::uniform4(0u8..0x80),
        bytes in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        let file = [&[b'I', b'D', b'3', major, 0, flags][..], &size, &bytes].concat();
        if let Some(repaired) = repair(&file) {
            prop_assert_eq!(Some(repaired.len()), tag_len(&file));
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Read(usize),
    Seek(SeekFrom),
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..64).prop_map(Op::Read),
        (0u64..80).prop_map(|n| Op::Seek(SeekFrom::Start(n))),
        (-80i64..80).prop_map(|n| Op::Seek(SeekFrom::Current(n))),
        (-80i64..8).prop_map(|n| Op::Seek(SeekFrom::End(n))),
    ]
}

proptest! {
    #[test]
    fn a_spliced_file_reads_and_seeks_like_the_head_followed_by_the_rest_of_the_file(
        (file, head) in prop::collection::vec(any::<u8>(), 0..64).prop_flat_map(|file| {
            let len = file.len();
            (Just(file), prop::collection::vec(any::<u8>(), 0..=len))
        }),
        ops in prop::collection::vec(arb_op(), 0..20),
    ) {
        let dir = TempDir::new();
        let path = dir.write("file", &file);
        let mut on_disk = File::open(&path).unwrap();
        on_disk.seek(SeekFrom::Start(head.len() as u64)).unwrap();
        let mut spliced = Spliced::new(head.clone(), on_disk);
        let mut model = io::Cursor::new([&head[..], &file[head.len()..]].concat());

        for op in ops {
            match op {
                Op::Read(n) => {
                    let (mut got, mut want) = (vec![0; n], vec![0; n]);
                    let got_n = spliced.read_exact(&mut got).map(|()| got);
                    let want_n = model.read_exact(&mut want).map(|()| want);
                    prop_assert_eq!(got_n.ok(), want_n.ok(), "{:?}", op);
                    // After a short read_exact the position is unspecified.
                    let pos = model.stream_position().unwrap();
                    spliced.seek(SeekFrom::Start(pos)).unwrap();
                }
                Op::Seek(from) => {
                    prop_assert_eq!(spliced.seek(from).ok(), model.seek(from).ok(), "{:?}", op);
                }
            }
        }
    }
}
