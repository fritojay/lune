use std::cell::RefCell;
use std::rc::Rc;

use lune_engine::EntryId;

use super::*;
use crate::test_util::services;

fn player() -> Player {
    Player::new(&WindowState::default(), &Settings::default(), services())
}

#[test]
fn the_os_can_seek_up_to_the_end_of_the_track_but_not_past_it() {
    let start = Duration::from_secs(42);
    let end = Duration::from_secs(180);
    for (to, expected) in [
        (Duration::ZERO, Duration::ZERO),
        (end, end),
        (end + Duration::from_micros(1), start),
        (Duration::MAX, start),
    ] {
        let mut player = player();
        player.shown.duration = end.as_secs_f64();
        player
            .opening
            .start(None, Some((EntryId(3), start, false)), Instant::now());
        player.media_command(MediaCommand::Seek(to));
        assert_eq!(
            player.opening.finish(Ok::<_, ()>(())),
            Finished::Opened((), Some((EntryId(3), expected, false))),
            "{to:?}"
        );
    }
}

#[derive(Debug, PartialEq)]
enum Told {
    Shuffle(bool),
    Repeat(Repeat),
    Playback(Playback),
}

struct FakeControls(Rc<RefCell<Vec<Told>>>);

impl MediaControls for FakeControls {
    fn set_now_playing(&mut self, _: &NowPlaying) {}
    fn set_playback(&mut self, playback: Playback) {
        self.0.borrow_mut().push(Told::Playback(playback));
    }
    fn set_volume(&mut self, _: f64) {}
    fn set_shuffle(&mut self, on: bool) {
        self.0.borrow_mut().push(Told::Shuffle(on));
    }
    fn set_repeat(&mut self, repeat: Repeat) {
        self.0.borrow_mut().push(Told::Repeat(repeat));
    }
}

#[test]
fn the_os_can_change_shuffle_and_repeat_and_is_told_only_of_changes() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut player = player();
    player.media = Some(Box::new(FakeControls(Rc::clone(&told))));
    player.shown.shuffle = true;

    for _ in 0..2 {
        player.media_command(MediaCommand::SetShuffle(false));
    }
    assert!(!player.shuffle());
    assert_eq!(told.take(), [Told::Shuffle(false)]);

    for repeat in [Repeat::One, Repeat::All, Repeat::Off] {
        for _ in 0..2 {
            player.media_command(MediaCommand::SetRepeat(repeat));
        }
        assert_eq!(player.repeat(), repeat);
        assert_eq!(told.take(), [Told::Repeat(repeat)]);
    }
    player.cycle_repeat();
    assert_eq!(told.take(), [Told::Repeat(Repeat::All)]);
    player.set_repeat(Repeat::Off);
}

#[test]
fn the_os_is_told_of_a_pause_resume_and_stop_while_there_is_no_output() {
    let at = Duration::from_secs(42);
    let seeked = Duration::from_secs(60);
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut player = player();
    player.media = Some(Box::new(FakeControls(Rc::clone(&told))));
    player.shown.duration = 180.;
    player
        .opening
        .start(None, Some((EntryId(3), at, true)), Instant::now());

    for (command, expected) in [
        (MediaCommand::Play, None),
        (MediaCommand::Pause, Some(Playback::Paused(at))),
        (MediaCommand::Pause, None),
        (MediaCommand::Play, Some(Playback::Playing(at))),
        (MediaCommand::Seek(seeked), None),
        (MediaCommand::Toggle, Some(Playback::Paused(seeked))),
        (MediaCommand::Stop, Some(Playback::Stopped)),
        (MediaCommand::Toggle, None),
    ] {
        player.media_command(command.clone());
        let expected: Vec<Told> = expected.map(Told::Playback).into_iter().collect();
        assert_eq!(told.take(), expected, "{command:?}");
    }
}

#[test]
fn a_change_of_the_position_alone_is_told_apart_from_the_rest() {
    let before = Shown {
        position: 1.,
        title: "Song".to_owned(),
        ..Shown::default()
    };
    let moved = Shown {
        position: 2.,
        ..before.clone()
    };
    let playing = Shown {
        playing: true,
        ..moved.clone()
    };
    assert_eq!(before.change_to(&before), None);
    assert_eq!(before.change_to(&moved), Some(Change::Position));
    assert_eq!(moved.change_to(&playing), Some(Change::Playback));
    assert_eq!(before.change_to(&playing), Some(Change::Playback));
}

#[test]
fn changed_settings_take_effect_on_the_player() {
    let mut player = player();
    let before = Settings::default();
    let after = Settings {
        gapless: !before.gapless,
        output_device: Some("alsa:usb".to_owned()),
        ..before.clone()
    };
    player.apply_settings(&before, &after);
    assert_eq!(player.gapless, after.gapless);
    assert_eq!(player.output_device, after.output_device);
}
