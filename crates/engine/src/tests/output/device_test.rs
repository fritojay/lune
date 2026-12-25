use std::cell::Cell;

use super::*;

#[test]
fn only_errors_that_stop_the_stream_count_as_a_failed_output() {
    for kind in [
        ErrorKind::Xrun,
        ErrorKind::DeviceChanged,
        ErrorKind::RealtimeDenied,
    ] {
        assert!(!stream_failed(kind), "{kind:?}");
    }
    for kind in [
        ErrorKind::DeviceNotAvailable,
        ErrorKind::StreamInvalidated,
        ErrorKind::BackendError,
        ErrorKind::Other,
    ] {
        assert!(stream_failed(kind), "{kind:?}");
    }
}

struct FakeStream {
    playing: Cell<bool>,
    resumes: Cell<u32>,
    suspends: Cell<u32>,
    /// How many of the next resumes fail.
    failing_resumes: Cell<u32>,
    fail_suspend: bool,
}

impl FakeStream {
    fn running() -> Self {
        Self {
            playing: Cell::new(true),
            resumes: Cell::new(0),
            suspends: Cell::new(0),
            failing_resumes: Cell::new(0),
            fail_suspend: false,
        }
    }
}

impl Pausable for FakeStream {
    fn resume(&self) -> std::result::Result<(), cpal::Error> {
        self.resumes.set(self.resumes.get() + 1);
        if self.failing_resumes.get() > 0 {
            self.failing_resumes.set(self.failing_resumes.get() - 1);
            return Err(cpal::Error::new(ErrorKind::DeviceNotAvailable));
        }
        self.playing.set(true);
        Ok(())
    }

    fn suspend(&self) -> std::result::Result<(), cpal::Error> {
        self.suspends.set(self.suspends.get() + 1);
        if self.fail_suspend {
            return Err(cpal::Error::new(ErrorKind::UnsupportedOperation));
        }
        self.playing.set(false);
        Ok(())
    }
}

fn put_to_sleep(stream: &FakeStream, shared: &Shared, start: Instant) -> Sleeper {
    let mut sleeper = Sleeper::default();
    sleeper.check(stream, shared, start);
    sleeper.check(stream, shared, start + SLEEP_AFTER);
    assert!(!stream.playing.get(), "setup: the stream did not sleep");
    sleeper
}

#[test]
fn the_stream_sleeps_only_after_staying_idle() {
    let (stream, shared) = (FakeStream::running(), Shared::new());
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut sleeper = Sleeper::default();
    sleeper.check(&stream, &shared, at(0));
    sleeper.check(&stream, &shared, at(1999));
    assert!(stream.playing.get());

    shared.expecting_data.store(true, Ordering::Release);
    sleeper.check(&stream, &shared, at(2000));
    shared.expecting_data.store(false, Ordering::Release);
    sleeper.check(&stream, &shared, at(2100));
    sleeper.check(&stream, &shared, at(4099));
    assert!(stream.playing.get(), "activity resets the wait");
    sleeper.check(&stream, &shared, at(4100));
    assert!(!stream.playing.get());
}

#[test]
fn a_busy_stream_never_sleeps() {
    let (stream, shared) = (FakeStream::running(), Shared::new());
    shared.expecting_data.store(true, Ordering::Release);
    let start = Instant::now();
    let mut sleeper = Sleeper::default();
    for s in 0..10 {
        sleeper.check(&stream, &shared, start + Duration::from_secs(s));
    }
    assert!(stream.playing.get());
}

#[test]
fn a_wake_restarts_a_sleeping_stream_and_resets_the_wait() {
    let (stream, shared) = (FakeStream::running(), Shared::new());
    let start = Instant::now();
    let mut sleeper = put_to_sleep(&stream, &shared, start);
    sleeper.wake(&stream, &shared);
    assert!(stream.playing.get());
    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 2);
    assert!(stream.playing.get(), "it slept again without a full wait");
}

#[test]
fn a_sleeping_stream_restarts_when_audio_arrives_without_a_wake() {
    let (stream, shared) = (FakeStream::running(), Shared::new());
    let start = Instant::now();
    let mut sleeper = put_to_sleep(&stream, &shared, start);
    // E.g. a seek whose file took longer than SLEEP_AFTER to open.
    shared.expecting_data.store(true, Ordering::Release);
    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 2);
    assert!(stream.playing.get());
}

#[test]
fn a_stream_that_cannot_pause_keeps_running_and_stops_trying() {
    let stream = FakeStream {
        fail_suspend: true,
        ..FakeStream::running()
    };
    let shared = Shared::new();
    let start = Instant::now();
    let mut sleeper = Sleeper::default();
    sleeper.check(&stream, &shared, start);
    for s in 1..=5 {
        sleeper.check(&stream, &shared, start + SLEEP_AFTER * s);
    }
    assert_eq!(stream.suspends.get(), 1, "it kept trying to pause");
    sleeper.wake(&stream, &shared);
    assert!(stream.playing.get());
    assert_eq!(stream.resumes.get(), 0);
    assert!(!shared.output_failed.load(Ordering::Acquire));
}

#[test]
fn a_failed_restart_is_retried_on_the_next_wake() {
    let stream = FakeStream::running();
    let shared = Shared::new();
    let mut sleeper = put_to_sleep(&stream, &shared, Instant::now());
    stream.failing_resumes.set(1);
    sleeper.wake(&stream, &shared);
    assert!(!stream.playing.get());
    sleeper.wake(&stream, &shared);
    assert!(stream.playing.get());
    assert!(!shared.output_failed.load(Ordering::Acquire));
}

#[test]
fn a_failed_restart_is_retried_once_audio_is_coming() {
    let stream = FakeStream::running();
    let shared = Shared::new();
    let start = Instant::now();
    let mut sleeper = put_to_sleep(&stream, &shared, start);
    stream.failing_resumes.set(1);
    sleeper.wake(&stream, &shared);
    shared.expecting_data.store(true, Ordering::Release);
    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 2);
    assert!(stream.playing.get());
}

#[test]
fn only_restarts_failing_in_a_row_fail_the_output() {
    let stream = FakeStream::running();
    let shared = Shared::new();
    let start = Instant::now();
    let mut sleeper = put_to_sleep(&stream, &shared, start);
    stream.failing_resumes.set(RESTART_ATTEMPTS - 1);
    for _ in 0..RESTART_ATTEMPTS {
        sleeper.wake(&stream, &shared);
    }
    assert!(stream.playing.get());

    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 2);
    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 3);
    assert!(
        !stream.playing.get(),
        "setup: the stream did not sleep again"
    );
    stream.failing_resumes.set(RESTART_ATTEMPTS - 1);
    for _ in 0..RESTART_ATTEMPTS {
        sleeper.wake(&stream, &shared);
    }
    assert!(stream.playing.get());
    assert!(!shared.output_failed.load(Ordering::Acquire));
}

#[test]
fn restarts_that_keep_failing_fail_the_output_for_good() {
    let stream = FakeStream {
        failing_resumes: Cell::new(u32::MAX),
        ..FakeStream::running()
    };
    let shared = Shared::new();
    let start = Instant::now();
    let mut sleeper = put_to_sleep(&stream, &shared, start);
    for _ in 1..RESTART_ATTEMPTS {
        sleeper.wake(&stream, &shared);
    }
    assert!(!shared.output_failed.load(Ordering::Acquire));
    sleeper.wake(&stream, &shared);
    assert!(shared.output_failed.load(Ordering::Acquire));

    sleeper.wake(&stream, &shared);
    shared.expecting_data.store(true, Ordering::Release);
    sleeper.check(&stream, &shared, start + SLEEP_AFTER * 2);
    assert_eq!(
        stream.resumes.get(),
        RESTART_ATTEMPTS,
        "a failed output was restarted"
    );
}

#[test]
fn the_preferred_device_plays_when_it_opens_and_else_the_default_in_its_place() {
    let find = |id: &str| ["usb", "busy"].contains(&id).then(|| id.to_owned());
    let open = |device: &String| match device.as_str() {
        "busy" => Err(EngineError::OutputConfig("held by another app".into())),
        device => Ok(device.to_owned()),
    };
    // (preferred, default, the device that plays and what to watch the
    // preferred one for)
    for (preferred, default, chosen) in [
        (Some("usb"), Some("default"), Some(("usb", Watch::Removal))),
        (
            Some("gone"),
            Some("default"),
            Some(("default", Watch::Return)),
        ),
        (
            Some("busy"),
            Some("default"),
            Some(("default", Watch::Nothing)),
        ),
        (None, Some("default"), Some(("default", Watch::Nothing))),
        (Some("gone"), None, None),
        (Some("busy"), None, None),
        (Some("busy"), Some("busy"), None),
        (None, Some("busy"), None),
        (None, None, None),
    ] {
        assert_eq!(
            open_device(preferred, find, || default.map(str::to_owned), open).ok(),
            chosen.map(|(device, watch)| (device.to_owned(), watch)),
            "{preferred:?}, {default:?}"
        );
    }
}

#[test]
fn a_preferred_device_that_goes_away_is_watched_until_it_is_back() {
    // (watch, connected, next watch, whether the player hears it's back)
    for (watch, connected, next) in [
        (Watch::Removal, true, (Watch::Removal, false)),
        (Watch::Removal, false, (Watch::Return, false)),
        (Watch::Return, false, (Watch::Return, false)),
        (Watch::Return, true, (Watch::Nothing, true)),
        (Watch::Nothing, true, (Watch::Nothing, false)),
        (Watch::Nothing, false, (Watch::Nothing, false)),
    ] {
        assert_eq!(watch.next(connected), next, "{watch:?}, {connected}");
    }
}

#[test]
fn a_listing_that_fails_says_nothing_about_whether_a_device_is_connected() {
    let ok = |ids: &'static [&'static str]| Ok::<_, ()>(ids.iter());
    assert_eq!(listed(ok(&["hdmi", "usb"]), "usb"), Some(true));
    assert_eq!(listed(ok(&["hdmi"]), "usb"), Some(false));
    assert_eq!(listed(ok(&[]), "usb"), Some(false));
    assert_eq!(listed(Err::<std::slice::Iter<&str>, _>(()), "usb"), None);
}

#[cfg(target_os = "linux")]
#[test]
fn the_linux_build_includes_the_pulseaudio_host_whose_streams_move() {
    assert!(cpal::ALL_HOSTS.contains(&cpal::HostId::PulseAudio));
    assert!(moves_streams(cpal::HostId::PulseAudio));
    assert!(!moves_streams(cpal::HostId::Alsa));
}

#[cfg(target_os = "linux")]
#[test]
fn only_a_pulseaudio_stream_that_never_closes_is_not_waited_for() {
    struct Closing {
        release: Receiver<()>,
        closed: mpsc::Sender<()>,
    }
    impl Drop for Closing {
        fn drop(&mut self) {
            let _ = self.release.recv();
            let _ = self.closed.send(());
        }
    }
    let wait = Duration::from_secs(5);
    for (host, waits) in [
        (cpal::HostId::PulseAudio, false),
        (cpal::HostId::Alsa, true),
    ] {
        let (release, released) = mpsc::channel();
        let (closed_tx, closed) = mpsc::channel();
        let (returned_tx, returned) = mpsc::channel();
        let stream = Closing {
            release: released,
            closed: closed_tx,
        };
        std::thread::spawn(move || {
            close_stream(stream, host);
            let _ = returned_tx.send(());
        });
        if waits {
            assert!(
                returned.recv_timeout(Duration::from_millis(100)).is_err(),
                "{host:?}"
            );
        } else {
            assert!(returned.recv_timeout(wait).is_ok(), "{host:?}");
        }
        release.send(()).unwrap();
        assert!(closed.recv_timeout(wait).is_ok(), "{host:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_pulseaudio_stream_buffers_a_fraction_of_a_second_within_what_the_device_allows() {
    use cpal::{BufferSize, HostId, SupportedBufferSize};
    let range = |min, max| SupportedBufferSize::Range { min, max };
    let pulse = |supported, rate| buffer_size(HostId::PulseAudio, &supported, rate);
    assert_eq!(pulse(range(1, 1 << 20), 48_000), BufferSize::Fixed(2400));
    assert_eq!(pulse(range(1, 1 << 20), 44_100), BufferSize::Fixed(2205));
    assert_eq!(
        pulse(SupportedBufferSize::Unknown, 48_000),
        BufferSize::Fixed(2400)
    );
    assert_eq!(pulse(range(4096, 1 << 20), 48_000), BufferSize::Fixed(4096));
    assert_eq!(pulse(range(1, 1024), 48_000), BufferSize::Fixed(1024));
    assert_eq!(
        pulse(range(1, 1 << 20), u32::MAX),
        BufferSize::Fixed(1 << 20)
    );
    assert_eq!(
        buffer_size(HostId::Alsa, &range(1, 1 << 20), 48_000),
        BufferSize::Default
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn other_hosts_pick_their_own_buffer() {
    let host = cpal::default_host().id();
    let supported = cpal::SupportedBufferSize::Range {
        min: 1,
        max: 1 << 20,
    };
    assert_eq!(
        buffer_size(host, &supported, 48_000),
        cpal::BufferSize::Default
    );
}
