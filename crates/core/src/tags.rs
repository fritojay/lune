//! Files are opened with `File::open` (read-only). Never call lofty write APIs here.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use lofty::aac::AacFile;
use lofty::ape::ApeFile;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::error::FileParseError;
use lofty::file::{AudioFile, FileType, TaggedFile};
use lofty::flac::FlacFile;
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::musepack::MpcFile;
use lofty::ogg::{OpusFile, SpeexFile, VorbisFile};
use lofty::picture::{Picture, PictureType};
use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::Tag;
use lofty::wavpack::WavPackFile;

use crate::replaygain::Gains;
use crate::tag_details::{
    AudioProperties, Entries, PictureInfo, TagEntry, TrackDetails, file_type_name,
};
use crate::{CoreError, Result};

/// File extensions the scanner picks up (lowercase): the containers Symphonia
/// reads. A file in one holding another codec, such as Opus or Speex in Ogg,
/// is left out by [`PLAYABLE_CODECS`].
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "m4a", "m4b", "mp4", "aac", "wav", "ogg", "oga", "aif", "aiff",
];

pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            AUDIO_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// The [`TrackMeta::codec`] names the engine decodes. A file in any other is
/// left out of the library, since it could never play. The engine's tests
/// check that it has a decoder for each.
pub const PLAYABLE_CODECS: &[&str] = &["mp3", "flac", "aac", "alac", "vorbis", "wav", "aiff"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub genre: Option<String>,
    pub more: MoreValues,
    pub duration_ms: u64,
    /// Lowercase codec name, e.g. `mp3`, `flac`, `aac`, `alac`, `vorbis`.
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    pub art: Option<EmbeddedArt>,
    pub replaygain: Gains,
    pub details: TrackDetails,
}

/// The values after the first of tags with several, joined, for search only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoreValues {
    pub artists: Option<String>,
    pub album_artists: Option<String>,
    pub genres: Option<String>,
}

/// A reference to embedded cover art. The image itself is not stored; it is
/// read from the file again when the UI needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedArt {
    /// blake3 hex digest of the image bytes, used to share art across tracks.
    pub hash: String,
    pub mime: Option<String>,
}

/// Bump when [`read_track_meta`] returns new or different data: the next scan
/// re-reads every track stored by an older version.
pub(crate) const READER_VERSION: i64 = 6;

/// The parsing mode of every read but the last-resort relaxed one (see
/// [`read_parsed`]), which [`crate::id3_repair`] checks frames with.
pub(crate) const PARSING_MODE: ParsingMode = ParsingMode::BestAttempt;

/// What every read starts from. [`crate::id3_repair`] checks frames as lofty
/// reads them with these options, so they are set here rather than left to
/// lofty's defaults.
pub(crate) fn parse_options() -> ParseOptions {
    ParseOptions::new()
        .parsing_mode(PARSING_MODE)
        .implicit_conversions(true)
}

pub fn read_track_meta(path: &Path) -> Result<TrackMeta> {
    let options = parse_options().read_properties(true).read_cover_art(true);
    let Parsed {
        tagged,
        native,
        mp4_codec,
    } = read_parsed(path, options, Listing::Entries)?;

    let props = tagged.properties();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let text = |f: fn(&Tag) -> Option<String>| tag.and_then(f).filter(|s| !s.trim().is_empty());

    let more = |key| {
        let values: Vec<&str> = tag?
            .get_strings(key)
            .skip(1)
            .filter(|s| !s.trim().is_empty())
            .collect();
        (!values.is_empty()).then(|| values.join("; "))
    };

    let details = TrackDetails {
        file_type: file_type_name(tagged.file_type()).to_owned(),
        properties: AudioProperties::of(props),
        tags: native,
        pictures: tagged
            .tags()
            .iter()
            .flat_map(Tag::pictures)
            .map(PictureInfo::of)
            .collect(),
    };

    Ok(TrackMeta {
        title: text(|t| t.title().map(|s| s.into_owned())),
        artist: text(|t| t.artist().map(|s| s.into_owned())),
        album_artist: text(|t| t.get_string(ItemKey::AlbumArtist).map(str::to_owned)),
        album: text(|t| t.album().map(|s| s.into_owned())),
        track_no: tag.and_then(Accessor::track),
        disc_no: tag.and_then(Accessor::disk),
        year: tag
            .and_then(Accessor::date)
            .map(|d| i32::from(d.year))
            .filter(|y| *y > 0),
        genre: text(|t| t.genre().map(|s| s.into_owned())),
        more: MoreValues {
            artists: more(ItemKey::TrackArtist),
            album_artists: more(ItemKey::AlbumArtist),
            genres: more(ItemKey::Genre),
        },
        duration_ms: details.properties.duration_ms,
        codec: codec_name(tagged.file_type(), mp4_codec),
        sample_rate: props.sample_rate(),
        bitrate_kbps: props.audio_bitrate().filter(|&kbps| kbps > 0),
        art: tag.and_then(embedded_art),
        replaygain: Gains::from_tags(&details.tags),
        details,
    })
}

/// Whether [`parse`] lists the entries of a file's own tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    Entries,
    Skip,
}

/// A file as lofty reads it, and every entry of its own tags unless they
/// were skipped.
pub(crate) struct Parsed {
    pub(crate) tagged: TaggedFile,
    pub(crate) native: Vec<TagEntry>,
    /// The generic properties don't say whether an MP4 holds AAC or ALAC.
    mp4_codec: Option<Mp4Codec>,
}

/// Goes through [`crate::id3_repair`] when lofty rejects the file's ID3v2
/// tag, then, if lofty still rejects the file, reads it again in
/// [`ParsingMode::Relaxed`], which skips what lofty can't read (such as an
/// ID3v2 frame too short for its kind) rather than rejecting the file. Only
/// as a last resort: a relaxed read also skips what a repair recovers, such
/// as the year of a TYER with two values. The error is from the stricter
/// read, which names what lofty can't read.
fn read_parsed(path: &Path, options: ParseOptions, listing: Listing) -> Result<Parsed> {
    let tag_err = |cause| CoreError::Tags {
        path: path.to_path_buf(),
        cause,
    };
    let (file_type, cause) = match read_file(path, options, listing)? {
        (_, Ok(parsed)) => return Ok(parsed),
        (file_type, Err(cause)) => (file_type, cause),
    };
    let mut relaxed = options;
    relaxed.parsing_mode(ParsingMode::Relaxed);
    // An MP4 file has no ID3v2 tag to repair.
    let repaired = (file_type != Some(FileType::Mp4))
        .then(|| crate::id3_repair::read_repaired(path, options, listing))
        .flatten();
    let (cause, retried) = match repaired {
        Some(Ok(parsed)) => return Ok(parsed),
        Some(Err(cause)) => (
            cause,
            crate::id3_repair::read_repaired(path, relaxed, listing),
        ),
        None => (cause, Some(read_file(path, relaxed, listing)?.1)),
    };
    match retried {
        Some(Ok(parsed)) => {
            tracing::debug!(path = %path.display(), %cause, "read tags in relaxed mode");
            Ok(parsed)
        }
        _ => Err(tag_err(cause)),
    }
}

/// `path` as lofty reads it with `options`, and its type.
fn read_file(
    path: &Path,
    options: ParseOptions,
    listing: Listing,
) -> Result<(
    Option<FileType>,
    std::result::Result<Parsed, FileParseError>,
)> {
    let io_err = |source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io_err)?;
    let probe = Probe::new(BufReader::new(file))
        .options(options)
        .guess_file_type()
        .map_err(io_err)?;
    let file_type = probe.file_type();
    Ok((
        file_type,
        parse(&mut probe.into_inner(), file_type, options, listing),
    ))
}

/// Reads `reader` as a `file_type` file. Each format is read through its
/// own type, before it becomes a [`TaggedFile`], to list its tags in full.
pub(crate) fn parse<R: Read + Seek>(
    reader: &mut R,
    file_type: Option<FileType>,
    options: ParseOptions,
    listing: Listing,
) -> std::result::Result<Parsed, FileParseError> {
    fn read<F: AudioFile + Into<TaggedFile>, R: Read + Seek>(
        reader: &mut R,
        options: ParseOptions,
        listing: Listing,
        list: impl FnOnce(&F, &mut Entries),
    ) -> std::result::Result<Parsed, FileParseError> {
        let file = F::read_from(reader, options)?;
        let mut entries = Entries::new();
        if listing == Listing::Entries {
            list(&file, &mut entries);
        }
        Ok(Parsed {
            tagged: file.into(),
            native: entries.into_vec(),
            mp4_codec: None,
        })
    }

    match file_type {
        Some(FileType::Mp4) => {
            let mp4 = Mp4File::read_from(reader, options)?;
            let mut entries = Entries::new();
            if listing == Listing::Entries {
                entries.ilst(mp4.ilst());
            }
            let mp4_codec = mp4.properties().codec();
            Ok(Parsed {
                tagged: mp4.into(),
                native: entries.into_vec(),
                mp4_codec,
            })
        }
        Some(FileType::Mpeg) => read(reader, options, listing, |f: &MpegFile, e| {
            e.id3v2(f.id3v2());
            e.ape(f.ape());
            e.id3v1(f.id3v1());
        }),
        Some(FileType::Flac) => read(reader, options, listing, |f: &FlacFile, e| {
            e.vorbis(f.vorbis_comments());
            e.id3v2(f.id3v2());
        }),
        Some(FileType::Aac) => read(reader, options, listing, |f: &AacFile, e| {
            e.id3v2(f.id3v2());
            e.id3v1(f.id3v1());
        }),
        Some(FileType::Wav) => read(reader, options, listing, |f: &WavFile, e| {
            e.id3v2(f.id3v2());
            e.riff_info(f.riff_info());
        }),
        Some(FileType::Aiff) => read(reader, options, listing, |f: &AiffFile, e| {
            e.id3v2(f.id3v2());
            e.aiff_text(f.text_chunks());
        }),
        Some(FileType::Vorbis) => read(reader, options, listing, |f: &VorbisFile, e| {
            e.vorbis(Some(f.vorbis_comments()));
        }),
        Some(FileType::Opus) => read(reader, options, listing, |f: &OpusFile, e| {
            e.vorbis(Some(f.vorbis_comments()));
        }),
        Some(FileType::Speex) => read(reader, options, listing, |f: &SpeexFile, e| {
            e.vorbis(Some(f.vorbis_comments()));
        }),
        Some(FileType::Ape) => read(reader, options, listing, |f: &ApeFile, e| {
            e.ape(f.ape());
            e.id3v2(f.id3v2());
            e.id3v1(f.id3v1());
        }),
        Some(FileType::Mpc) => read(reader, options, listing, |f: &MpcFile, e| {
            e.ape(f.ape());
            e.id3v2(f.id3v2());
            e.id3v1(f.id3v1());
        }),
        Some(FileType::WavPack) => read(reader, options, listing, |f: &WavPackFile, e| {
            e.ape(f.ape());
            e.id3v1(f.id3v1());
        }),
        // Not a format lofty reads without a custom resolver, which Lune
        // doesn't register: the probe reports why.
        _ => Probe::new(reader).read().map(|tagged| Parsed {
            tagged,
            native: Vec::new(),
            mp4_codec: None,
        }),
    }
}

fn codec_name(file_type: FileType, mp4_codec: Option<Mp4Codec>) -> String {
    let name = match (file_type, mp4_codec) {
        (FileType::Mp4, Some(Mp4Codec::AAC)) => "aac",
        (FileType::Mp4, Some(Mp4Codec::ALAC)) => "alac",
        (FileType::Mp4, Some(Mp4Codec::MP3)) => "mp3",
        (FileType::Mp4, Some(Mp4Codec::FLAC)) => "flac",
        (FileType::Mp4, _) => "mp4",
        (FileType::Mpeg, _) => "mp3",
        (FileType::Flac, _) => "flac",
        (FileType::Aac, _) => "aac",
        (FileType::Vorbis, _) => "vorbis",
        (FileType::Opus, _) => "opus",
        (FileType::Wav, _) => "wav",
        (FileType::Aiff, _) => "aiff",
        (other, _) => return format!("{other:?}").to_lowercase(),
    };
    name.to_owned()
}

/// The picture the library uses as the cover: the front cover, else the first.
fn cover(tag: &Tag) -> Option<&Picture> {
    let pictures = tag.pictures();
    pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())
        .filter(|p| !p.data().is_empty())
}

/// The bytes of the file's cover image (the one [`TrackMeta::art`] refers to).
pub fn read_cover(path: &Path) -> Result<Option<Vec<u8>>> {
    let options = parse_options().read_properties(false).read_cover_art(true);
    let tagged = read_parsed(path, options, Listing::Skip)?.tagged;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    Ok(tag.and_then(cover).map(|p| p.data().to_vec()))
}

fn embedded_art(tag: &Tag) -> Option<EmbeddedArt> {
    let picture = cover(tag)?;
    Some(EmbeddedArt {
        hash: blake3::hash(picture.data()).to_hex().to_string(),
        mime: picture.mime_type().map(|m| m.as_str().to_owned()),
    })
}

#[cfg(test)]
#[path = "tests/tags_test.rs"]
mod tests;
