//! REVIEW RULE: everything reachable from [`Renderer::render`] runs on the
//! realtime audio thread. It must not allocate, lock, block, do I/O, or log.
//! It only reads from lock-free SPSC rings (rtrb) and touches atomics.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use rtrb::Consumer;

/// Values of [`Shared::pause`].
const UNPAUSED: u8 = 0;
const PAUSED: u8 = 1;
/// Silent like [`PAUSED`], until the output buffer handler takes the play
/// request sent since.
const PAUSED_UNTIL_PLAY: u8 = 2;

#[derive(Debug)]
pub(crate) struct Shared {
    /// Frames consumed from the ring (played or discarded). Written only by
    /// the callback.
    pub(crate) consumed: AtomicU64,
    /// Unless [`UNPAUSED`], the callback outputs silence and consumes
    /// nothing.
    pause: AtomicU8,
    /// Output volume, as `f32` bits.
    volume: AtomicU32,
    /// Set by the output buffer handler while more audio is coming, so an
    /// empty ring counts as an underrun rather than the end of playback.
    pub(crate) expecting_data: AtomicBool,
    /// Callbacks that ran out of audio while more was expected.
    pub(crate) underruns: AtomicU64,
    /// Set by `Player::play` until the output buffer handler has handled the
    /// request, so status reads "playing" (loading) instead of "stopped"
    /// meanwhile.
    /// Not used by the callback.
    pub(crate) starting: AtomicBool,
    /// Set by the output's error callback (e.g. the device was unplugged).
    /// Playback is silent until the output is reopened. Not used by the
    /// data callback.
    pub(crate) output_failed: AtomicBool,
    /// Set by the output thread when the preferred device it is standing in
    /// for is connected again. Not used by the data callback.
    pub(crate) preferred_back: AtomicBool,
    /// Set by the callback when its last buffer held no audio from the ring.
    pub(crate) silent: AtomicBool,
}

impl Shared {
    pub(crate) fn new() -> Self {
        Self {
            consumed: AtomicU64::new(0),
            pause: AtomicU8::new(UNPAUSED),
            volume: AtomicU32::new(1.0f32.to_bits()),
            expecting_data: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            starting: AtomicBool::new(false),
            output_failed: AtomicBool::new(false),
            preferred_back: AtomicBool::new(false),
            silent: AtomicBool::new(true),
        }
    }

    pub(crate) fn pause(&self) {
        self.pause.store(PAUSED, Ordering::Relaxed);
    }

    pub(crate) fn resume(&self) {
        self.pause.store(UNPAUSED, Ordering::Relaxed);
    }

    /// Call before sending a play request. A pause is lifted once the output
    /// buffer handler takes the request, so the old track isn't heard again.
    pub(crate) fn unpause_on_play(&self) {
        self.replace_pause(PAUSED, PAUSED_UNTIL_PLAY);
    }

    /// The output buffer handler took a play request. A pause made after the
    /// request was sent stays.
    pub(crate) fn play_taken(&self) {
        self.replace_pause(PAUSED_UNTIL_PLAY, UNPAUSED);
    }

    fn replace_pause(&self, from: u8, to: u8) {
        // Fails when there is nothing to replace.
        let _ = self
            .pause
            .compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// Whether the output holds still, also while a play request that lifts
    /// the pause is pending.
    pub(crate) fn holding(&self) -> bool {
        self.pause.load(Ordering::Relaxed) != UNPAUSED
    }

    /// Whether playback is paused, as far as the user is concerned: not once
    /// they asked to play something else.
    pub(crate) fn paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed) == PAUSED
    }

    /// Paused, or out of audio with none coming, so the device stream may
    /// sleep. Not used by the callback.
    pub(crate) fn idle(&self) -> bool {
        self.holding()
            || (self.silent.load(Ordering::Acquire)
                && !self.expecting_data.load(Ordering::Acquire)
                && !self.starting.load(Ordering::Acquire))
    }

    pub(crate) fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    /// Clamped to 0.0 to 1.0. A non-finite volume is ignored, so the
    /// callback never multiplies samples by NaN or infinity.
    pub(crate) fn set_volume(&self, volume: f32) {
        if volume.is_finite() {
            self.volume
                .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }
}

/// Frames `[from, to)` on the shared timeline that must be skipped rather
/// than played (stale audio after a seek, skip, stop, or queue edit).
/// Ranges are pushed in increasing order of `to`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DiscardRange {
    pub(crate) from: u64,
    pub(crate) to: u64,
}

pub(crate) struct Renderer {
    samples: Consumer<f32>,
    discards: Consumer<DiscardRange>,
    channels: usize,
    shared: Arc<Shared>,
    /// Local copy of `shared.consumed` (only this thread writes it).
    consumed: u64,
}

impl Renderer {
    pub(crate) fn new(
        samples: Consumer<f32>,
        discards: Consumer<DiscardRange>,
        channels: usize,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            samples,
            discards,
            channels: channels.max(1),
            shared,
            consumed: 0,
        }
    }

    /// Call before moving the renderer into the audio callback.
    pub(crate) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// Frames ready to play (ignoring pending discards).
    pub(crate) fn available_frames(&self) -> usize {
        self.samples.slots() / self.channels
    }

    /// Fills `out` (interleaved, device channel count) from the ring and
    /// returns how many frames came from the ring; the rest is silence.
    pub(crate) fn render(&mut self, out: &mut [f32]) -> usize {
        self.apply_discards();

        if self.shared.holding() {
            out.fill(0.0);
            self.shared.silent.store(true, Ordering::Release);
            return 0;
        }

        let volume = self.shared.volume();
        let frames_wanted = out.len() / self.channels;
        let mut written = 0usize;
        while written < frames_wanted {
            self.apply_discards();
            let limit = self.frames_until_next_discard();
            let n = (frames_wanted - written)
                .min(self.available_frames())
                .min(limit);
            if n == 0 {
                break;
            }
            let Ok(chunk) = self.samples.read_chunk(n * self.channels) else {
                break;
            };
            let (a, b) = chunk.as_slices();
            let dst = &mut out[written * self.channels..(written + n) * self.channels];
            let (dst_a, dst_b) = dst.split_at_mut(a.len());
            for (d, s) in dst_a.iter_mut().zip(a) {
                *d = s * volume;
            }
            for (d, s) in dst_b.iter_mut().zip(b) {
                *d = s * volume;
            }
            chunk.commit_all();
            written += n;
            self.consumed += n as u64;
        }
        self.shared.consumed.store(self.consumed, Ordering::Release);
        self.shared.silent.store(written == 0, Ordering::Release);

        if written < frames_wanted {
            out[written * self.channels..].fill(0.0);
            if self.shared.expecting_data.load(Ordering::Acquire) {
                self.shared.underruns.fetch_add(1, Ordering::Relaxed);
            }
        }
        written
    }

    fn apply_discards(&mut self) {
        loop {
            while let Ok(front) = self.discards.peek() {
                if front.to <= self.consumed {
                    let _ = self.discards.pop();
                } else {
                    break;
                }
            }
            let Some(to) = self.covering_range_end() else {
                break;
            };
            let want = (to - self.consumed) as usize;
            let n = want.min(self.available_frames());
            if n == 0 {
                break;
            }
            if let Ok(chunk) = self.samples.read_chunk(n * self.channels) {
                chunk.commit_all();
                self.consumed += n as u64;
            } else {
                break;
            }
            self.shared.consumed.store(self.consumed, Ordering::Release);
            if n < want {
                break; // the rest of the range hasn't been written yet
            }
        }
    }

    fn covering_range_end(&mut self) -> Option<u64> {
        let pos = self.consumed;
        let slots = self.discards.slots();
        let chunk = self.discards.read_chunk(slots).ok()?;
        let (a, b) = chunk.as_slices();
        // Not committing: this only peeks; ranges are popped once expired.
        a.iter()
            .chain(b)
            .filter(|r| r.from <= pos && pos < r.to)
            .map(|r| r.to)
            .max()
    }

    fn frames_until_next_discard(&mut self) -> usize {
        let pos = self.consumed;
        let slots = self.discards.slots();
        let Ok(chunk) = self.discards.read_chunk(slots) else {
            return usize::MAX;
        };
        let (a, b) = chunk.as_slices();
        a.iter()
            .chain(b)
            .filter(|r| r.from > pos)
            .map(|r| usize::try_from(r.from - pos).unwrap_or(usize::MAX))
            .min()
            .unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
#[path = "../tests/output/render_test.rs"]
mod tests;
