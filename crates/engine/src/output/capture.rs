//! A capture output: renders into a WAV file, or nowhere, in real time or as
//! fast as the audio comes, for tests and benchmarks.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::{OutputSpec, Renderer, Shared, Signal};
use crate::Result;
use crate::units::frames_to_duration;

const CAPTURE_BLOCK_FRAMES: usize = 1024;

pub(super) fn run_capture(
    make_renderer: impl FnOnce(OutputSpec) -> Renderer,
    spec: OutputSpec,
    path: Option<PathBuf>,
    realtime: bool,
    shared: &Shared,
    ready: &mpsc::SyncSender<Result<OutputSpec>>,
    signals: &Receiver<Signal>,
) {
    let mut writer = match path.map(|p| WavWriter::create(&p, spec)).transpose() {
        Ok(w) => w,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    let mut renderer = make_renderer(spec);
    let _ = ready.send(Ok(spec));

    let mut block = vec![0.0f32; CAPTURE_BLOCK_FRAMES * spec.channels];
    let block_time = frames_to_duration(CAPTURE_BLOCK_FRAMES as u64, spec.rate);
    let started = Instant::now();
    let mut rendered_blocks = 0u32;
    loop {
        let wait = if realtime {
            (started + block_time * rendered_blocks).saturating_duration_since(Instant::now())
        } else if renderer.available_frames() < CAPTURE_BLOCK_FRAMES {
            // As fast as possible, but never ahead of the output buffer
            // handler (and no busy loop while idle).
            Duration::from_millis(1)
        } else {
            Duration::ZERO
        };
        match signals.recv_timeout(wait) {
            // A capture never sleeps; wait out the rest of the block.
            Ok(Signal::Wake) => continue,
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }
        if !realtime
            && renderer.available_frames() < CAPTURE_BLOCK_FRAMES
            && shared.expecting_data.load(Ordering::Acquire)
        {
            continue;
        }
        let frames = renderer.render(&mut block);
        rendered_blocks = rendered_blocks.wrapping_add(1);
        // Realtime mode writes every block, silence included, like a device.
        // Fast mode writes only the frames that came from the ring, so the
        // file holds exactly the audio played (sample-exact lengths).
        let keep = if realtime {
            block.len()
        } else {
            frames * spec.channels
        };
        if let Some(w) = writer.as_mut()
            && keep > 0
            && let Err(err) = w.write(&block[..keep])
        {
            tracing::error!(err = %err, "capture write failed; capture stopped");
            // Finish what was written so the file stays valid.
            if let Some(w) = writer.take()
                && let Err(err) = w.finish()
            {
                tracing::error!(err = %err, "could not finish capture file");
            }
        }
    }
    if let Some(w) = writer
        && let Err(err) = w.finish()
    {
        tracing::error!(err = %err, "could not finish capture file");
    }
}

struct WavWriter {
    file: BufWriter<File>,
    data_bytes: u64,
}

impl WavWriter {
    /// Fails if anything already exists at `path`, so a capture can never
    /// overwrite a music file.
    fn create(path: &std::path::Path, spec: OutputSpec) -> Result<Self> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the capture output is our own file; create_new never overwrites"
        )]
        let file = File::options().write(true).create_new(true).open(path)?;
        let mut file = BufWriter::new(file);
        // `start` checked the range (1..=32), so this never truncates.
        let channels = u16::try_from(spec.channels).unwrap_or(u16::MAX);
        let block_align = channels * 4;
        file.write_all(b"RIFF\0\0\0\0WAVEfmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        file.write_all(&3u16.to_le_bytes())?; // IEEE float
        file.write_all(&channels.to_le_bytes())?;
        file.write_all(&spec.rate.to_le_bytes())?;
        file.write_all(&(spec.rate * u32::from(block_align)).to_le_bytes())?;
        file.write_all(&block_align.to_le_bytes())?;
        file.write_all(&32u16.to_le_bytes())?;
        file.write_all(b"data\0\0\0\0")?;
        Ok(Self {
            file,
            data_bytes: 0,
        })
    }

    /// Appends samples. Fails, writing nothing, once the data would pass the
    /// 4 GiB limit of WAV's 32-bit size fields; `finish` still works then.
    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        let bytes = samples.len() as u64 * 4;
        if self.data_bytes + bytes > u64::from(u32::MAX - 36) {
            return Err(std::io::Error::other(
                "capture reached the 4 GiB WAV size limit",
            ));
        }
        for s in samples {
            self.file.write_all(&s.to_le_bytes())?;
        }
        self.data_bytes += bytes;
        Ok(())
    }

    fn finish(mut self) -> std::io::Result<()> {
        let data = u32::try_from(self.data_bytes).unwrap_or(u32::MAX);
        self.file.seek(SeekFrom::Start(4))?;
        self.file
            .write_all(&data.saturating_add(36).to_le_bytes())?;
        self.file.seek(SeekFrom::Start(40))?;
        self.file.write_all(&data.to_le_bytes())?;
        self.file.flush()
    }
}

#[cfg(test)]
#[path = "../tests/output/capture_test.rs"]
mod tests;
