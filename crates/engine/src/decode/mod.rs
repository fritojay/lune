//! The thread that keeps the audio output buffer (the ring) full. Each
//! [`Source::next_chunk`] decodes a packet of the file here, which the
//! [`Converter`] turns into the output's rate and channels for the ring.
//! When a track ends it asks the [`PlayQueue`] for the next entry and keeps
//! decoding straight into the same ring, so the next track is pre-buffered
//! behind the current one and the output stream never stops (gapless). With
//! gapless off, it waits for the ring to play out first.

mod convert;
mod mp4_gapless;
mod source;

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtrb::Producer;

use self::convert::Converter;
use self::source::Source;
use crate::output::{DiscardRange, OutputSpec, Shared, Waker};
use crate::queue::{EntryId, PlayQueue, QueueEntry};
use crate::timeline::{Boundary, Timeline, lock};
use crate::units::frames_to_duration;

#[cfg(test)]
pub(crate) use self::convert::PANIC_TEST_RATE;

/// Commands still wake it at once; this only paces refilling, which the
/// ring's seconds of audio leave plenty of time for, and the check for the
/// end of a track playing out, so a capture faster than real time isn't
/// kept waiting.
const RING_FULL_WAIT: Duration = Duration::from_millis(100);
const MAX_OPEN_ATTEMPTS: usize = 32;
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

struct Current {
    entry: QueueEntry,
    source: Source,
    /// Whether its boundary has been recorded (it has produced audio).
    started: bool,
    /// Track position of its first frame (non-zero after a seek).
    offset: Duration,
    playthrough: u64,
}

struct Playing {
    entry: QueueEntry,
    position: Duration,
    playthrough: u64,
}

pub(crate) struct AudioOutputBufferHandler {
    queue: Arc<dyn PlayQueue>,
    shared: Arc<Shared>,
    timeline: Arc<Mutex<Timeline>>,
    spec: OutputSpec,
    /// Audio in the output's rate and channels, for the renderer to play.
    ring: Producer<f32>,
    discard_ring: Producer<DiscardRange>,
    /// Discards that didn't fit in the ring yet (kept in order).
    pending_discards: VecDeque<DiscardRange>,
    commands: Receiver<Command>,
    /// Woken after a discard is pushed (a stream asleep while paused must
    /// still apply it, or the status keeps showing the discarded audio) and
    /// when audio first arrives after one.
    wake: Waker,
    /// Frames pushed into the ring so far (the timeline's write position).
    written: u64,
    converter: Converter,
    /// Timeline frame of the converter's output index 0.
    converter_base: u64,
    current: Option<Current>,
    /// Converted audio that didn't fit in the ring yet.
    pending: Vec<f32>,
    /// Samples at the start of `pending` already in the ring.
    pending_pushed: usize,
    /// True after a deliberate discard (play, seek, skip, stop, queue edit)
    /// until new audio reaches the ring. The silence meanwhile is expected,
    /// so it is not counted as an underrun.
    refilling: bool,
    next_track_attempt_to_play: Option<QueueEntry>,
    /// Playthroughs started so far; each new one gets the next number.
    playthroughs: u64,
    /// The first of the unplayable entries skipped in a row, so a repeating
    /// queue of them stops after one lap instead of going round forever.
    first_failed_entry: Option<EntryId>,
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
            queue,
            shared,
            timeline,
            spec,
            ring,
            discard_ring,
            pending_discards: VecDeque::new(),
            commands,
            wake,
            written: 0,
            converter: Converter::new(spec.rate, spec.channels),
            converter_base: 0,
            current: None,
            pending: Vec::new(),
            pending_pushed: 0,
            refilling: false,
            next_track_attempt_to_play: None,
            playthroughs: 0,
            first_failed_entry: None,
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
        self.flush_discards();
        self.push_pending();
        if self.pending_pushed < self.pending.len() {
            return false;
        }
        self.work();
        true
    }

    fn has_work(&self) -> bool {
        self.current.is_some()
            || self.pending_pushed < self.pending.len()
            || self.next_track_attempt_to_play.is_some()
            || self.ended.is_some()
    }

    /// With gapless off, the playing track's audio is all in the ring.
    fn playing_out(&self) -> bool {
        self.ended.is_some() && self.pending_pushed >= self.pending.len()
    }

    /// The gap after a track has played out is silence on purpose, not an
    /// underrun; running out while its last audio still waits to be pushed is.
    fn update_expecting_data(&self) {
        let expecting = self.has_work() && !self.refilling && !self.playing_out();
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

    fn unplayed_frames(&self) -> u64 {
        self.written
            .saturating_sub(self.shared.consumed.load(Ordering::Acquire))
    }

    /// While paused, a track playing out can't end before
    /// [`Command::Resumed`].
    fn wait(&self) -> Wait {
        if !self.has_work() {
            return Wait::UntilCommand;
        }
        let left = self.unplayed_frames();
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
            if self.unplayed_frames() == 0 {
                self.ended = None;
                // The output may sleep in the gap; the next track's first
                // audio must wake it.
                self.refilling = true;
                let next = self.queue.next_after(ended);
                self.start_entry(next);
            }
            return;
        }
        match self.next_track_attempt_to_play.take() {
            Some(entry) => self.start_entry(Some(entry)),
            None => self.read_one_chunk(),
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
                lock(&self.timeline).end = Some(self.written);
            }
            Command::Seek(position) => {
                if let Some(playing) = self.playing() {
                    self.seek(playing.entry, position, playing.playthrough);
                }
            }
            Command::Next => {
                if let Some(Playing { entry, .. }) = self.playing() {
                    match self.queue.skip_after(entry.id) {
                        Some(next) => {
                            self.discard_all();
                            self.start_entry(Some(next));
                        }
                        None => {
                            self.discard_all();
                            lock(&self.timeline).end = Some(self.written);
                        }
                    }
                }
            }
            Command::Previous => {
                if let Some(playing) = self.playing() {
                    let previous = (playing.position <= PREVIOUS_RESTART_AFTER)
                        .then(|| self.open_previous(playing.entry.id))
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
                // The lap's first entry may have been removed, and a lap that
                // waits for it would never end.
                self.first_failed_entry = None;
                self.revalidate_next();
            }
            Command::Regain => {
                let regained = self.playing().and_then(|playing| {
                    self.queue
                        .entry(playing.entry.id)
                        .filter(|entry| *entry != playing.entry)
                        .map(|entry| (entry, playing))
                });
                match regained {
                    Some((entry, playing)) => {
                        self.seek(entry, playing.position, playing.playthrough);
                    }
                    None => {
                        self.first_failed_entry = None;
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
            None => self.current.as_ref().map(|c| Playing {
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
        let reuse = self
            .current
            .take()
            .filter(|c| c.entry.id == entry.id)
            .map(|c| c.source);
        self.discard_all();
        let source = match reuse {
            Some(source) => Ok(source),
            None => Source::open(&entry.path),
        };
        match source.and_then(|mut s| s.seek(position).map(|at| (s, at))) {
            Ok((source, offset)) => {
                self.current = Some(Current {
                    entry,
                    source,
                    started: false,
                    offset,
                    playthrough,
                });
            }
            Err(err) => {
                tracing::warn!(err = %err, "seek failed; skipping to the next track");
                let next = self.queue.skip_after(entry.id);
                self.start_entry(next);
            }
        }
    }

    fn discard_all(&mut self) {
        self.refilling = true;
        self.queue_discard(DiscardRange {
            from: 0,
            to: self.written,
        });
        self.pending.clear();
        self.pending_pushed = 0;
        self.converter = Converter::new(self.spec.rate, self.spec.channels);
        self.converter_base = self.written;
        self.current = None;
        self.next_track_attempt_to_play = None;
        self.first_failed_entry = None;
        self.ended = None;
        let mut timeline = lock(&self.timeline);
        timeline.boundaries.clear();
        timeline.end = None;
    }

    fn begin(&mut self, entry: QueueEntry, source: Source) {
        let playthrough = self.new_playthrough();
        self.current = Some(Current {
            entry,
            source,
            started: false,
            offset: Duration::ZERO,
            playthrough,
        });
        lock(&self.timeline).end = None;
    }

    /// The nearest playable entry before `id`, opened. Unplayable ones (e.g.
    /// missing files) are skipped, up to [`MAX_OPEN_ATTEMPTS`] of them.
    fn open_previous(&self, id: EntryId) -> Option<(QueueEntry, Source)> {
        let mut entry = self.queue.previous_before(id);
        for _ in 0..MAX_OPEN_ATTEMPTS {
            let e = entry?;
            match Source::open(&e.path) {
                Ok(source) => return Some((e, source)),
                Err(err) => {
                    tracing::warn!(err = %err, "skipping unplayable track");
                    entry = self.queue.previous_before(e.id);
                }
            }
        }
        None
    }

    /// Gives up after [`MAX_OPEN_ATTEMPTS`] unplayable entries and leaves the
    /// rest to the next loop iteration, so a queue of missing files (e.g. on
    /// an unmounted drive) can't stall command handling. Unplayable entries
    /// are skipped past as a skip forward would, so a repeated one isn't
    /// tried again. With no entry left, or every one unplayable, finishes the
    /// stream.
    fn start_entry(&mut self, mut entry: Option<QueueEntry>) {
        self.next_track_attempt_to_play = None;
        let mut attempts = 0;
        while let Some(e) = entry {
            if attempts == MAX_OPEN_ATTEMPTS {
                self.next_track_attempt_to_play = Some(e);
                return;
            }
            attempts += 1;
            match Source::open(&e.path) {
                Ok(source) => {
                    self.first_failed_entry = None;
                    self.begin(e, source);
                    return;
                }
                Err(err) => {
                    tracing::warn!(err = %err, "skipping unplayable track");
                    let first = *self.first_failed_entry.get_or_insert(e.id);
                    entry = self.queue.skip_after(e.id).filter(|next| next.id != first);
                }
            }
        }
        self.first_failed_entry = None;
        // End of the queue: flush the resampler tail and mark where playback ends.
        if let Err(err) = self.converter.finish(&mut self.pending) {
            tracing::warn!(err = %err, "resampler flush failed");
        }
        let pending_frames =
            ((self.pending.len() - self.pending_pushed) / self.spec.channels) as u64;
        lock(&self.timeline).end = Some(self.written + pending_frames);
    }

    /// At the end of the track, or if it can't be read, moves on instead.
    fn read_one_chunk(&mut self) {
        let Some(current) = self.current.as_mut() else {
            return;
        };
        let duration = current.source.duration();
        match current.source.next_chunk() {
            Ok(Some(chunk)) => {
                if chunk.samples.is_empty() {
                    return;
                }
                let index =
                    match self
                        .converter
                        .prepare(chunk.rate, chunk.channels, &mut self.pending)
                    {
                        Ok(index) => index,
                        Err(err) => {
                            tracing::error!(err = %err, "cannot convert audio; skipping track");
                            self.advance();
                            return;
                        }
                    };
                if !current.started {
                    current.started = true;
                    self.converter.track_starts_at(index);
                    let consumed = self.shared.consumed.load(Ordering::Acquire);
                    let mut timeline = lock(&self.timeline);
                    if let Some(playing) = timeline.playing(consumed) {
                        timeline.boundaries.drain(..playing);
                    }
                    timeline.boundaries.push_back(Boundary {
                        start: self.converter_base + index,
                        entry: current.entry.clone(),
                        offset: current.offset,
                        duration,
                        playthrough: current.playthrough,
                    });
                    timeline.end = None;
                }
                if let Err(err) =
                    self.converter
                        .process(chunk.samples, current.entry.gain, &mut self.pending)
                {
                    tracing::error!(err = %err, "cannot convert audio; skipping track");
                    self.advance();
                }
            }
            Ok(None) => self.advance(),
            Err(err) => {
                tracing::warn!(err = %err, "decode failed; skipping to the next track");
                self.advance();
            }
        }
    }

    /// Doesn't discard anything: the transition at the end of a track.
    fn advance(&mut self) {
        let ended = self.current.take().map(|c| c.entry.id);
        match ended {
            Some(id) if !self.gapless => {
                // Each track gets its own resampler stream, so its tail
                // plays out with it.
                if let Err(err) = self.converter.finish(&mut self.pending) {
                    tracing::warn!(err = %err, "resampler flush failed");
                }
                self.ended = Some(id);
            }
            _ => {
                let next = ended.and_then(|id| self.queue.next_after(id));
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
        let (chain, playing_ix) = {
            let timeline = lock(&self.timeline);
            let Some(p) = timeline.playing(consumed) else {
                return;
            };
            let chain: Vec<(u64, QueueEntry)> = timeline
                .boundaries
                .iter()
                .map(|b| (b.start, b.entry.clone()))
                .collect();
            (chain, p)
        };

        // Whole entries are compared, so one whose gain changed is decoded again.
        let mut prev = chain[playing_ix].1.id;
        for (start, entry) in &chain[playing_ix + 1..] {
            let expected = self.queue.next_after(prev);
            if expected.as_ref() != Some(entry) {
                self.truncate_from(*start, expected);
                return;
            }
            prev = entry.id;
        }
        let expected = self.queue.next_after(prev);
        match &self.current {
            Some(c) if c.started => {} // it's the last boundary, already checked
            Some(c) => {
                if expected.as_ref() != Some(&c.entry) {
                    self.current = None;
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

    /// `from` can be past `written`: with the ring full, the end of the track
    /// before `from` may still be waiting in `pending`, or even in the resampler.
    /// Those frames are kept (and flushed); only what lies at or after `from`
    /// is dropped.
    fn truncate_from(&mut self, from: u64, next: Option<QueueEntry>) {
        self.refilling = true;
        self.queue_discard(DiscardRange {
            from,
            to: self.written,
        });
        {
            let mut timeline = lock(&self.timeline);
            timeline.boundaries.retain(|b| b.start < from);
            timeline.end = None;
        }
        let channels = self.spec.channels;
        let pending_frames = (self.pending.len() - self.pending_pushed) / channels;
        let keep = usize::try_from(from.saturating_sub(self.written))
            .unwrap_or(usize::MAX)
            .min(pending_frames);
        self.pending.drain(..self.pending_pushed);
        self.pending.truncate(keep * channels);
        self.pending_pushed = 0;
        // The resampler may still hold the end of that track; flush it out.
        if let Some(target) = from.checked_sub(self.converter_base)
            && let Err(err) = self.converter.finish_at(target, &mut self.pending)
        {
            tracing::warn!(err = %err, "resampler flush failed");
        }
        self.converter = Converter::new(self.spec.rate, self.spec.channels);
        self.converter_base = self.written + (self.pending.len() / channels) as u64;
        self.current = None;
        self.ended = None;
        self.start_entry(next);
    }

    fn queue_discard(&mut self, range: DiscardRange) {
        if range.to > range.from {
            self.pending_discards.push_back(range);
        }
        self.flush_discards();
    }

    fn flush_discards(&mut self) {
        let mut pushed = false;
        while let Some(&range) = self.pending_discards.front() {
            if self.discard_ring.push(range).is_err() {
                break; // full; retried on the next loop
            }
            self.pending_discards.pop_front();
            pushed = true;
        }
        if pushed {
            self.wake.wake();
        }
    }

    fn push_pending(&mut self) {
        let channels = self.spec.channels;
        let remaining = self.pending.len() - self.pending_pushed;
        let n = remaining.min(self.ring.slots() / channels * channels);
        if n == 0 {
            return;
        }
        if let Ok(mut chunk) = self.ring.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let src = &self.pending[self.pending_pushed..self.pending_pushed + n];
            a.copy_from_slice(&src[..a.len()]);
            b.copy_from_slice(&src[a.len()..]);
            chunk.commit_all();
            self.pending_pushed += n;
            self.written += (n / channels) as u64;
            if self.refilling {
                self.refilling = false;
                // The stream may have slept while this loaded, and a check
                // can miss audio that is all pushed between two of them.
                self.wake.wake();
            }
        }
        if self.pending_pushed == self.pending.len() {
            self.pending.clear();
            self.pending_pushed = 0;
        }
    }
}

#[cfg(test)]
#[path = "../tests/decode/mod_test.rs"]
mod tests;
