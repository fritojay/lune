//! Decodes one track after another into the output's rate and channels. Each
//! [`Source::next_chunk`] decodes a packet of the file, which the
//! [`Converter`] turns into audio for the [`RingWriter`].

use std::time::Duration;

use super::convert::Converter;
use super::ring_writer::RingWriter;
use super::source::Source;
use crate::output::OutputSpec;
use crate::queue::{EntryId, QueueEntry};
use crate::timeline::Boundary;

pub(super) struct TrackDecoder {
    spec: OutputSpec,
    converter: Converter,
    /// Timeline frame of the converter's output index 0.
    converter_base: u64,
    current: Option<Current>,
}

pub(super) struct Current {
    pub(super) entry: QueueEntry,
    source: Source,
    /// Whether it has produced audio, and so its [`Boundary`].
    pub(super) started: bool,
    /// Track position of its first frame (non-zero after a seek).
    pub(super) offset: Duration,
    pub(super) playthrough: u64,
}

/// What [`TrackDecoder::decode`] did.
#[derive(Default)]
pub(super) struct Decoded {
    /// Where the track starts, with its first audio.
    pub(super) started: Option<Boundary>,
    /// The track is over, or can't be read any further.
    pub(super) ended: bool,
}

impl TrackDecoder {
    pub(super) fn new(spec: OutputSpec) -> Self {
        Self {
            spec,
            converter: Converter::new(spec.rate, spec.channels),
            converter_base: 0,
            current: None,
        }
    }

    pub(super) fn current(&self) -> Option<&Current> {
        self.current.as_ref()
    }

    /// Decodes `source` from now on, which is at `offset`.
    pub(super) fn begin(
        &mut self,
        entry: QueueEntry,
        source: Source,
        offset: Duration,
        playthrough: u64,
    ) {
        self.current = Some(Current {
            entry,
            source,
            started: false,
            offset,
            playthrough,
        });
    }

    /// Stops decoding the current track, keeping what it has produced.
    pub(super) fn end_track(&mut self) -> Option<EntryId> {
        self.current.take().map(|current| current.entry.id)
    }

    /// Stops decoding the current track, and returns its source if it is
    /// `id`, to seek in instead of opening it again.
    pub(super) fn take_source(&mut self, id: EntryId) -> Option<Source> {
        let current = self.current.take()?;
        (current.entry.id == id).then_some(current.source)
    }

    /// Drops the current track and what the converter holds. The next audio
    /// follows what is in `out`.
    pub(super) fn reset(&mut self, out: &RingWriter) {
        self.converter = Converter::new(self.spec.rate, self.spec.channels);
        self.converter_base = out.end();
        self.current = None;
    }

    /// Discards what was decoded from the track start `from` on. The
    /// converter may still hold the end of the track before it, which is
    /// flushed out.
    pub(super) fn cut(&mut self, from: u64, out: &mut RingWriter) {
        out.discard_from(from);
        if let Some(target) = from.checked_sub(self.converter_base)
            && let Err(err) = self.converter.finish_at(target, out.pending())
        {
            tracing::warn!(err = %err, "resampler flush failed");
        }
        self.reset(out);
    }

    /// Flushes the end of the last track out of the converter.
    pub(super) fn finish(&mut self, out: &mut RingWriter) {
        if let Err(err) = self.converter.finish(out.pending()) {
            tracing::warn!(err = %err, "resampler flush failed");
        }
    }

    /// Decodes the current track's next packet, if there is a track.
    pub(super) fn decode(&mut self, out: &mut RingWriter) -> Decoded {
        let mut decoded = Decoded::default();
        let Some(current) = self.current.as_mut() else {
            return decoded;
        };
        let duration = current.source.duration();
        let chunk = match current.source.next_chunk() {
            Ok(Some(chunk)) if chunk.samples.is_empty() => return decoded,
            Ok(Some(chunk)) => chunk,
            Ok(None) => {
                decoded.ended = true;
                return decoded;
            }
            Err(err) => {
                tracing::warn!(err = %err, "decode failed; skipping to the next track");
                decoded.ended = true;
                return decoded;
            }
        };
        let index = match self
            .converter
            .prepare(chunk.rate, chunk.channels, out.pending())
        {
            Ok(index) => index,
            Err(err) => {
                tracing::error!(err = %err, "cannot convert audio; skipping track");
                decoded.ended = true;
                return decoded;
            }
        };
        if !current.started {
            current.started = true;
            self.converter.track_starts_at(index);
            decoded.started = Some(Boundary {
                start: self.converter_base + index,
                entry: current.entry.clone(),
                offset: current.offset,
                duration,
                playthrough: current.playthrough,
            });
        }
        if let Err(err) = self
            .converter
            .process(chunk.samples, current.entry.gain, out.pending())
        {
            tracing::error!(err = %err, "cannot convert audio; skipping track");
            decoded.ended = true;
        }
        decoded
    }
}
