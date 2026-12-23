//! Single-threaded simulations: the test drives the output buffer handler
//! and the renderer step by step, so ring-full and mid-transition states
//! happen deterministically instead of by timing.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use rtrb::RingBuffer;

use super::sequencer::MAX_OPEN_ATTEMPTS;
use super::*;
use crate::output::Renderer;
use crate::output::Signal;
use crate::test_util::{PlayQueue, TempDir, VecQueue, upcoming_after, write_wav};
use crate::units::duration_to_frames;

const OUT_RATE: u32 = 48_000;
/// Upcoming entries told of at a time: so few that most tests run out.
const UPCOMING: usize = 3;

struct Sim {
    handler: AudioOutputBufferHandler,
    /// How the handler waits before its next step.
    wait: Wait,
    /// Frames rendered since that step, which count toward its wait.
    waited: u64,
    renderer: Renderer,
    captured: u64,
    /// Frames rendered silent between the first audio and the end.
    silence: u64,
    /// What the handler follows, told of it as the app does.
    queue: Arc<dyn PlayQueue>,
    /// The entry last played, or heard since.
    playing: EntryId,
    plays: u64,
    upcoming: usize,
    events: mpsc::Receiver<Event>,
    /// All of the events, in order.
    sent: Vec<Event>,
    _commands: mpsc::Sender<Command>,
    wakes: mpsc::Receiver<Signal>,
}

impl Sim {
    fn new(queue: Arc<dyn PlayQueue>, ring_frames: usize) -> Self {
        Self::with_gapless(queue, ring_frames, true)
    }

    fn with_gapless(queue: Arc<dyn PlayQueue>, ring_frames: usize, gapless: bool) -> Self {
        let shared = Arc::new(Shared::new());
        let (ring, samples) = RingBuffer::new(ring_frames * 2);
        let (discards_tx, discards_rx) = RingBuffer::new(64);
        let (commands, command_rx) = mpsc::channel();
        let spec = OutputSpec {
            rate: OUT_RATE,
            channels: 2,
        };
        let timeline = Arc::new(Mutex::new(Timeline::new()));
        let (wake, wakes) = Waker::detached();
        let (events_tx, events) = mpsc::channel();
        Self {
            handler: AudioOutputBufferHandler::new(
                Arc::clone(&shared),
                timeline,
                spec,
                ring,
                discards_tx,
                command_rx,
                wake,
                Box::new(move |event| events_tx.send(event).unwrap()),
                gapless,
            ),
            wait: Wait::UntilCommand,
            waited: 0,
            renderer: Renderer::new(samples, discards_rx, 2, shared),
            captured: 0,
            silence: 0,
            queue,
            playing: EntryId(0),
            plays: 0,
            upcoming: UPCOMING,
            events,
            sent: Vec::new(),
            _commands: commands,
            wakes,
        }
    }

    fn next_play(&mut self) -> PlayId {
        self.plays += 1;
        PlayId(self.plays)
    }

    fn play(&mut self, id: u64) {
        self.play_from(id, Duration::ZERO);
    }

    fn play_from(&mut self, id: u64, position: Duration) {
        self.playing = EntryId(id);
        let command = Command::Play {
            play: self.next_play(),
            entry: self.queue.entry(self.playing).unwrap(),
            position,
            upcoming: self.upcoming(self.playing),
            unpause: true,
        };
        self.command(command);
    }

    fn stop(&mut self) {
        let play = self.next_play();
        self.command(Command::Stop(play));
    }

    fn previous(&mut self) {
        let before = |entry: &QueueEntry| self.queue.previous_before(entry.id);
        let entries = std::iter::successors(self.queue.previous_before(self.playing), before)
            .take(MAX_OPEN_ATTEMPTS)
            .collect();
        let play = self.next_play();
        self.command(Command::Previous { play, entries });
    }

    fn upcoming(&self, after: EntryId) -> Upcoming {
        upcoming_after(&*self.queue, after, self.upcoming)
    }

    /// After an edit of the queue.
    fn queue_changed(&mut self) {
        let upcoming = self.upcoming(self.playing);
        self.command(Command::SetUpcoming(upcoming));
    }

    fn answer_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.sent.push(event);
            match event {
                Event::Started { play, entry, .. } if play == PlayId(self.plays) => {
                    self.playing = entry;
                    self.queue_changed();
                }
                Event::NeedsMore { after } => {
                    let upcoming = self.upcoming(after);
                    self.command(Command::SetUpcoming(upcoming));
                }
                Event::Started { .. } | Event::Ended { .. } => {}
            }
        }
    }

    fn command(&mut self, command: Command) {
        self.step(Some(command));
    }

    /// One step without a command, after the wait the last one asked for,
    /// which passes as the output would meanwhile: a track playing out plays
    /// the rest of it. The test renders to make room in a full ring.
    fn pump(&mut self) {
        match self.wait {
            Wait::Poll | Wait::ForRoom => {}
            Wait::For(wait) => {
                let left = duration_to_frames(wait, OUT_RATE).saturating_sub(self.waited);
                self.render(usize::try_from(left).unwrap());
            }
            Wait::UntilCommand => return,
        }
        self.step(None);
    }

    fn step(&mut self, command: Option<Command>) {
        self.wait = self.handler.step(command).expect("not a shutdown");
        self.waited = 0;
        self.answer_events();
    }

    /// Returns the frames that came from the ring.
    fn render(&mut self, frames: usize) -> usize {
        let mut buf = vec![0.0; frames * 2];
        let got = self.renderer.render(&mut buf);
        let started = self.captured > 0;
        self.captured += got as u64;
        self.waited += frames as u64;
        if started && !self.finished() {
            self.silence += (frames - got) as u64;
        }
        got
    }

    fn finished(&self) -> bool {
        !self.handler.has_work() && self.renderer.available_frames() == 0
    }

    fn run_to_end(&mut self) {
        for _ in 0..1_000_000 {
            if self.finished() {
                return;
            }
            self.pump();
            self.render(256);
        }
        panic!("simulation did not finish");
    }
}

fn out_frames(frames: u64) -> u64 {
    (frames * u64::from(OUT_RATE) + 22_050) / 44_100
}

/// A queue edit that drops the pre-buffered next track while the playing
/// track's last frames are still waiting (in `out` or in the resampler)
/// must not cut those frames. The lengths put the track's end at
/// different points of the resampler's chunk and filter delay.
#[test]
fn a_queue_edit_keeps_the_end_of_the_playing_track() {
    for a_len in [3_000, 4_500, 6_000, 7_777, 10_000, 15_000] {
        let dir = TempDir::new();
        let (a, b, c) = (dir.join("a.wav"), dir.join("b.wav"), dir.join("c.wav"));
        write_wav(&a, 44_100, 2, 0, a_len);
        write_wav(&b, 44_100, 2, 0, 9_000);
        write_wav(&c, 44_100, 2, 0, 7_000);
        let queue = Arc::new(VecQueue::from_paths([a, b, c.clone()]));
        let mut sim = Sim::new(queue.clone(), 4096);
        let first = queue.first().unwrap();
        sim.play(0);

        // Advance until B has a boundary, rendering only a trickle so the
        // ring stays nearly full.
        let mut reached = false;
        for _ in 0..100_000 {
            let tl = lock(&sim.handler.timeline);
            if tl.boundaries.len() == 2 {
                let consumed = sim.renderer.shared().consumed.load(Ordering::Acquire);
                let written = consumed + sim.handler.ring.unplayed_frames();
                reached = written < tl.boundaries[1].start;
                break;
            }
            drop(tl);
            sim.pump();
            sim.render(16);
        }
        assert!(reached, "setup ({a_len}): A's tail was already in the ring");

        queue.set(vec![first, QueueEntry::new(EntryId(2), c)]);
        sim.queue_changed();
        sim.run_to_end();

        let want = out_frames(a_len) + out_frames(7_000);
        assert_eq!(sim.captured, want, "A = {a_len} frames");
    }
}

/// A 44.1k -> 96k -> 48k sequence plays at the exact total
/// length (each rate change flushes the previous stream exactly), and
/// consecutive same-rate tracks share one stream.
#[test]
fn mixed_rates_play_at_the_exact_total_length() {
    let dir = TempDir::new();
    let tracks = [
        (44_100, 30_001),
        (44_100, 12_345),
        (96_000, 50_000),
        (48_000, 20_000),
    ];
    let paths: Vec<_> = tracks
        .iter()
        .enumerate()
        .map(|(i, &(rate, frames))| {
            let p = dir.join(&format!("{i}.wav"));
            write_wav(&p, rate, 2, 0, frames);
            p
        })
        .collect();
    let queue = Arc::new(VecQueue::from_paths(paths));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play(0);
    sim.run_to_end();
    // Same-rate neighbours share a stream, so round per stream.
    let stream = |rate: u64, frames: u64| (frames * u64::from(OUT_RATE) + rate / 2) / rate;
    let want = stream(44_100, 30_001 + 12_345) + stream(96_000, 50_000) + 20_000;
    assert_eq!(sim.captured, want);
}

#[test]
fn skipping_many_unplayable_entries_yields_between_batches() {
    let dir = TempDir::new();
    let good = dir.join("good.wav");
    write_wav(&good, OUT_RATE, 2, 0, 1000);
    let mut paths: Vec<_> = (0..100)
        .map(|i| dir.join(&format!("missing-{i}.wav")))
        .collect();
    paths.push(good);
    let queue = Arc::new(VecQueue::from_paths(paths));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.upcoming = MAX_OPEN_ATTEMPTS + 1;
    sim.play(0);
    assert!(sim.handler.sequencer.is_unfinished());
    sim.run_to_end();
    assert_eq!(sim.captured, 1000);
}

fn current_id(sim: &Sim) -> Option<EntryId> {
    sim.handler.decoder.current().map(|c| c.entry.id)
}

#[test]
fn previous_skips_unplayable_entries_back_to_a_playable_one() {
    let dir = TempDir::new();
    let first = dir.join("first.wav");
    let last = dir.join("last.wav");
    write_wav(&first, OUT_RATE, 2, 0, 1000);
    write_wav(&last, OUT_RATE, 2, 0, 1000);
    let queue = Arc::new(VecQueue::from_paths([
        first,
        dir.join("missing-1.wav"),
        dir.join("missing-2.wav"),
        last,
    ]));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play(3);
    sim.previous();
    assert_eq!(current_id(&sim), Some(EntryId(0)));
}

#[test]
fn previous_restarts_the_track_when_only_unplayable_entries_precede_it() {
    let dir = TempDir::new();
    let last = dir.join("last.wav");
    write_wav(&last, OUT_RATE, 2, 0, 1000);
    let queue = Arc::new(VecQueue::from_paths([dir.join("missing.wav"), last]));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play(1);
    sim.previous();
    assert_eq!(current_id(&sim), Some(EntryId(1)));
    sim.run_to_end();
    assert_eq!(sim.captured, 1000);
}

#[test]
fn a_discard_wakes_the_output_so_a_sleeping_stream_still_applies_it() {
    let dir = TempDir::new();
    let a = dir.join("a.wav");
    write_wav(&a, 48_000, 2, 0, 48_000);
    let queue = Arc::new(VecQueue::from_paths([a]));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play(0);
    for _ in 0..100 {
        sim.pump();
    }
    sim.render(256);
    sim.handler.shared.pause();
    while sim.wakes.try_recv().is_ok() {}

    sim.command(Command::Seek(Duration::from_millis(500)));
    assert!(
        matches!(sim.wakes.try_recv(), Ok(Signal::Wake)),
        "the seek's discard did not wake the output"
    );
}

#[test]
fn audio_arriving_after_a_discard_wakes_the_output() {
    let dir = TempDir::new();
    let a = dir.join("a.wav");
    write_wav(&a, 48_000, 2, 0, 48_000);
    let queue = Arc::new(VecQueue::from_paths([a]));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play(0);
    sim.command(Command::Seek(Duration::from_millis(500)));
    while sim.wakes.try_recv().is_ok() {}

    while sim.renderer.available_frames() == 0 {
        sim.pump();
    }
    assert!(
        matches!(sim.wakes.try_recv(), Ok(Signal::Wake)),
        "the refill did not wake the output"
    );
}

#[test]
fn an_empty_ring_is_an_underrun_only_while_more_audio_is_coming() {
    let dir = TempDir::new();
    let a = dir.join("a.wav");
    write_wav(&a, OUT_RATE, 2, 0, 30_000);
    let queue = Arc::new(VecQueue::from_paths([a]));
    let mut sim = Sim::new(queue.clone(), 4096);
    let shared = sim.renderer.shared();
    let underruns = || shared.underruns.load(Ordering::Relaxed);
    sim.render(256);
    assert_eq!(underruns(), 0, "nothing requested yet");

    sim.play(0);
    sim.render(256);
    assert_eq!(underruns(), 0, "still loading");
    while sim.wait != Wait::ForRoom {
        sim.pump();
    }
    sim.render(8192);
    assert_eq!(underruns(), 1, "the ring ran out mid-track");
    sim.pump();
    assert_eq!(sim.handler.logged_underruns, 0, "still catching up");
    while sim.wait != Wait::ForRoom {
        sim.pump();
    }
    assert_eq!(sim.handler.logged_underruns, 1, "logged once caught up");

    sim.run_to_end();
    sim.render(256);
    assert_eq!(underruns(), 1, "the track is over");
    assert_eq!(sim.captured, 30_000);
}

#[test]
fn play_from_a_position_plays_only_the_rest_of_the_track() {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, OUT_RATE, 2, 0, 48_000);
    write_wav(&b, OUT_RATE, 2, 0, 1000);
    let queue = Arc::new(VecQueue::from_paths([a, b]));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.play_from(0, Duration::from_millis(500));
    assert_eq!(
        sim.handler.playing().map(|p| (p.entry.id, p.position)),
        Some((EntryId(0), Duration::from_millis(500)))
    );
    sim.run_to_end();
    assert_eq!(sim.captured, 24_000 + 1000);
}

/// Entries in order, wrapping past the last when `wrap` (repeat all) and,
/// while `one`, each followed by itself (repeat one).
struct Repeating {
    entries: Mutex<Vec<QueueEntry>>,
    one: AtomicBool,
    wrap: bool,
}

impl Repeating {
    fn new(paths: Vec<std::path::PathBuf>, one: bool, wrap: bool) -> Arc<Self> {
        let entries = (0u64..)
            .zip(paths)
            .map(|(i, p)| QueueEntry::new(EntryId(i), p))
            .collect();
        Arc::new(Self {
            entries: Mutex::new(entries),
            one: AtomicBool::new(one),
            wrap,
        })
    }

    fn remove(&self, id: EntryId) {
        self.entries.lock().unwrap().retain(|e| e.id != id);
    }

    fn neighbour(&self, id: EntryId, step: isize) -> Option<QueueEntry> {
        let entries = self.entries.lock().unwrap();
        let i = entries.iter().position(|e| e.id == id)?;
        let j = i as isize + step;
        let len = entries.len() as isize;
        let j = if self.wrap { j.rem_euclid(len) } else { j };
        entries.get(usize::try_from(j).ok()?).cloned()
    }
}

impl PlayQueue for Repeating {
    fn entry(&self, id: EntryId) -> Option<QueueEntry> {
        self.neighbour(id, 0)
    }

    fn next_after(&self, id: EntryId) -> Option<QueueEntry> {
        self.neighbour(id, 1)
    }

    fn previous_before(&self, id: EntryId) -> Option<QueueEntry> {
        self.neighbour(id, -1)
    }

    fn repeats(&self) -> bool {
        self.one.load(Ordering::Relaxed)
    }
}

/// The (entry, playthrough) heard, each time it changes.
fn heard(sim: &mut Sim) -> Vec<(EntryId, u64)> {
    let mut heard = Vec::new();
    for _ in 0..1_000_000 {
        if sim.finished() {
            return heard;
        }
        sim.pump();
        sim.render(256);
        let consumed = sim.renderer.shared().consumed.load(Ordering::Acquire);
        let timeline = lock(&sim.handler.timeline);
        let now = timeline
            .playing(consumed)
            .and_then(|i| timeline.boundaries.get(i))
            .map(|b| (b.entry.id, b.playthrough));
        if let Some(now) = now
            && heard.last() != Some(&now)
        {
            heard.push(now);
        }
    }
    panic!("simulation did not finish");
}

#[test]
fn a_repeated_track_plays_again_whole_as_a_new_playthrough_until_repeat_ends() {
    for gapless in [true, false] {
        let dir = TempDir::new();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, OUT_RATE, 2, 0, 10_000);
        write_wav(&b, OUT_RATE, 2, 0, 5_000);
        let queue = Repeating::new(vec![a, b], true, false);
        let mut sim = Sim::with_gapless(queue.clone(), 4096, gapless);
        sim.play(0);
        while sim.captured < 12_000 {
            sim.pump();
            sim.render(256);
        }
        queue.one.store(false, Ordering::Relaxed);
        sim.queue_changed();
        sim.run_to_end();
        let heard: Vec<_> = sim.sent.iter().filter_map(started).collect();
        let ids: Vec<u64> = heard.iter().map(|&(id, _)| id).collect();
        assert_eq!(ids, [0, 0, 1], "gapless {gapless}");
        assert_eq!(heard[..2], [(0, 1), (0, 2)], "gapless {gapless}");
        assert_eq!(
            sim.captured, 25_000,
            "gapless {gapless}: two whole playthroughs, then b, with nothing cut or added"
        );
    }
}

fn started(event: &Event) -> Option<(u64, u64)> {
    match *event {
        Event::Started {
            entry, playthrough, ..
        } => Some((entry.0, playthrough)),
        _ => None,
    }
}

/// A file that opens but has no audio.
fn write_empty(path: &std::path::Path) {
    write_wav(path, OUT_RATE, 2, 0, 0);
}

#[test]
fn a_repeating_queue_of_unplayable_tracks_stops_after_one_lap() {
    let dir = TempDir::new();
    let missing = |i: usize| dir.join(&format!("missing-{i}.wav"));
    let empty = |i: usize| {
        let path = dir.join(&format!("empty-{i}.wav"));
        write_empty(&path);
        path
    };
    let queues = [
        vec![missing(0), missing(1), missing(2)],
        vec![empty(0)],
        // Longer than one list.
        (0..UPCOMING * 2).map(empty).collect(),
        vec![missing(0), empty(1), missing(2)],
        vec![empty(0), missing(1), empty(2)],
    ];
    for (paths, one, gapless) in queues.iter().flat_map(|paths| {
        [(true, true), (true, false), (false, true), (false, false)]
            .map(|(one, gapless)| (paths, one, gapless))
    }) {
        let queue = Repeating::new(paths.clone(), one, true);
        let mut sim = Sim::with_gapless(queue, 4096, gapless);
        sim.play(0);
        for _ in 0..50 {
            sim.pump();
        }
        let case = format!("{paths:?}, one {one}, gapless {gapless}");
        assert!(sim.finished(), "{case}");
        let play = PlayId(1);
        assert_eq!(sim.sent.last(), Some(&Event::Ended { play }), "{case}");
    }
}

#[test]
fn a_repeated_track_without_audio_gives_way_to_the_next() {
    let dir = TempDir::new();
    let (empty, good) = (dir.join("empty.wav"), dir.join("good.wav"));
    write_empty(&empty);
    write_wav(&good, OUT_RATE, 2, 0, 5_000);
    for one in [true, false] {
        let mut sim = Sim::new(
            Repeating::new(vec![empty.clone(), good.clone()], one, true),
            4096,
        );
        sim.play(0);
        // The one with audio goes on repeating, past the other each time.
        while sim.captured < 12_000 {
            sim.pump();
            sim.render(256);
        }
        let heard: Vec<_> = sim
            .sent
            .iter()
            .filter_map(started)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(heard, [1, 1, 1], "one {one}");
        assert_eq!(sim.silence, 0, "one {one}");
    }
}

#[test]
fn a_repeated_track_sought_to_its_end_plays_again() {
    let dir = TempDir::new();
    let path = dir.join("a.wav");
    write_wav(&path, OUT_RATE, 2, 0, 48_000);
    for one in [true, false] {
        let mut sim = Sim::new(Repeating::new(vec![path.clone()], one, true), 4096);
        sim.play(0);
        sim.pump();
        sim.render(256);
        sim.command(Command::Seek(Duration::from_secs(1)));
        while sim.captured < 10_000 {
            assert!(!sim.finished(), "one {one}");
            sim.pump();
            sim.render(256);
        }
    }
}

/// The app waits for it, to know that nothing plays.
#[test]
fn a_play_of_nothing_playable_ends_each_time() {
    let dir = TempDir::new();
    let queue = VecQueue::from_paths([dir.join("missing.wav")]);
    let mut sim = Sim::new(Arc::new(queue), 4096);
    for play in 1..=2 {
        sim.play(0);
        sim.pump();
        let ended = sim.sent.last() == Some(&Event::Ended { play: PlayId(play) });
        assert!(ended, "play {play}: {:?}", sim.sent);
        assert_eq!(sim.sent.len() as u64, play, "once each: {:?}", sim.sent);
    }
}

#[test]
fn a_repeating_queue_of_unplayable_tracks_stops_after_one_lap_when_its_first_is_removed_midway() {
    let dir = TempDir::new();
    let missing = (0..MAX_OPEN_ATTEMPTS * 2)
        .map(|i| dir.join(&format!("missing-{i}.wav")))
        .collect();
    let queue = Repeating::new(missing, false, true);
    let mut sim = Sim::new(queue.clone(), 4096);
    sim.upcoming = MAX_OPEN_ATTEMPTS + 1;
    sim.play(0);
    assert!(
        !sim.finished(),
        "the lap is longer than one round of attempts"
    );
    queue.remove(EntryId(0));
    sim.queue_changed();
    for _ in 0..10 {
        sim.pump();
    }
    assert!(sim.finished());
}

#[test]
fn a_seek_stays_in_its_playthrough_and_a_play_from_a_position_starts_one() {
    let dir = TempDir::new();
    let a = dir.join("a.wav");
    write_wav(&a, OUT_RATE, 2, 0, 48_000);
    let queue = Arc::new(VecQueue::from_paths([a]));
    let mut sim = Sim::new(queue.clone(), 4096);
    let playthroughs = |sim: &mut Sim| {
        for _ in 0..100 {
            sim.pump();
            sim.render(256);
        }
        let timeline = lock(&sim.handler.timeline);
        timeline
            .boundaries
            .iter()
            .map(|b| b.playthrough)
            .collect::<Vec<_>>()
    };
    sim.play(0);
    assert_eq!(playthroughs(&mut sim), [1]);
    sim.command(Command::Seek(Duration::from_millis(500)));
    assert_eq!(playthroughs(&mut sim), [1]);
    sim.play_from(0, Duration::from_millis(200));
    assert_eq!(playthroughs(&mut sim), [2]);
}

/// Plays until the output buffer handler is done with the playing track and only its
/// last audio is left in the ring.
fn play_until_it_plays_out(sim: &mut Sim) {
    for _ in 0..100_000 {
        sim.pump();
        if current_id(sim).is_none() && sim.renderer.available_frames() > 0 {
            return;
        }
        sim.render(16);
    }
    panic!("the track never played out");
}

/// A's lengths put its end at different points of the resampler's chunk
/// and filter delay, whose tail must still play before the gap; B at the
/// output rate starts a stream of another format.
#[test]
fn without_gapless_the_next_track_opens_once_the_last_one_has_played_out() {
    for (a_len, b_rate) in [
        (3_000, 44_100),
        (7_777, 44_100),
        (15_000, 44_100),
        (7_777, OUT_RATE),
    ] {
        let dir = TempDir::new();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 44_100, 2, 0, a_len);
        write_wav(&b, b_rate, 2, 0, 9_000);
        let b_frames = if b_rate == OUT_RATE {
            9_000
        } else {
            out_frames(9_000)
        };
        let queue = Arc::new(VecQueue::from_paths([a, b]));
        let mut sim = Sim::with_gapless(queue.clone(), 4096, false);
        sim.play(0);

        let mut opened_after = None;
        for _ in 0..100_000 {
            sim.pump();
            if current_id(&sim) == Some(EntryId(1)) {
                opened_after = Some((sim.captured, sim.renderer.available_frames()));
                break;
            }
            sim.render(256);
        }
        let case = format!("A = {a_len}, B at {b_rate} Hz");
        assert_eq!(
            opened_after,
            Some((out_frames(a_len), 0)),
            "{case}: B opens after all of A played, and not before"
        );

        sim.run_to_end();
        assert_eq!(sim.captured, out_frames(a_len) + b_frames, "{case}");
        assert_eq!(
            sim.renderer.shared().underruns.load(Ordering::Relaxed),
            0,
            "{case}: the gap is not an underrun"
        );
    }
}

/// Each step renders 256 frames (5 ms), and the handler's waits play
/// what they last. With gapless off the gap is the steps that open B,
/// decode its first audio, and push it: a wait added past the end of A, or
/// a track's tail played late, would lengthen it.
#[test]
fn without_gapless_the_gap_is_only_the_time_to_open_the_next_track() {
    for (gapless, most) in [(true, 0), (false, 2 * 256)] {
        let dir = TempDir::new();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 44_100, 2, 0, 7_777);
        write_wav(&b, 44_100, 2, 7_777, 9_000);
        let queue = Arc::new(VecQueue::from_paths([a, b]));
        let mut sim = Sim::with_gapless(queue.clone(), 4096, gapless);
        sim.play(0);
        sim.run_to_end();
        assert_eq!(sim.captured, out_frames(7_777) + out_frames(9_000));
        assert!(
            sim.silence <= most,
            "gapless {gapless}: {} silent frames",
            sim.silence
        );
    }
}

/// What a command, given while A plays out, leads to: what is heard next,
/// and the frames played in all, from those played before it.
type PlayOutCase = (
    &'static str,
    fn(&mut Sim, &VecQueue),
    &'static [(u64, u64)],
    fn(u64) -> u64,
);

#[test]
fn without_gapless_commands_while_a_track_plays_out_take_effect() {
    const LEN: u64 = 6_000;
    let cases: [PlayOutCase; 6] = [
        (
            "next",
            |sim, _| sim.play(1),
            &[(1, 2), (2, 3)],
            |before| before + 2 * LEN,
        ),
        ("stop", |sim, _| sim.stop(), &[], |before| before),
        (
            "seek",
            |sim, _| {
                sim.command(Command::Seek(Duration::from_millis(50)));
            },
            &[(0, 1), (1, 2), (2, 3)],
            |before| before + (LEN - 2_400) + 2 * LEN,
        ),
        (
            "previous, at the first track",
            |sim, _| sim.previous(),
            &[(0, 1), (1, 2), (2, 3)],
            |before| before + 3 * LEN,
        ),
        (
            "gapless turned back on",
            |sim, _| sim.command(Command::SetGapless(true)),
            &[(0, 1), (1, 2), (2, 3)],
            |_| 3 * LEN,
        ),
        (
            "queue edit",
            |sim, queue| {
                let a = queue.first().unwrap();
                let c = queue.next_after(EntryId(1)).unwrap();
                queue.set(vec![a, c]);
                sim.queue_changed();
                assert_eq!(current_id(sim), None, "C waits for A to play out");
            },
            &[(0, 1), (2, 2)],
            |_| 2 * LEN,
        ),
    ];
    for (name, command, then, total) in cases {
        let dir = TempDir::new();
        let paths = ["a", "b", "c"].map(|name| {
            let path = dir.join(&format!("{name}.wav"));
            write_wav(&path, OUT_RATE, 2, 0, LEN);
            path
        });
        let queue = Arc::new(VecQueue::from_paths(paths));
        let mut sim = Sim::with_gapless(queue.clone(), 4096, false);
        sim.play(0);
        play_until_it_plays_out(&mut sim);
        let before = sim.captured;

        command(&mut sim, &queue);
        let then: Vec<_> = then.iter().map(|&(id, p)| (EntryId(id), p)).collect();
        assert_eq!(heard(&mut sim), then, "{name}");
        assert_eq!(sim.captured, total(before), "{name}");
    }
}

#[test]
fn without_gapless_a_pause_while_a_track_plays_out_holds_the_next_one_back() {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, OUT_RATE, 2, 0, 30_000);
    write_wav(&b, OUT_RATE, 2, 0, 30_000);
    let queue = Arc::new(VecQueue::from_paths([a, b]));
    // Holds more than `RING_FULL_WAIT` of A's end.
    let mut sim = Sim::with_gapless(queue.clone(), 24_000, false);
    sim.play(0);
    play_until_it_plays_out(&mut sim);
    let before = sim.captured;

    let shared = sim.renderer.shared();
    shared.pause();
    for _ in 0..1_000 {
        sim.pump();
        sim.render(256);
    }
    assert_eq!(sim.captured, before, "nothing plays while paused");
    assert_eq!(current_id(&sim), None, "B waits for A to play out");
    assert_eq!(
        sim.wait,
        Wait::UntilCommand,
        "no timed wakeups while paused"
    );

    shared.resume();
    sim.command(Command::Resumed);
    assert!(
        matches!(sim.wait, Wait::For(wait) if wait <= RING_FULL_WAIT),
        "a capped wait for A to play out"
    );
    assert_eq!(heard(&mut sim), [(EntryId(0), 1), (EntryId(1), 2)]);
    assert_eq!(sim.captured, 60_000);
}

/// The (entry, playthrough) heard, each time it changes, to the end.
fn heard_entries(sim: &mut Sim) -> Vec<(QueueEntry, u64)> {
    let mut heard: Vec<(QueueEntry, u64)> = Vec::new();
    for _ in 0..1_000_000 {
        if sim.finished() {
            return heard;
        }
        sim.pump();
        sim.render(256);
        let consumed = sim.renderer.shared().consumed.load(Ordering::Acquire);
        let timeline = lock(&sim.handler.timeline);
        let now = timeline
            .playing(consumed)
            .and_then(|i| timeline.boundaries.get(i))
            .map(|b| (b.entry.clone(), b.playthrough));
        if let Some(now) = now
            && heard.last() != Some(&now)
        {
            heard.push(now);
        }
    }
    panic!("simulation did not finish");
}

/// Plays `a` then `b`, at unity, until `until` holds, then changes the
/// queue's gains to `gains` and regains.
fn regain_once(
    gains: [f32; 2],
    until: impl Fn(&mut Sim) -> bool,
) -> (Sim, [QueueEntry; 2], TempDir) {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, OUT_RATE, 2, 0, 20_000);
    write_wav(&b, OUT_RATE, 2, 0, 20_000);
    let entries = [
        QueueEntry::new(EntryId(0), a),
        QueueEntry::new(EntryId(1), b),
    ];
    let queue = Arc::new(VecQueue::new(entries.to_vec()));
    let mut sim = Sim::new(queue.clone(), 4096);
    sim.play(0);
    for _ in 0..100_000 {
        if until(&mut sim) {
            break;
        }
        sim.pump();
        sim.render(64);
    }
    assert!(until(&mut sim), "setup");
    let regained = [0, 1].map(|i| QueueEntry {
        gain: gains[i],
        ..entries[i].clone()
    });
    queue.set(regained.to_vec());
    sim.queue_changed();
    (sim, regained, dir)
}

fn regain_with_the_next_buffered(gains: [f32; 2]) -> (Sim, [QueueEntry; 2], TempDir) {
    regain_once(gains, |sim| {
        lock(&sim.handler.timeline).boundaries.len() == 2
    })
}

fn heard_id(sim: &mut Sim) -> Option<EntryId> {
    let consumed = sim.renderer.shared().consumed.load(Ordering::Acquire);
    let timeline = lock(&sim.handler.timeline);
    timeline
        .playing(consumed)
        .and_then(|i| timeline.boundaries.get(i))
        .map(|b| b.entry.id)
}

#[test]
fn a_regained_playing_entry_goes_on_from_where_it_is_heard_at_its_new_gain() {
    let (mut sim, [a, b], _dir) = regain_with_the_next_buffered([0.5, 0.25]);
    let heard = heard_entries(&mut sim);
    let entries: Vec<_> = heard.iter().map(|(entry, _)| entry.clone()).collect();
    assert_eq!(entries, [a, b], "each at its new gain");
    assert_eq!(heard[0].1, 1, "a seek stays in its playthrough");
    assert_eq!(sim.captured, 40_000, "nothing played twice or skipped");
}

#[test]
fn only_a_buffered_entry_whose_gain_changed_is_decoded_again() {
    let (mut sim, [a, b], _dir) = regain_with_the_next_buffered([1.0, 0.25]);
    let first = lock(&sim.handler.timeline).boundaries[0].clone();
    assert_eq!(
        (first.entry, first.start),
        (a.clone(), 0),
        "a kept as decoded"
    );
    let entries: Vec<_> = heard_entries(&mut sim)
        .into_iter()
        .map(|(e, _)| e)
        .collect();
    assert_eq!(entries, [a, b]);
    assert_eq!(sim.captured, 40_000);
}

#[test]
fn regaining_with_nothing_changed_keeps_everything_buffered() {
    let (mut sim, [a, b], _dir) = regain_with_the_next_buffered([1.0, 1.0]);
    let boundaries = lock(&sim.handler.timeline).boundaries.clone();
    assert_eq!(boundaries.len(), 2, "b still buffered");
    assert_eq!(heard_entries(&mut sim), [(a, 1), (b, 2)]);
    assert_eq!(sim.captured, 40_000);
}

#[test]
fn a_regain_once_the_next_entry_plays_regains_that_one() {
    let (mut sim, [_, b], _dir) = regain_once([0.5, 0.25], |sim| heard_id(sim) == Some(EntryId(1)));
    let heard = heard_entries(&mut sim);
    let entries: Vec<_> = heard.iter().map(|(entry, _)| entry.clone()).collect();
    assert_eq!(entries, [b]);
    assert_eq!(heard[0].1, 2, "a seek stays in its playthrough");
}

#[test]
fn a_regain_before_any_audio_is_heard_plays_the_new_gain_from_the_start() {
    let (mut sim, [a, b], _dir) = regain_once([0.5, 0.25], |sim| {
        lock(&sim.handler.timeline).boundaries.is_empty()
    });
    let entries: Vec<_> = heard_entries(&mut sim)
        .into_iter()
        .map(|(e, _)| e)
        .collect();
    assert_eq!(entries, [a, b]);
    assert_eq!(sim.captured, 40_000);
}

#[test]
fn a_list_after_an_entry_no_longer_playing_changes_nothing() {
    let dir = TempDir::new();
    let paths = ["a", "b", "c"].map(|name| {
        let path = dir.join(&format!("{name}.wav"));
        write_wav(&path, OUT_RATE, 2, 0, 6_000);
        path
    });
    let queue = Arc::new(VecQueue::from_paths(paths));
    let mut sim = Sim::new(queue.clone(), 4096);
    sim.play(0);
    while heard_id(&mut sim) != Some(EntryId(1)) {
        sim.pump();
        sim.render(256);
    }
    let late = Upcoming {
        entries: Vec::new(),
        ..sim.upcoming(EntryId(0))
    };
    sim.command(Command::SetUpcoming(late));
    sim.run_to_end();
    assert_eq!(sim.captured, 18_000);
}

/// The buffer holds many whole tracks, and one that can't be opened, and
/// each track heard is answered with a new list.
#[test]
fn a_new_list_that_agrees_with_what_is_buffered_decodes_nothing_again() {
    let dir = TempDir::new();
    let paths = (0..12).map(|i| {
        let path = dir.join(&format!("{i}.wav"));
        if i != 5 {
            write_wav(&path, OUT_RATE, 2, 0, 500);
        }
        path
    });
    let queue = Arc::new(VecQueue::from_paths(paths));
    let mut sim = Sim::new(queue.clone(), 8192);
    sim.upcoming = 16;
    sim.play(0);
    sim.run_to_end();
    assert_eq!(sim.captured, 11 * 500);
    let playthroughs: Vec<u64> = sim.sent.iter().filter_map(started).map(|s| s.1).collect();
    assert_eq!(playthroughs, (1..=11).collect::<Vec<_>>());
}

/// Pumps until the ring is full, or holds all there is.
fn fill(sim: &mut Sim) {
    while sim.wait == Wait::Poll {
        sim.pump();
    }
}

#[test]
fn a_full_ring_is_refilled_as_soon_as_a_discard_empties_it() {
    let dir = TempDir::new();
    let (a, b, c) = (dir.join("a.wav"), dir.join("b.wav"), dir.join("c.wav"));
    for path in [&a, &b, &c] {
        write_wav(path, OUT_RATE, 2, 0, 20_000);
    }
    let queue = Arc::new(VecQueue::from_paths([a, b, c.clone()]));
    let mut sim = Sim::new(queue.clone(), 30_000);
    sim.play(0);
    fill(&mut sim);
    assert_eq!(sim.handler.until_room(), RING_FULL_WAIT);

    // The ring is still full of what the output is about to discard.
    sim.command(Command::Seek(Duration::from_millis(100)));
    fill(&mut sim);
    assert_eq!(sim.handler.until_room(), SHORTEST_WAIT);
    sim.render(256);
    fill(&mut sim);
    assert_eq!(sim.handler.until_room(), RING_FULL_WAIT);

    // b leaves the queue, and its audio the ring once a has played.
    queue.set(vec![queue.first().unwrap(), QueueEntry::new(EntryId(2), c)]);
    sim.queue_changed();
    fill(&mut sim);
    let silence = sim.silence;
    for _ in 0..200 {
        // As long as the handler would wait, in callbacks of 1 ms.
        let wait = sim.handler.until_room();
        for _ in 0..wait.as_millis() {
            sim.render(48);
        }
        sim.pump();
        fill(&mut sim);
        if sim.playing == EntryId(2) {
            break;
        }
    }
    assert_eq!(sim.playing, EntryId(2));
    let gap = frames_to_duration(sim.silence - silence, OUT_RATE);
    assert!(gap <= SHORTEST_WAIT, "{gap:?}");
}
