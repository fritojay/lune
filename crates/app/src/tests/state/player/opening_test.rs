use proptest::prelude::*;

use super::*;

fn status(
    state: PlaybackState,
    entry: Option<u64>,
    output_failed: bool,
    preferred_back: bool,
) -> Status {
    Status {
        state,
        entry: entry.map(EntryId),
        playthrough: 1,
        position: Duration::from_secs(42),
        duration: None,
        underruns: 0,
        output_failed,
        preferred_back,
        output_rate: 48_000,
        output_channels: 2,
    }
}

fn opening(last_start: Option<Instant>, failures: u32) -> Opening {
    Opening {
        last_start,
        failures,
        ..Opening::default()
    }
}

#[test]
fn the_output_is_opened_again_when_missing_failed_or_its_preferred_device_is_back() {
    let now = Instant::now();
    let fine = status(PlaybackState::Playing, Some(1), false, false);
    let failed = status(PlaybackState::Playing, Some(1), true, false);
    let back = status(PlaybackState::Paused, Some(1), false, true);
    for (status, last_start, due) in [
        (None, None, true),
        (None, Some(now), false),
        (None, Some(now - REOPEN_EVERY), true),
        (Some(&fine), Some(now - REOPEN_EVERY), false),
        (Some(&failed), Some(now - REOPEN_EVERY), true),
        (Some(&failed), Some(now), false),
        (Some(&back), Some(now - REOPEN_EVERY), true),
    ] {
        assert_eq!(
            opening(last_start, 0).due(status, now),
            due,
            "{status:?} {last_start:?}"
        );
    }
}

#[test]
fn each_failed_open_doubles_the_wait_up_to_a_limit() {
    let now = Instant::now();
    let mut waits = Vec::new();
    for failures in 0..10 {
        let wait = (1..=60)
            .map(Duration::from_secs)
            .find(|&wait| opening(Some(now - wait), failures).due(None, now))
            .unwrap();
        waits.push(wait.as_secs());
    }
    assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30, 30, 30, 30]);
    assert!(opening(None, u32::MAX).due(None, now));
}

#[test]
fn no_open_starts_while_one_is_running() {
    let now = Instant::now();
    let mut opening = Opening::default();
    assert!(opening.start(None, None, now));
    assert!(!opening.due(None, now + REOPEN_AT_MOST_EVERY));
    assert!(!opening.start(None, None, now));
    assert_eq!(opening.finish(Ok::<_, ()>(())), Finished::Opened((), None));
}

proptest! {
    /// An open is redone only if the last device asked for while it ran
    /// isn't the one it opens.
    #[test]
    fn an_open_is_redone_when_another_device_is_asked_for_while_it_runs(
        device in prop::option::of(0..3u8),
        asked in prop::collection::vec(prop::option::of(0..3u8), 0..6),
        opens in any::<bool>(),
    ) {
        let name = |device: Option<u8>| device.map(|d| d.to_string());
        let now = Instant::now();
        let mut opening = Opening::default();
        prop_assert!(opening.start(name(device).as_deref(), None, now));
        for &other in &asked {
            prop_assert!(!opening.start(name(other).as_deref(), None, now));
        }
        let finished = opening.finish(if opens { Ok(()) } else { Err(()) });
        let redo = asked.last().is_some_and(|&last| last != device);
        prop_assert_eq!(matches!(finished, Finished::Again(_)), redo);
        if redo {
            prop_assert_eq!(finished, Finished::Again(opens.then_some(())));
        }
    }
}

#[test]
fn a_new_output_goes_on_from_where_the_old_one_was_after_opens_that_fail() {
    let now = Instant::now();
    let resume = (EntryId(3), Duration::from_secs(42), true);
    let mut opening = Opening::default();
    assert!(opening.start(None, Some(resume), now));
    assert_eq!(
        opening.finish(Err::<(), _>("busy")),
        Finished::Failed("busy", true)
    );
    assert!(opening.start(None, None, now));
    assert_eq!(
        opening.finish(Err::<(), _>("busy")),
        Finished::Failed("busy", false)
    );
    assert!(opening.start(None, None, now));
    assert_eq!(
        opening.finish(Ok::<_, ()>(())),
        Finished::Opened((), Some(resume))
    );
    assert!(opening.start(None, None, now));
    assert_eq!(opening.finish(Ok::<_, ()>(())), Finished::Opened((), None));
    assert!(opening.start(None, None, now));
    assert_eq!(
        opening.finish(Err::<(), _>("gone")),
        Finished::Failed("gone", true)
    );
}

#[derive(Debug, Clone)]
enum WhileOpening {
    FailedOpen,
    TogglePause,
    Seek(u64),
    ChooseTrack,
}

proptest! {
    /// While no output opens, what the user does changes where the next one
    /// goes on from, so it never starts what they paused or moved away from.
    #[test]
    fn a_new_output_goes_on_from_what_the_user_left_while_there_was_none(
        playing in any::<bool>(),
        steps in prop::collection::vec(
            prop_oneof![
                Just(WhileOpening::FailedOpen),
                Just(WhileOpening::TogglePause),
                (0..600u64).prop_map(WhileOpening::Seek),
                Just(WhileOpening::ChooseTrack),
            ],
            0..12,
        ),
    ) {
        let now = Instant::now();
        let mut model = Some((EntryId(3), Duration::from_secs(42), playing));
        let mut opening = Opening::default();
        prop_assert!(opening.start(None, model, now));
        prop_assert_eq!(opening.finish(Err::<(), _>(())), Finished::Failed((), true));
        for step in steps {
            match step {
                WhileOpening::FailedOpen => {
                    prop_assert!(opening.start(None, None, now));
                    prop_assert!(matches!(opening.finish(Err::<(), _>(())), Finished::Failed(..)));
                }
                WhileOpening::TogglePause => {
                    if let Some((_, _, playing)) = &mut model {
                        *playing = !*playing;
                    }
                    prop_assert_eq!(opening.toggle_resume(), model.map(|(_, _, p)| p));
                }
                WhileOpening::Seek(secs) => {
                    if let Some((_, at, _)) = &mut model {
                        *at = Duration::from_secs(secs);
                    }
                    opening.seek_resume(Duration::from_secs(secs));
                }
                WhileOpening::ChooseTrack => {
                    prop_assert_eq!(opening.forget_resume(), model.take().is_some());
                }
            }
            prop_assert_eq!(opening.resumes_playing(), model.map(|(_, _, p)| p));
        }
        prop_assert!(opening.start(None, None, now));
        prop_assert_eq!(opening.finish(Ok::<_, ()>(())), Finished::Opened((), model));
    }
}

#[test]
fn a_new_output_goes_on_from_the_entry_heard_and_starts_it_only_if_it_was_playing() {
    let at = Duration::from_secs(42);
    for (state, entry, resume) in [
        (
            PlaybackState::Playing,
            Some(3),
            Some((EntryId(3), at, true)),
        ),
        (
            PlaybackState::Paused,
            Some(3),
            Some((EntryId(3), at, false)),
        ),
        (PlaybackState::Stopped, None, None),
        (PlaybackState::Playing, None, None),
    ] {
        assert_eq!(
            resume_from(&status(state, entry, false, false)),
            resume,
            "{state:?}"
        );
    }
}
