use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use proptest::prelude::*;
use proptest::sample::select;
use rusqlite::{Connection, named_params};

use crate::CoreError;
use crate::Result;
use crate::browse::{FilterValue, Grouping, Sort, SortColumn, Source, TrackFilter};
use crate::lists::ListId;
use crate::normalize;
use crate::query::{self, ListTrack};
use crate::scan::{ScanMode, ScanReport, scan_using};
use crate::tags::TrackMeta;

/// Each test gets a name no earlier one had: Windows can't create a
/// directory where a dropped one is still pending deletion.
static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let path = create_fresh_dir(
            &std::env::temp_dir(),
            &format!(
                "lune-core-test-{}",
                NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
            ),
        );
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn touch(&self, rel: &str) -> PathBuf {
        self.write(rel, b"")
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn remove(&self, rel: &str) {
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::remove_file(self.0.join(rel)).unwrap();
    }

    pub fn remove_dir(&self, rel: &str) {
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::remove_dir_all(self.0.join(rel)).unwrap();
    }

    /// Moves a file or directory, keeping its mtime.
    pub fn rename(&self, from: &str, to: &str) {
        let to = self.0.join(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::rename(self.0.join(from), to).unwrap();
    }

    /// Sets the mtime of `rel` (a file or directory, "" for the root) to an
    /// hour ago, so a scan treats it as settled.
    pub fn age(&self, rel: &str) {
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        self.set_mtime(rel, an_hour_ago);
    }

    pub fn mtime(&self, rel: &str) -> std::time::SystemTime {
        std::fs::metadata(self.0.join(rel))
            .unwrap()
            .modified()
            .unwrap()
    }

    pub fn set_mtime(&self, rel: &str, mtime: std::time::SystemTime) {
        open_for_times(&self.0.join(rel))
            .set_modified(mtime)
            .unwrap();
    }
}

#[cfg(unix)]
fn open_for_times(path: &Path) -> std::fs::File {
    std::fs::File::open(path).unwrap()
}

/// Windows needs write access to set times, and backup semantics to open a
/// directory at all.
#[cfg(windows)]
fn open_for_times(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap()
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[expect(clippy::disallowed_methods, reason = "removes the test's own temp dir")]
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn meta(album_artist: &str, album: &str, track_no: u32) -> TrackMeta {
    TrackMeta {
        title: Some(format!("Track {track_no}")),
        artist: Some(album_artist.to_owned()),
        album_artist: Some(album_artist.to_owned()),
        album: Some(album.to_owned()),
        track_no: Some(track_no),
        duration_ms: 1000,
        codec: "mp3".to_owned(),
        sample_rate: Some(44_100),
        bitrate_kbps: Some(320),
        ..Default::default()
    }
}

pub fn wav_bytes(frames: u32) -> Vec<u8> {
    let data = frames * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    for v in [
        16u32.to_le_bytes().as_slice(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
    ] {
        b.extend_from_slice(v);
    }
    b.extend_from_slice(&44_100u32.to_le_bytes());
    b.extend_from_slice(&88_200u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(b.len() + data as usize, 0);
    b
}

/// An Ogg Opus stream: its two header pages and one page of (silent) audio.
pub fn ogg_opus() -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.push(1); // version
    head.push(2); // channels
    head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes()); // gain
    head.push(0); // channel mapping
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&4u32.to_le_bytes());
    tags.extend_from_slice(b"lune");
    tags.extend_from_slice(&0u32.to_le_bytes());
    [
        ogg_page(0x02, 0, 0, &head),
        ogg_page(0, 0, 1, &tags),
        ogg_page(0x04, 48_312, 2, &[0xF8, 0xFF, 0xFE]),
    ]
    .concat()
}

/// One Ogg page holding one packet of under 255 bytes.
fn ogg_page(header_type: u8, granule: u64, sequence: u32, packet: &[u8]) -> Vec<u8> {
    let mut page = b"OggS".to_vec();
    page.extend_from_slice(&[0, header_type]);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&1u32.to_le_bytes()); // stream serial number
    page.extend_from_slice(&sequence.to_le_bytes());
    page.extend_from_slice(&[0; 4]); // checksum, filled in below
    page.push(1);
    page.push(u8::try_from(packet.len()).unwrap());
    page.extend_from_slice(packet);
    let crc = page.iter().fold(0u32, |mut crc, &byte| {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x04C1_1DB7
            };
        }
        crc
    });
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}

/// MPEG-1 Layer III frames at 128 kbps and 44.1 kHz, enough for lofty to find
/// the audio and estimate a duration.
pub fn mp3_audio() -> Vec<u8> {
    let mut frame = vec![0; 417];
    frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
    frame.repeat(20)
}

pub fn id3_frame(major: u8, id: &[u8; 4], format_flags: u8, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(body.len()).unwrap();
    let mut frame = id.to_vec();
    frame.extend(match major {
        3 => size.to_be_bytes(),
        _ => crate::id3_repair::to_syncsafe(size),
    });
    frame.extend([0, format_flags]);
    frame.extend(body);
    frame
}

fn extended_header(major: u8) -> Vec<u8> {
    match major {
        3 => vec![0, 0, 0, 6, 0, 0, 0, 0, 0, 0],
        _ => vec![0, 0, 0, 6, 1, 0],
    }
}

pub fn id3_tag(major: u8, flags: u8, frames: &[Vec<u8>], padding: usize) -> Vec<u8> {
    let mut body = Vec::new();
    if flags & crate::id3_repair::EXTENDED_HEADER != 0 {
        body.extend(extended_header(major));
    }
    body.extend(frames.concat());
    body.resize(body.len() + padding, 0);
    let mut tag = vec![b'I', b'D', b'3', major, 0, flags];
    tag.extend(crate::id3_repair::to_syncsafe(
        u32::try_from(body.len()).unwrap(),
    ));
    tag.extend(body);
    tag
}

pub fn mp3(tag: Vec<u8>) -> Vec<u8> {
    [tag, mp3_audio()].concat()
}

/// A FLAC file with no audio: STREAMINFO, then a front-cover PICTURE block
/// holding `cover` (none when `cover` is empty).
pub fn flac_with_cover(cover: &[u8], mime: &str) -> Vec<u8> {
    let mut b = b"fLaC".to_vec();
    let last = if cover.is_empty() { 0x80 } else { 0 };
    b.push(last); // STREAMINFO
    b.extend_from_slice(&34u32.to_be_bytes()[1..]);
    b.extend_from_slice(&4096u16.to_be_bytes());
    b.extend_from_slice(&4096u16.to_be_bytes());
    b.extend_from_slice(&[0; 6]); // min and max frame size: unknown
    // 44100 Hz (20 bits), 2 channels (3 bits, minus one), 16 bits (5 bits,
    // minus one), 0 total samples (36 bits).
    let packed: u64 = (44_100 << 44) | (1 << 41) | (15 << 36);
    b.extend_from_slice(&packed.to_be_bytes());
    b.extend_from_slice(&[0; 16]); // MD5
    if cover.is_empty() {
        return b;
    }
    let mut picture = Vec::new();
    picture.extend_from_slice(&3u32.to_be_bytes()); // front cover
    picture.extend_from_slice(&(mime.len() as u32).to_be_bytes());
    picture.extend_from_slice(mime.as_bytes());
    picture.extend_from_slice(&0u32.to_be_bytes()); // description
    picture.extend_from_slice(&[0; 16]); // width, height, depth, colors
    picture.extend_from_slice(&(cover.len() as u32).to_be_bytes());
    picture.extend_from_slice(cover);
    b.push(0x80 | 6);
    b.extend_from_slice(&(picture.len() as u32).to_be_bytes()[1..]);
    b.extend_from_slice(&picture);
    b
}

/// A FLAC file with no audio and a VORBIS_COMMENT block of `comments`.
pub fn flac_with_comments(vendor: &str, comments: &[(&str, &str)]) -> Vec<u8> {
    let mut b = flac_with_cover(&[], "");
    b[4] = 0; // STREAMINFO is no longer the last block
    let mut block = Vec::new();
    block.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    block.extend_from_slice(vendor.as_bytes());
    block.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for (key, value) in comments {
        let comment = format!("{key}={value}");
        block.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        block.extend_from_slice(comment.as_bytes());
    }
    b.push(0x80 | 4);
    b.extend_from_slice(&(block.len() as u32).to_be_bytes()[1..]);
    b.extend_from_slice(&block);
    b
}

fn mp4_box(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = (8 + body.len() as u32).to_be_bytes().to_vec();
    b.extend_from_slice(name);
    b.extend_from_slice(body);
    b
}

/// A UTF-8 `data` atom, as in an `ilst` item.
fn mp4_text(text: &str) -> Vec<u8> {
    mp4_box(
        b"data",
        &[&[0, 0, 0, 1, 0, 0, 0, 0][..], text.as_bytes()].concat(),
    )
}

/// An M4A file with no audio samples: one second of 44.1 kHz stereo AAC,
/// tagged with `text` items (four-character codes) and `freeform` ones
/// (`----:com.apple.iTunes:<name>`).
pub fn m4a_with_tags(text: &[(&[u8; 4], &str)], freeform: &[(&str, &str)]) -> Vec<u8> {
    let full = |name: &[u8; 4], body: &[u8]| mp4_box(name, &[&[0, 0, 0, 0][..], body].concat());
    let mut mvhd = Vec::new();
    mvhd.extend_from_slice(&[0; 8]); // creation and modification times
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    mvhd.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate
    mvhd.extend_from_slice(&0x0100u16.to_be_bytes()); // volume
    mvhd.resize(mvhd.len() + 10 + 36 + 24, 0);
    mvhd.extend_from_slice(&2u32.to_be_bytes()); // next track id
    let mut mdhd = vec![0; 8];
    mdhd.extend_from_slice(&44_100u32.to_be_bytes());
    mdhd.extend_from_slice(&44_100u32.to_be_bytes());
    mdhd.extend_from_slice(&[0; 4]); // language, quality
    let hdlr = [&[0; 4][..], b"soun", &[0; 12], b"\0"].concat();
    let mut mp4a = vec![0; 6];
    mp4a.extend_from_slice(&1u16.to_be_bytes()); // data reference index
    mp4a.extend_from_slice(&[0; 8]); // version, revision, vendor
    mp4a.extend_from_slice(&2u16.to_be_bytes()); // channels
    mp4a.extend_from_slice(&16u16.to_be_bytes()); // sample size
    mp4a.extend_from_slice(&[0; 4]); // compression id, packet size
    mp4a.extend_from_slice(&(44_100u32 << 16).to_be_bytes());
    let stsd = full(
        b"stsd",
        &[&1u32.to_be_bytes()[..], &mp4_box(b"mp4a", &mp4a)].concat(),
    );
    let stbl = mp4_box(b"stbl", &stsd);
    let minf = mp4_box(b"minf", &stbl);
    let mdia = mp4_box(
        b"mdia",
        &[full(b"mdhd", &mdhd), full(b"hdlr", &hdlr), minf].concat(),
    );
    let trak = mp4_box(b"trak", &mdia);

    let mut items: Vec<u8> = text
        .iter()
        .flat_map(|(code, value)| mp4_box(code, &mp4_text(value)))
        .collect();
    for (name, value) in freeform {
        let body = [
            full(b"mean", b"com.apple.iTunes"),
            full(b"name", name.as_bytes()),
            mp4_text(value),
        ]
        .concat();
        items.extend(mp4_box(b"----", &body));
    }
    let meta_hdlr = full(b"hdlr", &[&[0; 4][..], b"mdirappl", &[0; 9]].concat());
    let meta = full(b"meta", &[meta_hdlr, mp4_box(b"ilst", &items)].concat());
    let moov = mp4_box(
        b"moov",
        &[full(b"mvhd", &mvhd), trak, mp4_box(b"udta", &meta)].concat(),
    );
    let ftyp = mp4_box(b"ftyp", b"M4A \0\0\0\0M4A isom");
    [ftyp, moov, mp4_box(b"mdat", &[])].concat()
}

/// Few, clashing values (case, spacing, and composition variants of one
/// name, and blanks), so generated tracks share keys and tie.
const NAMES: [&str; 7] = [
    "Air",
    "air",
    "  AIR ",
    "Beck",
    "",
    "Beyonc\u{e9}",
    "BEYONCE\u{301}",
];

/// Adds tracks with these ids, at paths `<id>.mp3`, all on one album.
pub fn library_with_tracks(conn: &Connection, ids: &[i64]) {
    conn.execute(
        "INSERT INTO albums (id, album_artist, album_artist_key, title, title_key)
         VALUES (1, 'A', 'a', 'T', 't')",
        [],
    )
    .unwrap();
    for id in ids {
        conn.execute(
            "INSERT INTO tracks (id, path, mtime_ns, size, album_id, duration_ms, codec)
             VALUES (:id, :path, 0, 0, 1, 1000, 'mp3')",
            named_params! { ":id": id, ":path": format!("{id}.mp3") },
        )
        .unwrap();
    }
}

pub fn arb_grouping() -> impl Strategy<Value = Grouping> {
    select(&Grouping::ALL[..])
}

pub fn arb_list_id() -> impl Strategy<Value = ListId> {
    any::<i64>().prop_map(|id| id.to_string().parse().unwrap())
}

pub fn arb_source() -> impl Strategy<Value = Source> {
    prop_oneof![
        arb_grouping().prop_map(Source::Library),
        prop::option::of(arb_list_id()).prop_map(|id| Source::Playlist { id }),
    ]
}

pub fn arb_sort_column() -> impl Strategy<Value = SortColumn> {
    select(&SortColumn::ALL[..])
}

pub fn arb_sort() -> impl Strategy<Value = Sort> {
    (arb_sort_column(), any::<bool>()).prop_map(|(column, descending)| Sort { column, descending })
}

pub fn arb_filter_value() -> impl Strategy<Value = FilterValue> {
    prop_oneof![
        Just(FilterValue::All),
        any::<String>().prop_map(FilterValue::Text),
        any::<i64>().prop_map(FilterValue::Album),
        any::<i32>().prop_map(FilterValue::Year),
        Just(FilterValue::UnknownYear),
    ]
}

fn arb_name() -> impl Strategy<Value = String> {
    select(&NAMES[..]).prop_map(str::to_owned)
}

/// A track of an album, without the album's fields or an id.
fn arb_album_track() -> impl Strategy<Value = ListTrack> {
    (
        (
            arb_name(),
            prop::option::of(arb_name()),
            prop::option::of(arb_name()),
        ),
        (prop::option::of(1..=2u32), prop::option::of(1..=3u32)),
        select(&[0, 1000, 90_000][..]),
        select(&["mp3", "flac", "aac"][..]),
        prop::option::of(select(&[128, 320][..])),
        (prop::option::of(0..3i64), prop::option::of(0..3i64)),
    )
        .prop_map(
            |(
                (title, artist, genre),
                (disc_no, track_no),
                duration_ms,
                codec,
                bitrate_kbps,
                (added_ns, played_ns),
            )| {
                ListTrack {
                    title,
                    artist,
                    genre,
                    disc_no,
                    track_no,
                    duration_ms,
                    codec: codec.to_owned(),
                    bitrate_kbps,
                    added_ns,
                    played_ns,
                    ..Default::default()
                }
            },
        )
}

/// A library's tracks in [`crate::Library::track_list`] order, as
/// [`crate::Catalog::new`] needs them, with ids from 1.
pub fn arb_tracks() -> impl Strategy<Value = Vec<ListTrack>> {
    let album = (
        arb_name(),
        arb_name(),
        prop::option::of(select(&[1994, 2000][..])),
        prop::collection::vec(arb_album_track(), 1..4),
    );
    prop::collection::vec(album, 0..6).prop_map(|albums| {
        let mut albums: Vec<_> = albums.into_iter().zip(1..).collect();
        albums.sort_by_cached_key(|((artist, title, year, _), id)| {
            (
                normalize::key(artist),
                year.is_none(),
                *year,
                normalize::key(title),
                *id,
            )
        });
        let mut tracks = Vec::new();
        for ((album_artist, album, album_year, album_tracks), album_id) in albums {
            for track in album_tracks {
                let id = tracks.len() as i64 + 1;
                tracks.push(ListTrack {
                    id,
                    path: PathBuf::from(format!("{id}.mp3")),
                    album_id,
                    album_key: normalize::key(&album),
                    album: album.clone(),
                    album_artist_key: normalize::key(&album_artist),
                    album_artist: album_artist.clone(),
                    album_year,
                    ..track
                });
            }
        }
        tracks
    })
}

/// Search results over [`arb_tracks`]' ids, or no search.
pub fn arb_search() -> impl Strategy<Value = TrackFilter> {
    prop::option::of(prop::collection::hash_set(1..20i64, 0..20))
        .prop_map(|ids| ids.map_or(TrackFilter::All, |ids| TrackFilter::Ids(Arc::new(ids))))
}

/// A file name that isn't valid UTF-8: a stray byte on Unix, an unpaired
/// surrogate on Windows.
pub fn non_utf8_name() -> std::ffi::OsString {
    #[cfg(unix)]
    let name = std::os::unix::ffi::OsStringExt::from_vec(b"\xff".to_vec());
    #[cfg(windows)]
    let name = std::os::windows::ffi::OsStringExt::from_wide(&[0xD800]);
    name
}

/// A new directory `<prefix>-<pid>-<n>` in `parent`. `create_dir` fails on
/// anything already there, so a link planted at a predictable name in a
/// shared temp dir is skipped instead of written through.
pub fn create_fresh_dir(parent: &Path, prefix: &str) -> PathBuf {
    let mut n = 0u64;
    loop {
        let path = parent.join(format!("{prefix}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(err) => panic!("could not create {}: {err}", path.display()),
        }
    }
}

// Its only test plants a link with `std::os::unix`.
#[cfg(unix)]
#[path = "test_util_test.rs"]
mod tests;

pub fn scan_with(
    conn: &mut Connection,
    root: &Path,
    mode: ScanMode,
    reader: impl Fn(&Path) -> Result<TrackMeta> + Sync,
) -> Result<ScanReport> {
    scan_using(conn, root, mode, reader, &mut |_| {})
}

/// Scans `dir` with fake tags: each file's name maps to its metadata.
pub fn scan_tags(conn: &mut Connection, dir: &TempDir, tags: &[(&str, TrackMeta)]) -> ScanReport {
    // Paths arrive canonicalized.
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let tags: HashMap<PathBuf, TrackMeta> = tags
        .iter()
        .map(|(rel, m)| (root.join(rel), m.clone()))
        .collect();
    scan_with(conn, dir.path(), ScanMode::Thorough, move |path: &Path| {
        tags.get(path)
            .cloned()
            .ok_or(CoreError::NotADirectory(path.to_path_buf()))
    })
    .unwrap()
}

pub fn art(hash: &str) -> Option<crate::EmbeddedArt> {
    Some(crate::EmbeddedArt {
        hash: hash.into(),
        mime: None,
    })
}

pub fn art_hashes(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT hash FROM art ORDER BY hash")
        .unwrap()
        .query_map([], |r| r.get("hash"))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Scans `root`, tagging each file with its name as the title. Returns the
/// report and how many files had their tags read.
pub fn scan_counting(conn: &mut Connection, root: &Path, mode: ScanMode) -> (ScanReport, usize) {
    let reads = AtomicUsize::new(0);
    let report = scan_with(conn, root, mode, |path: &Path| {
        reads.fetch_add(1, Ordering::Relaxed);
        let mut m = meta("A", "Album", 1);
        m.title = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        Ok(m)
    })
    .unwrap();
    (report, reads.into_inner())
}

pub fn present_titles(conn: &Connection) -> Vec<String> {
    let mut titles: Vec<String> = query::track_list(conn)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect();
    titles.sort();
    titles
}

pub fn missing_titles(conn: &Connection) -> Vec<String> {
    query::missing_tracks(conn)
        .unwrap()
        .into_iter()
        .map(|t| t.title)
        .collect()
}
