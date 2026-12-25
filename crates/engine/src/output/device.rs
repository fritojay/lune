//! A device output: the cpal stream, opened on the preferred device or the
//! default, and watched for the preferred one coming and going.
//!
//! A device stream is paused while the engine is idle, so the OS doesn't
//! show the app as playing sound (e.g. KDE's taskbar speaker icon) and the
//! device can sleep.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};

use super::{OutputSpec, Renderer, Shared, Signal};
use crate::{EngineError, Result};

/// Largest callback buffer converted in one pass for non-f32 devices.
const SCRATCH_SAMPLES: usize = 1 << 16;
const IDLE_CHECK: Duration = Duration::from_millis(250);
/// Long enough that a quick pause and resume doesn't put the stream to sleep.
const SLEEP_AFTER: Duration = Duration::from_secs(2);
/// A restart can fail for a moment, e.g. while the system resumes from
/// suspend, so only this many failures in a row fail the output.
const RESTART_ATTEMPTS: u32 = 3;
/// How often an output checks whether the preferred device it watches is
/// connected.
const PREFERRED_CHECK: Duration = Duration::from_secs(5);
/// How much audio a PulseAudio stream asks for at a time; it holds twice
/// this. Left to the server, it holds about 2 seconds, so a pause, seek, or
/// volume change is heard that late.
#[cfg(target_os = "linux")]
const PULSE_REQUEST: Duration = Duration::from_millis(50);

pub(super) fn run_device(
    mut make_renderer: impl FnMut(OutputSpec) -> Renderer,
    preferred: Option<&str>,
    shared: &Shared,
    ready: &mpsc::SyncSender<Result<OutputSpec>>,
    signals: &Receiver<Signal>,
) {
    let host = cpal::default_host();
    let find = |id: &str| {
        let id = id.parse::<cpal::DeviceId>().ok()?;
        host.device_by_id(&id)
    };
    let opened = open_device(
        preferred,
        find,
        || host.default_output_device(),
        |device| build_device_stream(device, host.id(), &mut make_renderer),
    );
    let (stream, mut watch) = match opened {
        Ok(((stream, spec), watch)) => {
            let _ = ready.send(Ok(spec));
            match watch {
                Watch::Removal if !moves_streams(host.id()) => (stream, Watch::Nothing),
                watch => (stream, watch),
            }
        }
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    let mut sleeper = Sleeper::default();
    let mut checked = Instant::now();
    loop {
        match signals.recv_timeout(IDLE_CHECK) {
            Ok(Signal::Wake) => sleeper.wake(&stream, shared),
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                sleeper.check(&stream, shared, now);
                if let Some(preferred) = preferred.filter(|_| watch != Watch::Nothing)
                    && now.duration_since(checked) >= PREFERRED_CHECK
                {
                    checked = now;
                    let ids = host
                        .output_devices()
                        .map(|devices| devices.filter_map(|device| device.id().ok()));
                    if let Some(connected) = listed(ids, preferred) {
                        let (next, back) = watch.next(connected);
                        if back {
                            tracing::info!(
                                preferred,
                                "the preferred audio output is connected again"
                            );
                            shared.preferred_back.store(true, Ordering::Release);
                        } else if next != watch {
                            tracing::info!(
                                preferred,
                                "the preferred audio output went away; the sound server plays the stream elsewhere"
                            );
                        }
                        watch = next;
                    }
                }
            }
            Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    close_stream(stream, host.id());
}

/// On PulseAudio, dropping a stream the server has already removed never
/// returns, and waiting for it would keep the next output from opening.
#[cfg(target_os = "linux")]
fn close_stream(stream: impl Send + 'static, host: cpal::HostId) {
    if host != cpal::HostId::PulseAudio {
        drop(stream);
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("lune-stream-close".into())
        .spawn(move || drop(stream));
    if let Err(err) = spawned {
        tracing::warn!(%err, "could not close the audio stream in the background");
    }
}

#[cfg(not(target_os = "linux"))]
fn close_stream<S>(stream: S, _host: cpal::HostId) {
    drop(stream);
}

/// The part of a stream [`Sleeper`] drives, so tests can stand in for a
/// device.
trait Pausable {
    fn resume(&self) -> std::result::Result<(), cpal::Error>;
    fn suspend(&self) -> std::result::Result<(), cpal::Error>;
}

impl Pausable for cpal::Stream {
    fn resume(&self) -> std::result::Result<(), cpal::Error> {
        self.play()
    }

    fn suspend(&self) -> std::result::Result<(), cpal::Error> {
        self.pause()
    }
}

/// Pauses a stream once the engine has been idle for [`SLEEP_AFTER`], and
/// restarts it on a wake or as soon as the engine is busy again.
#[derive(Debug, Default)]
struct Sleeper {
    idle_since: Option<Instant>,
    asleep: bool,
    cannot_pause: bool,
    restart_failures: u32,
    /// [`RESTART_ATTEMPTS`] restarts failed. Like a failed stream, the output
    /// stays silent until the player is reopened.
    failed: bool,
}

impl Sleeper {
    fn wake(&mut self, stream: &impl Pausable, shared: &Shared) {
        self.idle_since = None;
        self.restart(stream, shared);
    }

    fn check(&mut self, stream: &impl Pausable, shared: &Shared, now: Instant) {
        if !shared.idle() {
            self.idle_since = None;
            // Audio can arrive without a wake, e.g. after a seek whose file
            // took longer than `SLEEP_AFTER` to open.
            self.restart(stream, shared);
            return;
        }
        if self.asleep || self.cannot_pause {
            return;
        }
        let since = *self.idle_since.get_or_insert(now);
        if now.duration_since(since) < SLEEP_AFTER {
            return;
        }
        match stream.suspend() {
            Ok(()) => self.asleep = true,
            Err(err) => {
                self.cannot_pause = true;
                tracing::info!(err = %err, "audio output keeps running while idle");
            }
        }
    }

    fn restart(&mut self, stream: &impl Pausable, shared: &Shared) {
        if !self.asleep || self.failed {
            return;
        }
        match stream.resume() {
            Ok(()) => {
                self.asleep = false;
                self.restart_failures = 0;
            }
            Err(err) if self.restart_failures + 1 < RESTART_ATTEMPTS => {
                self.restart_failures += 1;
                tracing::warn!(err = %err, "could not restart the audio output; will retry");
            }
            Err(err) => {
                self.failed = true;
                shared.output_failed.store(true, Ordering::Release);
                tracing::error!(err = %err, "could not restart the audio output");
            }
        }
    }
}

/// What an output watches its preferred device for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watch {
    /// None is preferred, or it is connected but won't open (e.g. held by
    /// another app): it would be found at once, and fail again.
    Nothing,
    /// The default plays in its place, until it is connected again.
    Return,
    /// It plays, until it goes away. Only on hosts that [`moves_streams`].
    Removal,
}

impl Watch {
    /// The watch after a check that found the preferred device `connected`,
    /// and whether to tell the player that it is back.
    fn next(self, connected: bool) -> (Self, bool) {
        match (self, connected) {
            (Self::Return, true) => (Self::Nothing, true),
            (Self::Removal, false) => (Self::Return, false),
            (watch, _) => (watch, false),
        }
    }
}

/// Whether `id` is among the listed devices, or `None` if the listing
/// failed, which says nothing about whether it is connected.
fn listed<E>(
    ids: std::result::Result<impl Iterator<Item = impl std::fmt::Display>, E>,
    id: &str,
) -> Option<bool> {
    Some(ids.ok()?.any(|listed| listed.to_string() == id))
}

/// Whether the host moves a stream whose device goes away to another device
/// instead of failing it, so the output has to notice that itself to move
/// back when the device returns.
fn moves_streams(host: cpal::HostId) -> bool {
    #[cfg(target_os = "linux")]
    return host == cpal::HostId::PulseAudio;
    #[cfg(not(target_os = "linux"))]
    {
        let _ = host;
        false
    }
}

/// Opens `preferred` if it is connected and opens, else the default, and
/// says what to watch the preferred device for.
fn open_device<D, T>(
    preferred: Option<&str>,
    find: impl Fn(&str) -> Option<D>,
    default: impl FnOnce() -> Option<D>,
    mut open: impl FnMut(&D) -> Result<T>,
) -> Result<(T, Watch)> {
    let watch = match preferred.map(|id| (id, find(id))) {
        None => Watch::Nothing,
        Some((_, Some(device))) => match open(&device) {
            Ok(opened) => return Ok((opened, Watch::Removal)),
            Err(err) => {
                tracing::warn!(
                    preferred,
                    %err,
                    "could not open the preferred audio output; using the default"
                );
                Watch::Nothing
            }
        },
        Some((_, None)) => {
            tracing::warn!(
                preferred,
                "the preferred audio output isn't connected; using the default"
            );
            Watch::Return
        }
    };
    let device = default().ok_or(EngineError::NoOutputDevice)?;
    open(&device).map(|opened| (opened, watch))
}

/// The buffer to ask `host` for: the host's own choice, except on
/// PulseAudio, whose server would buffer seconds.
fn buffer_size(
    host: cpal::HostId,
    supported: &cpal::SupportedBufferSize,
    rate: u32,
) -> cpal::BufferSize {
    #[cfg(target_os = "linux")]
    if host == cpal::HostId::PulseAudio {
        let frames = u32::try_from(crate::units::duration_to_frames(PULSE_REQUEST, rate))
            .unwrap_or(u32::MAX);
        return cpal::BufferSize::Fixed(match supported {
            cpal::SupportedBufferSize::Range { min, max } => frames.clamp(*min, (*max).max(*min)),
            cpal::SupportedBufferSize::Unknown => frames,
        });
    }
    let _ = (host, supported, rate);
    cpal::BufferSize::Default
}

fn build_device_stream(
    device: &cpal::Device,
    host: cpal::HostId,
    make_renderer: impl FnOnce(OutputSpec) -> Renderer,
) -> Result<(cpal::Stream, OutputSpec)> {
    let supported = device
        .default_output_config()
        .map_err(EngineError::output("reading the default output format"))?;
    let mut config = supported.config();
    config.buffer_size = buffer_size(host, supported.buffer_size(), config.sample_rate);
    let spec = OutputSpec {
        rate: config.sample_rate,
        channels: usize::from(config.channels),
    };
    let renderer = make_renderer(spec);
    tracing::info!(
        device = %device,
        rate = spec.rate,
        channels = spec.channels,
        format = ?supported.sample_format(),
        buffer = ?config.buffer_size,
        "opening output device"
    );
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_stream::<f32>(device, config, renderer),
        SampleFormat::I16 => build_stream::<i16>(device, config, renderer),
        SampleFormat::U16 => build_stream::<u16>(device, config, renderer),
        SampleFormat::I32 => build_stream::<i32>(device, config, renderer),
        SampleFormat::F64 => build_stream::<f64>(device, config, renderer),
        other => Err(EngineError::OutputConfig(format!(
            "unsupported device sample format {other:?}"
        ))),
    }?;
    stream
        .play()
        .map_err(EngineError::output("starting the stream"))?;
    Ok((stream, spec))
}

fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut renderer: Renderer,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    // Allocated here, before the stream starts, so the callback never allocates.
    let mut scratch = vec![0.0f32; SCRATCH_SAMPLES];
    let channels = usize::from(config.channels).max(1);
    let shared = renderer.shared();
    let callback = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        // REALTIME: no allocation, locks, I/O, or logging in here.
        let block = (SCRATCH_SAMPLES / channels) * channels;
        for piece in out.chunks_mut(block) {
            let tmp = &mut scratch[..piece.len()];
            let _ = renderer.render(tmp);
            for (d, s) in piece.iter_mut().zip(tmp.iter()) {
                *d = T::from_sample(*s);
            }
        }
    };
    let on_error = move |err: cpal::Error| {
        // Runs on cpal's error path, not inside the data callback.
        match err.kind() {
            // A glitch; macOS reports one now and then under load.
            ErrorKind::Xrun => tracing::debug!(err = %err, "audio output glitch"),
            kind if stream_failed(kind) => {
                shared.output_failed.store(true, Ordering::Release);
                tracing::error!(err = %err, "audio output failed");
            }
            _ => tracing::info!(err = %err, "audio output notice"),
        }
    };
    device
        .build_output_stream::<T, _, _>(config, callback, on_error, None)
        .map_err(EngineError::output("opening the output stream"))
}

/// Whether an error from a running stream means it has stopped producing
/// sound. A glitch (xrun), a route change the stream followed, or a refused
/// realtime priority leave it playing. Kinds added to cpal later count as
/// failures.
fn stream_failed(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
    )
}

#[cfg(test)]
#[path = "../tests/output/device_test.rs"]
mod tests;
