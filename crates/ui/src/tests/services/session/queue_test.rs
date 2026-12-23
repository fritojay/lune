use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};

use lune_engine::{OutputKind, Player as Engine, PlayerConfig};

use super::*;
use crate::services::session::subscribe;
use crate::test_util::{TempDir, wav_bytes};

#[derive(Debug, Clone, PartialEq)]
enum Told {
    Play(u64, Duration),
    SkipTo(u64),
    Previous(Vec<u64>),
    Stop,
    /// After the first, the rest play.
    Upcoming(u64, Vec<u64>),
}

#[derive(Default)]
struct FakePlayer(Mutex<Vec<Told>>);

fn ids(entries: &[QueueEntry]) -> Vec<u64> {
    entries.iter().map(|entry| entry.id.0).collect()
}

impl FakePlayer {
    fn tell(&self, told: Told) {
        self.0.lock().unwrap().push(told);
    }
}

impl QueuePlayer for FakePlayer {
    fn play(&self, _: PlayId, entry: QueueEntry, position: Duration, upcoming: Upcoming) {
        assert_eq!(upcoming.after, entry.id);
        self.tell(Told::Play(entry.id.0, position));
    }

    fn skip_to(&self, _: PlayId, entry: QueueEntry, upcoming: Upcoming) {
        assert_eq!(upcoming.after, entry.id);
        self.tell(Told::SkipTo(entry.id.0));
    }

    fn previous(&self, _: PlayId, entries: Vec<QueueEntry>) {
        self.tell(Told::Previous(ids(&entries)));
    }

    fn stop(&self, _: PlayId) {
        self.tell(Told::Stop);
    }

    fn set_upcoming(&self, upcoming: Upcoming) {
        self.tell(Told::Upcoming(upcoming.after.0, ids(&upcoming.entries)));
    }
}

struct Fixture {
    queue: QueueManager,
    player: Arc<FakePlayer>,
    saves: Rc<RefCell<Vec<&'static str>>>,
    /// What the UI was told of.
    changes: Rc<RefCell<Vec<Change>>>,
}

/// Tracks 0 to 3, in slots of the same numbers, of which 1 is current.
fn fixture() -> Fixture {
    let saves = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&saves);
    let queue = QueueManager::new(move |save| {
        sink.borrow_mut().push(match save {
            Save::Queue(_) => "queue",
            Save::Cursor(_) => "cursor",
            Save::TrackChanged(_) => "track",
            Save::Play(..) | Save::Playlists(_) => "other",
        });
    });
    let mut saved = Queue::default();
    let _ = saved.replace((0..4).map(track), 1);
    queue.load(saved);
    let player = Arc::new(FakePlayer::default());
    queue.connect(player.clone());
    let changes = Rc::new(RefCell::new(Vec::new()));
    for change in [Change::Queue, Change::Played] {
        let sink = Rc::clone(&changes);
        subscribe(change, move || sink.borrow_mut().push(change)).detach();
    }
    Fixture {
        queue,
        player,
        saves,
        changes,
    }
}

fn track(id: i64) -> TrackRef {
    TrackRef {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        replaygain: Gains {
            track_gain: Some(id as f32),
            ..Gains::default()
        },
    }
}

impl Fixture {
    fn told(&self) -> Vec<Told> {
        std::mem::take(&mut *self.player.0.lock().unwrap())
    }

    fn current(&self) -> Option<u64> {
        self.queue.get().current().map(|item| item.slot.0)
    }

    /// The engine says it, for what it was last told to play.
    fn started(&self, entry: u64, playthrough: u64) {
        self.queue.on_event(Event::Started {
            play: self.queue.play.get(),
            entry: EntryId(entry),
            playthrough,
        });
    }
}

#[test]
fn each_edit_tells_the_engine_saves_and_tells_the_ui_once_unless_it_changes_nothing() {
    type Edit = fn(&QueueManager);
    // (edit, saved, whether the UI is told)
    let edits: [(&str, Edit, &[&str], bool); 10] = [
        ("add", |q| q.add(vec![track(9)]), &["queue"], true),
        (
            "play next",
            |q| q.play_next(vec![track(9)]),
            &["queue"],
            true,
        ),
        ("remove", |q| q.remove_rows(&[2]), &["queue"], true),
        ("move", |q| q.move_rows(&[3], 0), &["queue"], true),
        ("forget", |q| q.forget_tracks(&[3].into()), &["queue"], true),
        ("shuffle", |q| q.set_shuffle(true), &["cursor"], true),
        ("repeat", |q| q.set_repeat(Repeat::All), &["cursor"], true),
        (
            "gains",
            |q| q.refresh_gains(|_| Some(Gains::default())),
            &[],
            false,
        ),
        (
            "gain source",
            |q| q.set_gain_source(Arc::new(Unity)),
            &[],
            false,
        ),
        ("clear", QueueManager::clear, &["queue"], true),
    ];
    for (name, edit, saved, shown) in edits {
        let f = fixture();
        edit(&f.queue);
        let told = f.told();
        let expected = if name == "clear" {
            Told::Stop
        } else {
            told[0].clone()
        };
        assert_eq!(told, [expected], "{name}");
        assert_eq!(*f.saves.borrow(), saved, "{name}");
        assert_eq!(f.changes.borrow().len(), usize::from(shown), "{name}");
    }
    let nothing: [(&str, Edit); 7] = [
        ("add", |q| q.add(Vec::new())),
        ("play next", |q| q.play_next(Vec::new())),
        ("remove", |q| q.remove_rows(&[7])),
        ("move", |q| q.move_rows(&[1], 1)),
        ("forget", |q| q.forget_tracks(&[8].into())),
        ("shuffle", |q| q.set_shuffle(false)),
        ("repeat", |q| q.set_repeat(Repeat::Off)),
    ];
    for (name, edit) in nothing {
        let f = fixture();
        edit(&f.queue);
        assert_eq!(f.told(), [], "{name}");
        assert!(f.saves.borrow().is_empty(), "{name}");
        assert!(f.changes.borrow().is_empty(), "{name}");
    }
}

#[test]
fn a_track_heard_becomes_current_and_counts_as_played_once_for_each_playthrough() {
    let f = fixture();
    f.queue.play();
    assert_eq!(f.told(), [Told::Play(1, Duration::ZERO)]);
    f.started(1, 1);
    f.started(2, 2);
    assert_eq!(f.current(), Some(2));
    f.started(2, 2);
    f.started(2, 3);
    let upcoming = |after, ids: &[u64]| Told::Upcoming(after, ids.to_vec());
    let after_2 = || upcoming(2, &[3]);
    assert_eq!(
        f.told(),
        [upcoming(1, &[2, 3]), after_2(), after_2(), after_2()]
    );
    assert_eq!(*f.changes.borrow(), [Change::Played; 3]);
    assert_eq!(*f.saves.borrow(), ["track"; 4]);
}

#[test]
fn events_of_what_was_playing_before_are_dropped() {
    let f = fixture();
    f.queue.play_row(0);
    let before = f.queue.play.get();
    f.queue.play_row(3);
    f.queue.on_event(Event::Started {
        play: before,
        entry: EntryId(1),
        playthrough: 5,
    });
    f.queue.on_event(Event::Ended { play: before });
    assert_eq!(f.current(), Some(3));
    f.told();
    f.queue.previous();
    assert_eq!(f.told().last(), Some(&Told::Previous(vec![2, 1, 0])));

    let before = f.queue.play.get();
    f.queue.disconnect();
    f.queue.on_event(Event::Started {
        play: before,
        entry: EntryId(0),
        playthrough: 1,
    });
    assert_eq!(f.current(), Some(2), "of a closed engine");
}

#[test]
fn skipping_moves_on_at_once_and_stops_after_the_last() {
    let f = fixture();
    f.queue.next();
    f.queue.previous();
    assert_eq!(f.told(), [], "nothing plays");

    f.queue.play();
    f.told();
    f.queue.next();
    f.queue.next();
    assert_eq!(f.current(), Some(3));
    let skips = |told: Vec<Told>| -> Vec<Told> {
        told.into_iter()
            .filter(|told| !matches!(told, Told::Upcoming(..)))
            .collect()
    };
    assert_eq!(skips(f.told()), [Told::SkipTo(2), Told::SkipTo(3)]);
    f.queue.next();
    assert_eq!(skips(f.told()), [Told::Stop]);
    f.queue.next();
    assert_eq!(f.told(), [], "stopped");

    f.queue.set_repeat(Repeat::One);
    f.queue.play();
    f.told();
    f.queue.next();
    assert_eq!(skips(f.told()), [Told::SkipTo(0)], "past the repeated one");
}

#[test]
fn going_back_starts_from_the_one_just_gone_back_to() {
    let f = fixture();
    f.queue.play_row(3);
    f.started(3, 1);
    f.told();
    f.queue.previous();
    f.queue.previous();
    let previous: Vec<Told> = f
        .told()
        .into_iter()
        .filter(|told| matches!(told, Told::Previous(_)))
        .collect();
    assert_eq!(
        previous,
        [Told::Previous(vec![2, 1, 0]), Told::Previous(vec![1, 0])]
    );

    // None of them could be opened, so the engine restarted the last one.
    f.changes.take();
    f.started(3, 1);
    assert_eq!(f.current(), Some(3));
    assert!(f.changes.borrow().is_empty(), "not played once more");
}

#[test]
fn the_engine_is_answered_with_what_follows_the_entry_it_names() {
    let f = fixture();
    f.queue.add((4..100).map(track).collect());
    let upcoming = f.queue.upcoming(SlotId(0));
    assert_eq!(ids(&upcoming.entries), (1..=32).collect::<Vec<u64>>());
    assert!(!upcoming.complete);
    f.told();
    let after = EntryId(96);
    f.queue.on_event(Event::NeedsMore { after });
    assert_eq!(f.told(), [Told::Upcoming(96, vec![97, 98, 99])]);
    assert!(f.queue.upcoming(SlotId(96)).complete);
}

/// Plays at the track gain as is, plus 100 while shuffled.
struct Echo;

impl GainSource for Echo {
    fn gain(&self, gains: &Gains, shuffled: bool) -> f32 {
        gains.track_gain.unwrap_or(0.0) + if shuffled { 100.0 } else { 0.0 }
    }
}

#[test]
fn the_upcoming_entries_are_as_the_queue_makes_them_now() {
    let f = fixture();
    f.queue.set_gain_source(Arc::new(Echo));
    let entry = |id: u64, gain| QueueEntry {
        gain,
        ..QueueEntry::new(EntryId(id), PathBuf::from(format!("{id}.flac")))
    };
    let current = SlotId(1);
    let upcoming = f.queue.upcoming(current);
    assert_eq!(upcoming.gain, Some(1.0));
    assert_eq!(upcoming.entries, [entry(2, 2.0), entry(3, 3.0)]);
    assert!(upcoming.complete && !upcoming.repeat);

    f.queue.set_repeat(Repeat::One);
    assert!(f.queue.upcoming(current).repeat);
    f.queue.set_repeat(Repeat::Off);
    f.queue.set_shuffle(true);
    assert_eq!(f.queue.upcoming(current).gain, Some(101.0), "shuffled");
    f.queue.set_shuffle(false);

    f.queue.set_repeat(Repeat::One);
    f.queue.remove_rows(&[1]);
    let removed = f.queue.upcoming(current);
    assert_eq!((removed.gain, removed.repeat), (None, false));
    assert_eq!(removed.entries[0], entry(2, 2.0), "what took its place");
}

#[test]
fn playback_goes_on_from_where_it_was_left_until_it_ends() {
    let f = fixture();
    let at = Duration::from_secs(42);
    f.queue.set_position(SlotId(1), at);
    f.queue.play();
    assert_eq!(f.told(), [Told::Play(1, at)]);
    f.started(1, 1);
    f.queue.set_position(SlotId(1), at);
    let play = f.queue.play.get();
    f.queue.on_event(Event::Ended { play });
    assert_eq!(f.queue.get().resume_position(), Duration::ZERO);

    // One that never started keeps its place.
    f.queue.set_position(SlotId(1), at);
    f.queue.play();
    let play = f.queue.play.get();
    f.queue.on_event(Event::Ended { play });
    assert_eq!(f.queue.get().resume_position(), at);
}

#[test]
fn a_new_player_goes_on_in_the_entry_the_old_one_had_reached() {
    let f = fixture();
    let at = Duration::from_secs(1);
    f.queue.go_on_from(SlotId(2), at, false);
    assert_eq!(f.current(), Some(2));
    assert_eq!(f.queue.get().resume_position(), at);
    f.told();
    f.queue.go_on_from(SlotId(2), at, true);
    assert_eq!(f.told(), [Told::Play(2, at)]);
    f.queue.go_on_from(SlotId(77), at, true);
    assert_eq!(f.told(), [], "no longer in the queue");
}

#[test]
fn an_empty_queue_plays_nothing_and_play_starts_with_the_first_item() {
    let f = fixture();
    f.queue.clear();
    f.told();
    f.queue.play();
    assert_eq!(f.told(), []);
    f.queue.add(vec![track(5)]);
    f.queue.play();
    let slot = f.current().unwrap();
    assert_eq!(f.told().last(), Some(&Told::Play(slot, Duration::ZERO)));
}

#[test]
fn only_the_ui_thread_may_use_the_queue_once_it_is_set() {
    assert_on(None);
    let here = thread::current().id();
    assert_on(Some(&here));
    let elsewhere = thread::spawn(move || assert_on(Some(&here))).join();
    assert!(elsewhere.is_err());
}

const RATE: u32 = 44_100;

/// The queue on the engine itself, which plays into a capture.
struct Playing {
    queue: QueueManager,
    engine: Arc<Engine>,
    events: Receiver<Event>,
}

impl Playing {
    fn new(capture: Option<&Path>, buffer: Duration) -> Self {
        let config = PlayerConfig {
            output: OutputKind::Capture {
                path: capture.map(Path::to_path_buf),
                rate: RATE,
                channels: 2,
                realtime: capture.is_none(),
            },
            buffer,
            ..PlayerConfig::default()
        };
        let (sender, events) = mpsc::channel();
        let engine = Engine::new(config, move |event| {
            let _ = sender.send(event);
        });
        let engine = Arc::new(engine.unwrap());
        let queue = QueueManager::new(|_| {});
        queue.connect(engine.clone());
        Self {
            queue,
            engine,
            events,
        }
    }

    /// Passes the queue the engine's events up to the next that says what is
    /// heard: its slot, or `None` once playback has ended.
    fn heard(&self) -> Option<u64> {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(20)).unwrap();
            self.queue.on_event(event);
            match event {
                Event::Started { entry, .. } => return Some(entry.0),
                Event::Ended { .. } => return None,
                Event::NeedsMore { .. } => {}
            }
        }
    }
}

fn track_at(path: PathBuf) -> TrackRef {
    TrackRef { path, ..track(0) }
}

#[test]
fn the_engine_plays_a_queue_longer_than_one_list_whole_but_for_unplayable_tracks() {
    let dir = TempDir::new();
    let frames = 4_410;
    let good = UPCOMING as u32 * 2;
    let mut tracks: Vec<TrackRef> = (0..good)
        .map(|i| track_at(dir.write(&format!("{i}.wav"), &wav_bytes(frames))))
        .collect();
    // The last of the first list, so the next one starts after it.
    tracks.insert(UPCOMING, track_at(dir.path().join("missing.wav")));
    let capture = dir.path().join("capture.wav");
    let playing = Playing::new(Some(&capture), Duration::from_secs(5));
    playing.queue.play_tracks(tracks, 0);
    while playing.heard().is_some() {}
    // Closes the capture.
    drop(playing);
    let bytes = std::fs::read(capture).unwrap();
    let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
    assert_eq!(data, good * frames * 2 * 4, "32-bit stereo");
}

#[test]
fn the_engine_follows_edits_repeats_and_skips_made_while_it_plays() {
    let dir = TempDir::new();
    let tracks = (0..4)
        .map(|i| track_at(dir.write(&format!("{i}.wav"), &wav_bytes(RATE * 10))))
        .collect();
    // Room for the tracks after the playing one, so edits find them buffered.
    let playing = Playing::new(None, Duration::from_secs(30));
    let queue = &playing.queue;
    // The tracks are long so an edit is in time, and their ends are sought.
    let play_out = || {
        playing.engine.seek(Duration::from_millis(9_900)).unwrap();
        playing.heard()
    };
    queue.play_tracks(tracks, 0);
    assert_eq!(playing.heard(), Some(0));
    queue.remove_rows(&[1]);
    assert_eq!(play_out(), Some(2), "past the removed one");
    queue.set_repeat(Repeat::One);
    assert_eq!(play_out(), Some(2), "repeated");
    queue.next();
    assert_eq!(playing.heard(), Some(3), "past the repeated one");
    queue.previous();
    assert_eq!(playing.heard(), Some(2));
    queue.set_repeat(Repeat::Off);
    assert_eq!(play_out(), Some(3));
    assert_eq!(play_out(), None);
    assert!(!queue.active.get());
}
