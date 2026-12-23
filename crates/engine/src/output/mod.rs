//! Each output runs on its own thread, which owns the output (cpal streams
//! are not `Send` on every platform) and drives one [`Renderer`]: a
//! [`device`] stream, or in tests a `capture` to a file.

#[cfg(any(test, feature = "test-util"))]
mod capture;
mod device;
mod render;

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait};

use self::device::run_device;
pub(crate) use self::render::{DiscardRange, Renderer, Shared};
use crate::{EngineError, Result};

#[cfg(any(test, feature = "test-util"))]
const CAPTURE_RATES: std::ops::RangeInclusive<u32> = 8_000..=384_000;
#[cfg(any(test, feature = "test-util"))]
const CAPTURE_CHANNELS: std::ops::RangeInclusive<usize> = 1..=32;

#[derive(Debug, Clone, PartialEq)]
pub enum OutputKind {
    /// `preferred` is an [`OutputDevice::id`]. Without one, or while it isn't
    /// connected, the system default plays.
    Device { preferred: Option<String> },
    /// For tests. The file must not exist yet; an existing file is never
    /// overwritten.
    #[cfg(any(test, feature = "test-util"))]
    Capture {
        path: Option<std::path::PathBuf>,
        rate: u32,
        channels: usize,
        /// Pace rendering in real time (like a device). When false, renders as
        /// fast as the output buffer handler can supply audio, without
        /// counting underruns.
        realtime: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    /// Stable across runs, so it can be saved.
    pub id: String,
    pub name: String,
}

/// The connected output devices. Slow on some systems, and it blocks for as
/// long as the sound server doesn't answer, so call it off the UI thread and
/// only when needed.
pub fn output_devices() -> Vec<OutputDevice> {
    match cpal::default_host().output_devices() {
        Ok(devices) => devices
            .filter_map(|device| {
                Some(OutputDevice {
                    id: device.id().ok()?.to_string(),
                    name: device.to_string(),
                })
            })
            .collect(),
        Err(err) => {
            tracing::warn!(%err, "could not list the audio outputs");
            Vec::new()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutputSpec {
    pub(crate) rate: u32,
    pub(crate) channels: usize,
}

/// A running output thread. Dropping it stops the output.
pub(crate) struct Output {
    signals: Sender<Signal>,
    thread: Option<JoinHandle<()>>,
}

pub(crate) enum Signal {
    Wake,
    Stop,
}

impl Output {
    /// Restarts a stream paused while idle. Call before anything that needs
    /// the callback to run.
    pub(crate) fn wake(&self) {
        let _ = self.signals.send(Signal::Wake);
    }

    pub(crate) fn waker(&self) -> Waker {
        Waker(self.signals.clone())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // An explicit stop, since a `Waker` may still hold the channel open.
        let _ = self.signals.send(Signal::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// [`Output::wake`] for threads that don't own the output.
#[derive(Clone)]
pub(crate) struct Waker(Sender<Signal>);

impl Waker {
    pub(crate) fn wake(&self) {
        let _ = self.0.send(Signal::Wake);
    }

    /// One tied to no output, and the receiving end of its wakes.
    #[cfg(test)]
    pub(crate) fn detached() -> (Self, mpsc::Receiver<Signal>) {
        let (tx, rx) = mpsc::channel();
        (Self(tx), rx)
    }
}

/// Starts the output. `make_renderer` is called on the output thread once the
/// output format is known, and again for each device tried after one fails
/// to open: the last call's renderer plays.
pub(crate) fn start(
    kind: OutputKind,
    shared: Arc<Shared>,
    make_renderer: impl FnMut(OutputSpec) -> Renderer + Send + 'static,
) -> Result<(Output, OutputSpec)> {
    #[cfg(any(test, feature = "test-util"))]
    if let OutputKind::Capture { rate, channels, .. } = &kind {
        if !CAPTURE_RATES.contains(rate) {
            return Err(EngineError::OutputConfig(format!(
                "capture rate {rate} Hz is outside {CAPTURE_RATES:?}"
            )));
        }
        if !CAPTURE_CHANNELS.contains(channels) {
            return Err(EngineError::OutputConfig(format!(
                "capture channel count {channels} is outside {CAPTURE_CHANNELS:?}"
            )));
        }
    }
    let (signals_tx, signals_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<OutputSpec>>(1);
    let thread = std::thread::Builder::new()
        .name("lune-output".into())
        .spawn(move || match kind {
            OutputKind::Device { preferred } => run_device(
                make_renderer,
                preferred.as_deref(),
                &shared,
                &ready_tx,
                &signals_rx,
            ),
            #[cfg(any(test, feature = "test-util"))]
            OutputKind::Capture {
                path,
                rate,
                channels,
                realtime,
            } => capture::run_capture(
                make_renderer,
                OutputSpec { rate, channels },
                path,
                realtime,
                &shared,
                &ready_tx,
                &signals_rx,
            ),
        })?;
    let spec = ready_rx.recv().map_err(|_| EngineError::EngineStopped)??;
    Ok((
        Output {
            signals: signals_tx,
            thread: Some(thread),
        },
        spec,
    ))
}

#[cfg(test)]
#[path = "../tests/output/mod_test.rs"]
mod tests;
