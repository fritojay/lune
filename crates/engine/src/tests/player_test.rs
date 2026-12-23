use std::time::Instant;

use super::*;
use crate::test_util::{
    PlayQueue, TempDir, VecQueue, capture, play, play_to_end, play_to_end_with, upcoming_after,
    wait_stopped, write_wav,
};

#[test]
fn a_decoder_panic_skips_to_the_next_track() {
    let dir = TempDir::new();
    let bad = dir.join("panic-on-open.wav");
    let good = dir.join("good.wav");
    write_wav(&bad, 48_000, 2, 0, 1000);
    write_wav(&good, 48_000, 2, 0, 12_345);
    let queue = VecQueue::from_paths([bad, good]);
    let frames = play_to_end(&dir, 48_000, &queue);
    assert_eq!(frames, 12_345);
}

#[test]
fn a_track_with_an_absurd_sample_rate_is_skipped() {
    let dir = TempDir::new();
    let bad = dir.join("bad.wav");
    let good = dir.join("good.wav");
    write_wav(&bad, 4_294_967_291, 2, 0, 1000);
    write_wav(&good, 48_000, 2, 0, 12_345);
    let queue = VecQueue::from_paths([bad, good]);
    assert_eq!(play_to_end(&dir, 48_000, &queue), 12_345);
}

#[test]
fn a_resampler_panic_skips_to_the_next_track() {
    let dir = TempDir::new();
    let bad = dir.join("bad.wav");
    let good = dir.join("good.wav");
    write_wav(&bad, crate::decode::PANIC_TEST_RATE, 2, 0, 1000);
    write_wav(&good, 48_000, 2, 0, 12_345);
    let queue = VecQueue::from_paths([bad, good]);
    assert_eq!(play_to_end(&dir, 48_000, &queue), 12_345);
}

#[test]
fn same_format_tracks_play_back_to_back_at_exact_length() {
    let dir = TempDir::new();
    let a = dir.join("a.wav");
    let b = dir.join("b.wav");
    write_wav(&a, 48_000, 2, 0, 30_000);
    write_wav(&b, 48_000, 2, 30_000, 20_001);
    let queue = VecQueue::from_paths([a, b]);
    assert_eq!(play_to_end(&dir, 48_000, &queue), 50_001);
}

#[test]
fn without_gapless_every_frame_of_each_track_plays() {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, 44_100, 2, 0, 30_000);
    write_wav(&b, 48_000, 2, 0, 20_001);
    let queue = VecQueue::from_paths([a, b]);
    let config = |out: &std::path::Path| PlayerConfig {
        gapless: false,
        ..capture(out, 48_000)
    };
    let frames = play_to_end_with(&dir, config, &queue);
    assert_eq!(frames, 32_653 + 20_001);
}

/// The output buffer handler waits for a resume while a track plays out
/// paused, so the resume must wake it, or the next track never opens.
/// Realtime, so A is still playing when it pauses.
#[test]
fn without_gapless_a_resume_while_a_track_plays_out_goes_on_to_the_next() {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, 48_000, 2, 0, 24_000);
    write_wav(&b, 48_000, 2, 0, 4_800);
    let queue = VecQueue::from_paths([a, b]);
    let player = Player::new(
        PlayerConfig {
            output: OutputKind::Capture {
                path: None,
                rate: 48_000,
                channels: 2,
                realtime: true,
            },
            gapless: false,
            ..PlayerConfig::default()
        },
        |_| {},
    )
    .unwrap();
    play(&player, &queue, EntryId(0));
    let deadline = Instant::now() + Duration::from_secs(5);
    while player.status().entry != Some(EntryId(0)) {
        assert!(Instant::now() < deadline, "A never played");
        std::thread::sleep(Duration::from_millis(1));
    }
    player.pause();
    // Time for the output buffer handler to read the rest of A and wait for
    // the resume.
    std::thread::sleep(Duration::from_millis(100));
    player.resume();
    wait_stopped(&player);
    assert_eq!(player.shared.underruns.load(Ordering::Relaxed), 0);
}

fn skip_to(player: &Player, queue: &VecQueue, id: EntryId) {
    let entry = queue.entry(id).unwrap();
    let upcoming = upcoming_after(queue, id, 1);
    player.skip_to(PlayId::default(), entry, upcoming).unwrap();
}

#[test]
fn a_play_lifts_an_earlier_pause_and_a_skip_keeps_it_while_the_handler_is_busy() {
    type Controls = fn(&Player, &VecQueue);
    let cases: [(&str, Controls, PlaybackState); 8] = [
        (
            "play, pause",
            |player, queue| {
                play(player, queue, EntryId(1));
                player.pause();
            },
            PlaybackState::Paused,
        ),
        (
            "pause, play",
            |player, queue| {
                player.pause();
                play(player, queue, EntryId(1));
            },
            PlaybackState::Playing,
        ),
        (
            "pause, play, pause",
            |player, queue| {
                player.pause();
                play(player, queue, EntryId(1));
                player.pause();
            },
            PlaybackState::Paused,
        ),
        (
            "pause, play, toggle",
            |player, queue| {
                player.pause();
                play(player, queue, EntryId(1));
                player.toggle_pause();
            },
            PlaybackState::Paused,
        ),
        (
            "skip",
            |player, queue| skip_to(player, queue, EntryId(1)),
            PlaybackState::Playing,
        ),
        (
            "pause, skip",
            |player, queue| {
                player.pause();
                skip_to(player, queue, EntryId(1));
            },
            PlaybackState::Paused,
        ),
        (
            "pause, skip, toggle",
            |player, queue| {
                player.pause();
                skip_to(player, queue, EntryId(1));
                player.toggle_pause();
            },
            PlaybackState::Playing,
        ),
        (
            "stop, play, pause",
            |player, queue| {
                player.stop(PlayId::default()).unwrap();
                play(player, queue, EntryId(1));
                player.pause();
            },
            PlaybackState::Paused,
        ),
    ];
    for (name, controls, want) in cases {
        let dir = TempDir::new();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 48_000, 2, 0, 4_800);
        write_wav(&b, 48_000, 2, 0, 480_000);
        let (reached_tx, reached) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let queue = VecQueue::from_paths([a, b]);
        let config = PlayerConfig {
            output: OutputKind::Capture {
                path: None,
                rate: 48_000,
                channels: 2,
                realtime: true,
            },
            ..PlayerConfig::default()
        };
        // The first event keeps the output buffer handler busy until
        // `release` drops; the later ones return at once.
        let events = move |_| {
            let _ = reached_tx.send(());
            let _ = released.recv_timeout(Duration::from_secs(10));
        };
        let player = Player::new(config, events).unwrap();
        play(&player, &queue, EntryId(0));
        reached.recv_timeout(Duration::from_secs(5)).unwrap();

        controls(&player, &queue);
        assert_eq!(player.status().state, want, "{name}: before it is handled");
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while player.status().entry != Some(EntryId(1)) {
            assert!(Instant::now() < deadline, "{name}: B never started");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(player.status().state, want, "{name}");
    }
}

#[test]
fn the_engine_says_what_is_heard_and_when_playback_ends() {
    let dir = TempDir::new();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, 48_000, 2, 0, 9_600);
    write_wav(&b, 48_000, 2, 0, 9_600);
    let queue = VecQueue::from_paths([a, b]);
    let (events_tx, events) = mpsc::channel();
    let config = PlayerConfig {
        output: OutputKind::Capture {
            path: None,
            rate: 48_000,
            channels: 2,
            realtime: true,
        },
        ..PlayerConfig::default()
    };
    let player = Player::new(config, move |event| {
        let _ = events_tx.send(event);
    })
    .unwrap();
    play(&player, &queue, EntryId(0));
    let play = PlayId::default();
    let started = |entry, playthrough| Event::Started {
        play,
        entry: EntryId(entry),
        playthrough,
    };
    // Both are decoded at once, so the handler has nothing else to wake for.
    for expected in [started(0, 1), started(1, 2), Event::Ended { play }] {
        let event = events.recv_timeout(Duration::from_secs(5));
        assert_eq!(event, Ok(expected));
    }
}
