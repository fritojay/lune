//! The thread that keeps the audio output buffer (the ring) full. The
//! [`Sequencer`] opens the track to decode, the [`TrackDecoder`] decodes it,
//! and the [`RingWriter`] puts the audio into the ring. When a track ends, the
//! next one is decoded straight into the same ring, so it is pre-buffered
//! behind the current one and the output stream never stops (gapless). With
//! gapless off, it waits for the ring to play out first.

mod convert;
mod mp4_gapless;
mod ring_writer;
mod sequencer;
mod source;
mod track_decoder;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtrb::Producer;

use self::ring_writer::RingWriter;
use self::sequencer::{Mismatch, Opening, Sequencer};
use self::source::Source;
use self::track_decoder::TrackDecoder;
use crate::output::{DiscardRange, OutputSpec, Shared, Waker};
use crate::queue::{EntryId, PlayQueue, QueueEntry};
use crate::timeline::{Timeline, lock};
use crate::units::frames_to_duration;

#[cfg(test)]
pub(crate) use self::convert::PANIC_TEST_RATE;

/// Commands still wake it at once; this only paces refilling, which the
/// ring's seconds of audio leave plenty of time for, and the check for the
/// end of a track playing out, so a capture faster than real time isn't
/// kept waiting.
const RING_FULL_WAIT: Duration = Duration::from_millis(100);
const PREVIOUS_RESTART_AFTER: Duration = Duration::from_secs(3);

pub(crate) enum Command {
    Play(QueueEntry, Duration),
    Stop,
    Seek(Duration),
    Next,
    Previous,
    QueueChanged,
    Regain,
    SetGapless(bool),
    /// Playback was unpaused: a track playing out, waited on without a
    /// timeout while paused, can end now.
    Resumed,
    Shutdown,
}

/// How the handler loop waits for a command before its next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// It has work: only takes a command already sent.
    Poll,
    /// A track plays out of the ring: up to this long, as it may be done
    /// by then.
    For(Duration),
    /// The ring is full: up to [`RING_FULL_WAIT`], for room in it.
    ForRoom,
    /// Nothing to do until a command comes.
    UntilCommand,
}

struct Playing {
    entry: QueueEntry,
    position: Duration,
    playthrough: u64,
}

pub(crate) struct AudioOutputBufferHandler {
    sequencer: Sequencer,
    decoder: TrackDecoder,
    ring: RingWriter,
    shared: Arc<Shared>,
    timeline: Arc<Mutex<Timeline>>,
    spec: OutputSpec,
    commands: Receiver<Command>,
    /// Playthroughs started so far; each new one gets the next number.
    playthroughs: u64,
    gapless: bool,
    /// With gapless off, the entry whose audio is all decoded: the next one
    /// opens once the ring has played it out.
    ended: Option<EntryId>,
    /// Of [`Shared::underruns`], those logged.
    logged_underruns: u64,
}

impl AudioOutputBufferHandler {
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles, each set up by the player"
    )]
    pub(crate) fn new(
        queue: Arc<dyn PlayQueue>,
        shared: Arc<Shared>,
        timeline: Arc<Mutex<Timeline>>,
        spec: OutputSpec,
        ring: Producer<f32>,
        discard_ring: Producer<DiscardRange>,
        commands: Receiver<Command>,
        wake: Waker,
        gapless: bool,
    ) -> Self {
        Self {
            sequencer: Sequencer::new(queue),
            decoder: TrackDecoder::new(spec),
            ring: RingWriter::new(spec.channels, Arc::clone(&shared), ring, discard_ring, wake),
            shared,
            timeline,
            spec,
            commands,
            playthroughs: 0,
            gapless,
            ended: None,
            logged_underruns: 0,
        }
    }

    pub(crate) fn run(mut self) {
        let mut wait = self.wait();
        while let Ok(command) = self.receive(wait) {
            match self.step(command) {
                Some(next) => wait = next,
                None => return,
            }
        }
    }

    /// The next command, or `None` if none came within `wait`. Fails once
    /// the player is gone.
    fn receive(&self, wait: Wait) -> Result<Option<Command>, RecvError> {
        let timeout = match wait {
            Wait::Poll => Duration::ZERO,
            Wait::For(wait) => wait,
            Wait::ForRoom => RING_FULL_WAIT,
            Wait::UntilCommand => return self.commands.recv().map(Some),
        };
        match self.commands.recv_timeout(timeout) {
            Ok(command) => Ok(Some(command)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(RecvError),
        }
    }

    /// Handles `command`, or without one fills the ring, so controls stay
    /// responsive. Returns how to wait before the next step, or `None` on
    /// shutdown.
    fn step(&mut self, command: Option<Command>) -> Option<Wait> {
        let has_room = match command {
            Some(command) => {
                if !self.handle(command) {
                    return None;
                }
                true
            }
            None => self.fill_ring(),
        };
        self.update_expecting_data();
        let wait = if has_room { self.wait() } else { Wait::ForRoom };
        // Once it has caught up, so a dropout is logged once, not for each
        // callback it lasts.
        if wait != Wait::Poll {
            self.log_underruns();
        }
        Some(wait)
    }

    /// Pushes the audio waiting for room, then makes more. Returns false if
    /// the ring is full.
    fn fill_ring(&mut self) -> bool {
        self.ring.push();
        if self.ring.has_pending() {
            return false;
        }
        self.work();
        true
    }

    fn has_work(&self) -> bool {
        self.decoder.current().is_some()
            || self.ring.has_pending()
            || self.sequencer.is_unfinished()
            || self.ended.is_some()
    }

    /// With gapless off, the playing track's audio is all in the ring.
    fn playing_out(&self) -> bool {
        self.ended.is_some() && !self.ring.has_pending()
    }

    /// The gap after a track has played out is silence on purpose, not an
    /// underrun; running out while its last audio still waits to be pushed is.
    fn update_expecting_data(&self) {
        let expecting = self.has_work() && !self.ring.refilling() && !self.playing_out();
        self.shared
            .expecting_data
            .store(expecting, Ordering::Release);
    }

    /// The callback only counts underruns, as it must not log.
    fn log_underruns(&mut self) {
        let underruns = self.shared.underruns.load(Ordering::Relaxed);
        if underruns != self.logged_underruns {
            tracing::warn!(
                buffers = underruns - self.logged_underruns,
                "playback ran out of audio"
            );
            self.logged_underruns = underruns;
        }
    }

    /// While paused, a track playing out can't end before
    /// [`Command::Resumed`].
    fn wait(&self) -> Wait {
        if !self.has_work() {
            return Wait::UntilCommand;
        }
        let left = self.ring.unplayed_frames();
        if !self.playing_out() || left == 0 {
            return Wait::Poll;
        }
        if self.shared.holding() {
            return Wait::UntilCommand;
        }
        Wait::For(frames_to_duration(left, self.spec.rate).min(RING_FULL_WAIT))
    }

    fn work(&mut self) {
        if let Some(ended) = self.ended {
            if self.ring.unplayed_frames() == 0 {
                self.ended = None;
                self.ring.expect_gap();
                let next = self.sequencer.next_after(ended);
                self.start_entry(next);
            }
            return;
        }
        match self.sequencer.resume() {
            Some(opening) => self.start(opening),
            None => self.decode(),
        }
    }

    /// Returns false on shutdown.
    fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Shutdown => return false,
            Command::Play(entry, position) => {
                self.discard_all();
                self.shared.play_taken();
                if position.is_zero() {
                    self.start_entry(Some(entry));
                } else {
                    let playthrough = self.new_playthrough();
                    self.seek(entry, position, playthrough);
                }
                self.shared.starting.store(false, Ordering::Release);
            }
            Command::Stop => {
                self.discard_all();
                lock(&self.timeline).end = Some(self.ring.end());
            }
            Command::Seek(position) => {
                if let Some(playing) = self.playing() {
                    self.seek(playing.entry, position, playing.playthrough);
                }
            }
            Command::Next => {
                if let Some(Playing { entry, .. }) = self.playing() {
                    match self.sequencer.skip_after(entry.id) {
                        Some(next) => {
                            self.discard_all();
                            self.start_entry(Some(next));
                        }
                        None => {
                            self.discard_all();
                            lock(&self.timeline).end = Some(self.ring.end());
                        }
                    }
                }
            }
            Command::Previous => {
                if let Some(playing) = self.playing() {
                    let previous = (playing.position <= PREVIOUS_RESTART_AFTER)
                        .then(|| self.sequencer.open_previous(playing.entry.id))
                        .flatten();
                    match previous {
                        Some((prev, source)) => {
                            self.discard_all();
                            self.begin(prev, source);
                        }
                        None => self.seek(playing.entry, Duration::ZERO, playing.playthrough),
                    }
                }
            }
            Command::QueueChanged => {
                self.sequencer.restart_lap();
                self.revalidate_next();
            }
            Command::Regain => {
                let regained = self.playing().and_then(|playing| {
                    self.sequencer
                        .entry(playing.entry.id)
                        .filter(|entry| *entry != playing.entry)
                        .map(|entry| (entry, playing))
                });
                match regained {
                    Some((entry, playing)) => {
                        self.seek(entry, playing.position, playing.playthrough);
                    }
                    None => {
                        self.sequencer.restart_lap();
                        self.revalidate_next();
                    }
                }
            }
            Command::SetGapless(gapless) => self.gapless = gapless,
            Command::Resumed => {}
        }
        true
    }

    fn playing(&self) -> Option<Playing> {
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let timeline = lock(&self.timeline);
        if timeline.end.is_some_and(|end| consumed >= end) {
            return None;
        }
        match timeline
            .playing(consumed)
            .and_then(|i| timeline.boundaries.get(i))
        {
            Some(b) => Some(Playing {
                entry: b.entry.clone(),
                position: b.offset
                    + frames_to_duration(consumed.saturating_sub(b.start), self.spec.rate),
                playthrough: b.playthrough,
            }),
            // Started but no audio yet (e.g. just after Play).
            None => self.decoder.current().map(|c| Playing {
                entry: c.entry.clone(),
                position: c.offset,
                playthrough: c.playthrough,
            }),
        }
    }

    fn new_playthrough(&mut self) -> u64 {
        self.playthroughs += 1;
        self.playthroughs
    }

    /// A seek stays in `playthrough`, unless it is the start of a new one.
    fn seek(&mut self, entry: QueueEntry, position: Duration, playthrough: u64) {
        let reuse = self.decoder.take_source(entry.id);
        self.discard_all();
        let source = match reuse {
            Some(source) => Ok(source),
            None => Source::open(&entry.path),
        };
        match source.and_then(|mut s| s.seek(position).map(|at| (s, at))) {
            Ok((source, offset)) => self.decoder.begin(entry, source, offset, playthrough),
            Err(err) => {
                tracing::warn!(err = %err, "seek failed; skipping to the next track");
                let next = self.sequencer.skip_after(entry.id);
                self.start_entry(next);
            }
        }
    }

    fn discard_all(&mut self) {
        self.ring.discard_all();
        self.decoder.reset(&self.ring);
        self.sequencer.reset();
        self.ended = None;
        let mut timeline = lock(&self.timeline);
        timeline.boundaries.clear();
        timeline.end = None;
    }

    fn begin(&mut self, entry: QueueEntry, source: Source) {
        let playthrough = self.new_playthrough();
        self.decoder
            .begin(entry, source, Duration::ZERO, playthrough);
        lock(&self.timeline).end = None;
    }

    fn start_entry(&mut self, entry: Option<QueueEntry>) {
        let opening = self.sequencer.open(entry);
        self.start(opening);
    }

    fn start(&mut self, opening: Opening) {
        match opening {
            Opening::Opened(entry, source) => self.begin(entry, source),
            Opening::Unfinished => {}
            // Playback ends once everything decoded has played.
            Opening::NoneLeft => {
                self.decoder.finish(&mut self.ring);
                lock(&self.timeline).end = Some(self.ring.end());
            }
        }
    }

    fn decode(&mut self) {
        let decoded = self.decoder.decode(&mut self.ring);
        if let Some(boundary) = decoded.started {
            let consumed = self.shared.consumed.load(Ordering::Acquire);
            let mut timeline = lock(&self.timeline);
            if let Some(playing) = timeline.playing(consumed) {
                timeline.boundaries.drain(..playing);
            }
            timeline.boundaries.push_back(boundary);
            timeline.end = None;
        }
        if decoded.ended {
            self.advance();
        }
    }

    /// Doesn't discard anything: the transition at the end of a track.
    fn advance(&mut self) {
        let ended = self.decoder.end_track();
        match ended {
            Some(id) if !self.gapless => {
                // Each track gets its own resampler stream, so its tail
                // plays out with it.
                self.decoder.finish(&mut self.ring);
                self.ended = Some(id);
            }
            _ => {
                let next = ended.and_then(|id| self.sequencer.next_after(id));
                self.start_entry(next);
            }
        }
    }

    /// After a queue edit: checks that every track buffered after the playing
    /// one (and the one being decoded) is still what the queue says comes
    /// next. At the first mismatch, discards from there and decodes the
    /// correct next track instead.
    fn revalidate_next(&mut self) {
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let (playing, buffered) = {
            let timeline = lock(&self.timeline);
            let Some(p) = timeline.playing(consumed) else {
                return;
            };
            let buffered: Vec<(u64, QueueEntry)> = timeline
                .boundaries
                .iter()
                .skip(p + 1)
                .map(|b| (b.start, b.entry.clone()))
                .collect();
            (timeline.boundaries[p].entry.id, buffered)
        };
        if let Some(Mismatch { from, next }) = self.sequencer.mismatch(playing, &buffered) {
            self.truncate_from(from, next);
            return;
        }
        let last = buffered.last().map_or(playing, |(_, entry)| entry.id);
        let expected = self.sequencer.next_after(last);
        match self.decoder.current() {
            Some(c) if c.started => {} // it's the last boundary, already checked
            Some(c) => {
                if expected.as_ref() != Some(&c.entry) {
                    self.decoder.end_track();
                    self.start_entry(expected);
                }
            }
            // The next one is asked for once the ended track has played out.
            None if self.ended.is_some() => {}
            None => {
                // Decoding had reached the end of the queue; resume if the
                // queue now has more.
                if expected.is_some() {
                    self.start_entry(expected);
                }
            }
        }
    }

    /// Drops the tracks from the one that starts at `from` on, and decodes
    /// `next` in their place.
    fn truncate_from(&mut self, from: u64, next: Option<QueueEntry>) {
        self.decoder.cut(from, &mut self.ring);
        {
            let mut timeline = lock(&self.timeline);
            timeline.boundaries.retain(|b| b.start < from);
            timeline.end = None;
        }
        self.ended = None;
        self.start_entry(next);
    }
}

#[cfg(test)]
#[path = "../tests/decode/mod_test.rs"]
mod tests;
