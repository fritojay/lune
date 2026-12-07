//! Recovers ID3v2 tags that lofty rejects but other readers accept, by
//! repairing a copy of the tag in memory. The file itself is only read.

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::error::FileParseError;
use lofty::id3::v2::{
    FrameFlags, FrameId, Id3v2Version, TextInformationFrame, TimestampFrame, UrlLinkFrame,
    upgrade_v3,
};
use lofty::probe::Probe;

use crate::tags::{Listing, PARSING_MODE, Parsed, parse};

const HEADER_LEN: usize = 10;
const FRAME_HEADER_LEN: usize = 10;
const UNSYNCHRONISATION: u8 = 0x80;
pub(crate) const EXTENDED_HEADER: u8 = 0x40;
const FOOTER: u8 = 0x10;
const LATIN1: u8 = 0;
const UTF16_WITH_BOM: u8 = 1;
const UTF16_BE: u8 = 2;

/// Reads `path` with its tag repaired, for when lofty can't read the file
/// itself. `None` when there is nothing to repair. An error is what the
/// repair left unreadable, which is the cause worth reporting rather than the
/// one it fixed. Only the tag is read into memory.
pub(crate) fn read_repaired(
    path: &Path,
    options: ParseOptions,
    listing: Listing,
) -> Option<Result<Parsed, FileParseError>> {
    let mut file = File::open(path).ok()?;
    let mut header = [0; HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    let tag_len = tag_len(&header)?;
    let mut tag = header.to_vec();
    // `take` rather than a buffer of `tag_len`: a size that runs past the end
    // of the file allocates no more than the file holds.
    (&mut file)
        .take(u64::try_from(tag_len - HEADER_LEN).ok()?)
        .read_to_end(&mut tag)
        .ok()?;
    let repaired = repair(&tag)?;
    let probe = Probe::new(BufReader::new(Spliced::new(repaired, file)))
        .options(options)
        .guess_file_type()
        .ok()?;
    let file_type = probe.file_type();
    let parsed = parse(&mut probe.into_inner(), file_type, options, listing);
    if parsed.is_ok() {
        tracing::debug!(path = %path.display(), "read tags after repairing the ID3v2 tag");
    }
    Some(parsed)
}

/// The length of the ID3v2.3 or 2.4 tag `header` starts, header included,
/// when it's one [`repair`] can rewrite: not with tag-wide
/// unsynchronisation or a footer, and not ID3v2.3 with an extended header,
/// which lofty 0.25 misreads as the 2.4 layout and so reads no frames from
/// (a repair could never help).
fn tag_len(header: &[u8]) -> Option<usize> {
    let [b'I', b'D', b'3', major @ (3 | 4), _, flags, a, b, c, d] = *header.get(..HEADER_LEN)?
    else {
        return None;
    };
    if flags & (UNSYNCHRONISATION | FOOTER) != 0 || (major == 3 && flags & EXTENDED_HEADER != 0) {
        return None;
    }
    HEADER_LEN.checked_add(usize::try_from(syncsafe([a, b, c, d])?).ok()?)
}

/// The ID3v2 tag at the start of `file`, with each text, timestamp, or URL
/// frame that lofty can't read rewritten (see [`repaired_body`]) or dropped.
/// Lofty rejects the whole tag over one such frame. The dropped bytes become
/// padding, so the tag keeps its size and the audio its offset. `None` when
/// no frame needs it, or the tag is one this doesn't rewrite (see
/// [`tag_len`]).
pub(crate) fn repair(file: &[u8]) -> Option<Vec<u8>> {
    let tag_end = tag_len(file)?;
    let tag = file.get(..tag_end)?;
    let major = tag[3];
    let frame_size = |bytes: [u8; 4]| match major {
        3 => Some(u32::from_be_bytes(bytes)),
        _ => syncsafe(bytes),
    };

    let mut pos = HEADER_LEN;
    if tag[5] & EXTENDED_HEADER != 0 {
        // Only ID3v2.4 gets here; its size counts the size field itself.
        pos = pos.checked_add(usize::try_from(syncsafe(size_at(tag, pos)?)?).ok()?)?;
    }

    let mut out = Vec::with_capacity(tag_end);
    out.extend_from_slice(tag.get(..pos)?);
    let mut repaired = false;
    while let Some(frame_header) = tag.get(pos..pos + FRAME_HEADER_LEN)
        && frame_header[0] != 0
    {
        let size = usize::try_from(frame_size(size_at(frame_header, 4)?)?).ok()?;
        let body_start = pos + FRAME_HEADER_LEN;
        let body = tag.get(body_start..body_start.checked_add(size)?)?;
        pos = body_start + size;
        let new_body = repaired_body(major, frame_header, body);
        repaired |= new_body.as_deref() != Some(body);
        let Some(body) = new_body else {
            continue;
        };
        let new_size = u32::try_from(body.len()).ok()?;
        out.extend_from_slice(&frame_header[..4]);
        out.extend_from_slice(&match major {
            3 => new_size.to_be_bytes(),
            _ => to_syncsafe(new_size),
        });
        out.extend_from_slice(&frame_header[8..]);
        out.extend_from_slice(&body);
    }
    if !repaired || out.len() > tag_end {
        return None;
    }
    out.resize(tag_end, 0);
    Some(out)
}

/// `body` as lofty can read it, or `None` to drop the frame. Tried in turn:
/// the body itself; without the leftover byte of an odd-length UTF-16 body
/// (some taggers write a 3-byte null terminator); and only its first value,
/// as Latin-1, for a multi-value ID3v2.3 TYER and for a WFED written as a
/// text frame, as iTunes does (lofty reads WFED as a URL frame).
fn repaired_body<'a>(major: u8, header: &[u8], body: &'a [u8]) -> Option<Cow<'a, [u8]>> {
    let Some(kind) = LoftyFrame::of(major, header) else {
        return Some(Cow::Borrowed(body));
    };
    let trimmed = match body {
        [UTF16_WITH_BOM | UTF16_BE, text @ ..] if text.len() % 2 == 1 => &body[..body.len() - 1],
        _ => body,
    };
    [Cow::Borrowed(body), Cow::Borrowed(trimmed)]
        .into_iter()
        .chain(kind.first_value(trimmed).map(Cow::Owned))
        .find(|candidate| kind.reads(candidate))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Parser {
    Text,
    Timestamp,
    Url,
}

/// A frame as lofty's tag reader parses it, for the frame kinds a repair
/// rewrites.
struct LoftyFrame {
    id: FrameId<'static>,
    version: Id3v2Version,
    parser: Parser,
}

impl LoftyFrame {
    /// `None` for frames lofty parses some other way, and for frames with
    /// format flags (compression, encryption, unsynchronisation), which a
    /// repair leaves alone.
    fn of(major: u8, header: &[u8]) -> Option<Self> {
        if header[9] != 0 {
            return None;
        }
        let id = std::str::from_utf8(&header[..4]).ok()?;
        // Lofty upgrades ID3v2.3 IDs before choosing a parser, with the
        // implicit conversions `tags::parse_options` turns on: TYER becomes
        // TDRC, a timestamp.
        let (id, version) = match major {
            3 => (upgrade_v3(id).unwrap_or(id), Id3v2Version::V3),
            _ => (id, Id3v2Version::V4),
        };
        // The same dispatch as lofty 0.25's `parse_content`
        // (`id3/v2/frame/content.rs`): check it again when lofty is updated.
        let parser = match id {
            "TXXX" | "WXXX" | "TIPL" | "TMCL" => return None,
            "TDEN" | "TDOR" | "TDRC" | "TDRL" | "TDTG" => Parser::Timestamp,
            "GRP1" | "MVNM" | "MVIN" => Parser::Text,
            _ if id.starts_with('T') => Parser::Text,
            _ if id.starts_with('W') => Parser::Url,
            _ => return None,
        };
        Some(Self {
            id: FrameId::new(id.to_owned()).ok()?,
            version,
            parser,
        })
    }

    /// Whether lofty's tag reader gets past `body`: it parses, and lofty
    /// reads all of it. Lofty doesn't skip what a parser leaves unread, so it
    /// would read the next frame from the middle of this one.
    fn reads(&self, body: &[u8]) -> bool {
        let mut rest = body;
        let flags = FrameFlags::default();
        let id = self.id.clone();
        let parsed = match self.parser {
            Parser::Text => {
                TextInformationFrame::parse(&mut rest, PARSING_MODE, id, flags, self.version).map(|f| f.is_some())
            }
            Parser::Timestamp => {
                TimestampFrame::parse(&mut rest, PARSING_MODE, id, flags).map(|f| f.is_some())
            }
            Parser::Url => UrlLinkFrame::parse(&mut rest, PARSING_MODE, id, flags).map(|f| f.is_some()),
        };
        // A frame that parses to nothing is skipped whole.
        matches!(parsed, Ok(false)) || (parsed.is_ok() && rest.is_empty())
    }

    /// The first value of `body` read as a text frame, as a Latin-1 body of
    /// this frame's kind. `None` when it isn't text, or isn't Latin-1.
    fn first_value(&self, body: &[u8]) -> Option<Vec<u8>> {
        if self.parser == Parser::Text {
            return None;
        }
        let mut rest = body;
        let text = TextInformationFrame::parse(
            &mut rest, 
            PARSING_MODE,
            self.id.clone(),
            FrameFlags::default(),
            self.version,
        )
        .ok()??;
        let first = text.value.split('\0').next()?;
        let latin1 = first.chars().map(|c| u8::try_from(c).ok());
        match self.parser {
            Parser::Url => latin1.collect(),
            _ => std::iter::once(Some(LATIN1)).chain(latin1).collect(),
        }
    }
}

/// `file` read with its first `head.len()` bytes replaced by `head`. `file`
/// is kept at `max(pos, head.len())`, so reads past the head need no seek.
struct Spliced {
    head: Vec<u8>,
    file: File,
    pos: u64,
}

impl Spliced {
    /// `file` must be at `head.len()`.
    fn new(head: Vec<u8>, file: File) -> Self {
        Self { head, file, pos: 0 }
    }

    fn head_len(&self) -> u64 {
        u64::try_from(self.head.len()).unwrap_or(u64::MAX)
    }
}

impl Read for Spliced {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let in_head = usize::try_from(self.pos)
            .ok()
            .and_then(|pos| self.head.get(pos..))
            .filter(|rest| !rest.is_empty());
        let n = match in_head {
            Some(rest) => {
                let n = rest.len().min(buf.len());
                buf[..n].copy_from_slice(&rest[..n]);
                n
            }
            None => self.file.read(buf)?,
        };
        self.pos += u64::try_from(n).unwrap_or(u64::MAX);
        Ok(n)
    }
}

impl Seek for Spliced {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        // The head is as long as the bytes it replaces, so the file's end is
        // this reader's end.
        let pos = match from {
            SeekFrom::Start(pos) => pos,
            SeekFrom::End(_) => self.file.seek(from)?,
            SeekFrom::Current(by) => self.pos.checked_add_signed(by).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek before the start")
            })?,
        };
        self.file.seek(SeekFrom::Start(pos.max(self.head_len())))?;
        self.pos = pos;
        Ok(pos)
    }
}

fn size_at(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok()
}

fn syncsafe(bytes: [u8; 4]) -> Option<u32> {
    bytes
        .iter()
        .try_fold(0u32, |n, &b| (b < 0x80).then_some((n << 7) | u32::from(b)))
}

/// `n` must fit in 28 bits; callers pass a size no larger than one read with
/// [`syncsafe`].
pub(crate) fn to_syncsafe(n: u32) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((n >> shift) & 0x7f) as u8)
}

#[cfg(test)]
#[path = "tests/id3_repair_test.rs"]
mod tests;
