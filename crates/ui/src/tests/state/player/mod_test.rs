use std::cell::RefCell;
use std::rc::Rc;

use super::*;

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
        let mut player = Player::default();
        player.duration = end.as_secs_f64();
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
}

struct FakeControls(Rc<RefCell<Vec<Told>>>);

impl MediaControls for FakeControls {
    fn set_now_playing(&mut self, _: &NowPlaying) {}
    fn set_playback(&mut self, _: Playback) {}
    fn set_volume(&mut self, _: f64) {}
    fn set_shuffle(&mut self, on: bool) {
        self.0.borrow_mut().push(Told::Shuffle(on));
    }
    fn set_repeat(&mut self, repeat: Repeat) {
        self.0.borrow_mut().push(Told::Repeat(repeat));
    }
}

/// Shuffle is only turned off: the queue is shared with other tests, which
/// rely on its order.
#[test]
fn the_os_can_change_shuffle_and_repeat_and_is_told_only_of_changes() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let mut player = Player::default();
    player.media = Some(Box::new(FakeControls(Rc::clone(&told))));
    player.shuffle = true;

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
