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
use self::sequencer::{Opening, Sequencer, open_first};
use self::source::Source;
use self::track_decoder::TrackDecoder;
use crate::output::{DiscardRange, OutputSpec, Shared, Waker};
use crate::queue::{EntryId, Event, PlayId, QueueEntry, Upcoming};
use crate::timeline::{Timeline, lock};
use crate::units::frames_to_duration;

#[cfg(test)]
pub(crate) use self::convert::PANIC_TEST_RATE;

/// Commands still wake it at once; this only paces refilling, which the
/// ring's seconds of audio leave plenty of time for, and the check for the
/// end of a track playing out, so a capture faster than real time isn't
/// kept waiting.
const RING_FULL_WAIT: Duration = Duration::from_millis(100);
/// The shortest timed wait for the next track to be heard: the output plays
/// about this much at a time, so checking more often finds nothing new.
const SHORTEST_WAIT: Duration = Duration::from_millis(5);

pub(crate) enum Command {
    Play {
        play: PlayId,
        entry: QueueEntry,
        position: Duration,
        upcoming: Upcoming,
        /// Whether it lifts a pause, once the handler takes it.
        unpause: bool,
    },
    /// Plays the first of these that can be opened, or the playing entry from
    /// its start if none can.
    Previous {
        play: PlayId,
        entries: Vec<QueueEntry>,
    },
    Stop(PlayId),
    Seek(Duration),
    SetUpcoming(Upcoming),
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
    /// A track plays out of the ring: up to this long, as it may be done, or
    /// the next one heard, by then.
    For(Duration),
    /// The ring is full: [`AudioOutputBufferHandler::until_room`].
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
    events: Box<dyn FnMut(Event) + Send>,
    /// Of the last command to play or stop.
    play: PlayId,
    /// What the last event said is heard.
    reported: (PlayId, Option<(EntryId, u64)>),
    /// Playthroughs started so far; each new one gets the next number.
    playthroughs: u64,
    gapless: bool,
    /// With gapless off, the entry whose audio is all decoded: the next one
    /// opens once the ring has played it out.
    ended: Option<QueueEntry>,
    /// Of [`Shared::underruns`], those logged.
    logged_underruns: u64,
}

impl AudioOutputBufferHandler {
    #[expect(
        clippy::too_many_arguments,
        reason = "independent handles, each set up by the player"
    )]
    pub(crate) fn new(
        shared: Arc<Shared>,
        timeline: Arc<Mutex<Timeline>>,
        spec: OutputSpec,
        ring: Producer<f32>,
        discard_ring: Producer<DiscardRange>,
        commands: Receiver<Command>,
        wake: Waker,
        events: Box<dyn FnMut(Event) + Send>,
        gapless: bool,
    ) -> Self {
        Self {
            sequencer: Sequencer::new(),
            decoder: TrackDecoder::new(spec),
            ring: RingWriter::new(spec.channels, Arc::clone(&shared), ring, discard_ring, wake),
            shared,
            timeline,
            spec,
            commands,
            events,
            play: PlayId::default(),
            reported: (PlayId::default(), None),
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
            Wait::ForRoom => self.until_room(),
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
        self.report_heard();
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

    /// Sends an event if what is heard has changed. While a track loads,
    /// what is heard isn't known yet.
    fn report_heard(&mut self) {
        let heard = {
            let consumed = self.shared.consumed.load(Ordering::Acquire);
            let timeline = lock(&self.timeline);
            if timeline.end.is_some_and(|end| consumed >= end) {
                None
            } else {
                let Some(playing) = timeline.playing(consumed) else {
                    return;
                };
                let boundary = &timeline.boundaries[playing];
                Some((boundary.entry.id, boundary.playthrough))
            }
        };
        let play = self.play;
        if (play, heard) == self.reported {
            return;
        }
        self.reported = (play, heard);
        (self.events)(match heard {
            Some((entry, playthrough)) => Event::Started {
                play,
                entry,
                playthrough,
            },
            None => Event::Ended { play },
        });
    }

    /// How long to wait with the ring full: up to [`RING_FULL_WAIT`], or less
    /// if another track is heard before, or a discard empties the ring. What
    /// plays instead must be pushed at once then, or there is a gap.
    fn until_room(&self) -> Duration {
        let discard = self
            .ring
            .until_discard()
            .map(|left| frames_to_duration(left, self.spec.rate));
        self.until_next_heard()
            .into_iter()
            .chain(discard)
            .fold(RING_FULL_WAIT, Duration::min)
            .max(SHORTEST_WAIT)
    }

    /// How long until another track may be heard, or playback ends, up to
    /// [`RING_FULL_WAIT`]. `None` while neither is coming.
    fn until_next_heard(&self) -> Option<Duration> {
        if self.shared.holding() {
            return None;
        }
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let timeline = lock(&self.timeline);
        let next = timeline
            .boundaries
            .iter()
            .map(|boundary| boundary.start)
            .chain(timeline.end)
            .find(|&at| at > consumed)?;
        let left = frames_to_duration(next - consumed, self.spec.rate);
        Some(left.clamp(SHORTEST_WAIT, RING_FULL_WAIT))
    }

    /// While paused, a track playing out can't end before
    /// [`Command::Resumed`].
    fn wait(&self) -> Wait {
        if !self.has_work() {
            return self
                .until_next_heard()
                .map_or(Wait::UntilCommand, Wait::For);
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
        if self.ended.is_some() {
            if self.ring.unplayed_frames() == 0
                && let Some(ended) = self.ended.take()
            {
                self.ring.expect_gap();
                self.start_after(&ended);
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
            Command::Play {
                play,
                entry,
                position,
                upcoming,
                unpause,
            } => {
                self.play = play;
                self.discard_all();
                self.sequencer.follow(upcoming);
                if unpause {
                    self.shared.play_taken();
                }
                if position.is_zero() {
                    let opening = self.sequencer.open(entry);
                    self.start(opening);
                } else {
                    let playthrough = self.new_playthrough();
                    self.seek(entry, position, playthrough);
                }
                if unpause {
                    self.shared.starting.store(false, Ordering::Release);
                }
            }
            Command::Stop(play) => {
                self.play = play;
                self.discard_all();
                lock(&self.timeline).end = Some(self.ring.end());
            }
            Command::Seek(position) => {
                if let Some(playing) = self.playing() {
                    self.seek(playing.entry, position, playing.playthrough);
                }
            }
            Command::Previous { play, entries } => {
                self.play = play;
                if let Some(playing) = self.playing() {
                    // Opened first, so the playing one goes on meanwhile.
                    match open_first(entries) {
                        Some((previous, source)) => {
                            self.discard_all();
                            self.sequencer.rewind(previous.id);
                            self.begin(previous, source);
                        }
                        None => self.seek(playing.entry, Duration::ZERO, playing.playthrough),
                    }
                }
            }
            Command::SetUpcoming(upcoming) => self.set_upcoming(upcoming),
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
        self.sequencer.rewind(entry.id);
        let source = match reuse {
            Some(source) => Ok(source),
            None => Source::open(&entry.path),
        };
        match source.and_then(|mut s| s.seek(position).map(|at| (s, at))) {
            Ok((source, offset)) => self.decoder.begin(entry, source, offset, playthrough),
            Err(err) => {
                tracing::warn!(err = %err, "seek failed; skipping to the next track");
                let opening = self.sequencer.open_next();
                self.start(opening);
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

    fn start_after(&mut self, ended: &QueueEntry) {
        let opening = self.sequencer.open_after(ended);
        self.start(opening);
    }

    fn start(&mut self, opening: Opening) {
        match opening {
            Opening::Opened(entry, source) => self.begin(entry, source),
            Opening::Unfinished => {}
            Opening::NeedsMore(after) => (self.events)(Event::NeedsMore { after }),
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
            self.sequencer.playable(boundary.entry.id);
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
        let Some(ended) = self.decoder.end_track() else {
            return;
        };
        // One sought to its end has no audio left, but isn't unplayable.
        if !ended.started && ended.offset.is_zero() {
            self.sequencer.unplayable(ended.entry.id);
        }
        if self.gapless {
            self.start_after(&ended.entry);
        } else {
            // Each track gets its own resampler stream, so its tail plays
            // out with it.
            self.decoder.finish(&mut self.ring);
            self.ended = Some(ended.entry);
        }
    }

    /// Checks that every track buffered after the playing one (and the one
    /// being decoded) is still what comes next. At the first that isn't,
    /// discards from there and decodes the right one instead. A playing entry
    /// whose gain changed is decoded again from where it is heard.
    ///
    /// A list after an entry that isn't playing is out of date, as the event
    /// that says so is on its way and is answered with a new one; unless it
    /// is the list asked for.
    fn set_upcoming(&mut self, upcoming: Upcoming) {
        let playing = self.playing().filter(|p| p.entry.id == upcoming.after);
        let Some(playing) = playing else {
            if self.sequencer.asked_for(upcoming.after) {
                self.sequencer.follow(upcoming);
                let opening = self.sequencer.open_next();
                self.start(opening);
            } else {
                self.sequencer.restart_lap();
            }
            return;
        };
        self.sequencer.restart_lap();
        let gain = upcoming.gain.unwrap_or(playing.entry.gain);
        self.sequencer.follow(upcoming);
        if gain != playing.entry.gain {
            let entry = QueueEntry {
                gain,
                ..playing.entry
            };
            self.seek(entry, playing.position, playing.playthrough);
            return;
        }
        let buffered: Vec<(u64, QueueEntry)> = {
            let consumed = self.shared.consumed.load(Ordering::Acquire);
            let timeline = lock(&self.timeline);
            let Some(p) = timeline.playing(consumed) else {
                return; // still loading, with nothing buffered after it
            };
            timeline
                .boundaries
                .iter()
                .skip(p + 1)
                .map(|b| (b.start, b.entry.clone()))
                .collect()
        };
        let checked = self.sequencer.check(playing.entry, buffered);
        if let Some(from) = checked.wrong_from {
            self.truncate_from(from, &checked.last);
            return;
        }
        match self.decoder.current() {
            Some(c) if c.started => {} // it's the last one buffered
            Some(c) => {
                if !self.sequencer.goes_on_with(&checked.last, &c.entry) {
                    self.decoder.end_track();
                    self.start_after(&checked.last);
                }
            }
            // The next one is opened once the ended track has played out.
            None if self.ended.is_some() => {}
            None => self.start_after(&checked.last),
        }
    }

    /// Drops the tracks from the one that starts at `from` on, and decodes
    /// what plays after `last` in their place.
    fn truncate_from(&mut self, from: u64, last: &QueueEntry) {
        self.decoder.cut(from, &mut self.ring);
        {
            let mut timeline = lock(&self.timeline);
            timeline.boundaries.retain(|b| b.start < from);
            timeline.end = None;
        }
        self.ended = None;
        self.start_after(last);
    }
}

#[cfg(test)]
#[path = "../tests/decode/mod_test.rs"]
mod tests;
