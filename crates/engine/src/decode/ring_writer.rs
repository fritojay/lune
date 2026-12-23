//! Writes converted audio into the audio output buffer (the ring), and has
//! the renderer discard what is in it but no longer wanted.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::Producer;

use crate::output::{DiscardRange, Shared, Waker};

pub(super) struct RingWriter {
    channels: usize,
    shared: Arc<Shared>,
    /// Audio in the output's rate and channels, for the renderer to play.
    ring: Producer<f32>,
    discards: Producer<DiscardRange>,
    /// Discards that didn't fit in their ring yet (kept in order).
    pending_discards: VecDeque<DiscardRange>,
    /// The discards the renderer may not have applied yet, as one range. What
    /// they cover still takes up room in the ring.
    discarding: DiscardRange,
    /// Woken after a discard is pushed (a stream asleep while paused must
    /// still apply it, or the status keeps showing the discarded audio) and
    /// when audio first arrives after one.
    wake: Waker,
    /// Frames pushed into the ring so far (the timeline's write position).
    written: u64,
    /// Converted audio that didn't fit in the ring yet.
    pending: Vec<f32>,
    /// Samples at the start of `pending` already in the ring.
    pending_pushed: usize,
    /// True after a deliberate discard (play, seek, skip, stop, queue edit)
    /// until new audio reaches the ring. The silence meanwhile is expected,
    /// so it is not counted as an underrun.
    refilling: bool,
}

impl RingWriter {
    pub(super) fn new(
        channels: usize,
        shared: Arc<Shared>,
        ring: Producer<f32>,
        discards: Producer<DiscardRange>,
        wake: Waker,
    ) -> Self {
        Self {
            channels,
            shared,
            ring,
            discards,
            pending_discards: VecDeque::new(),
            discarding: DiscardRange::default(),
            wake,
            written: 0,
            pending: Vec::new(),
            pending_pushed: 0,
            refilling: false,
        }
    }

    /// Where converted audio is added, to be pushed by [`Self::push`].
    pub(super) fn pending(&mut self) -> &mut Vec<f32> {
        &mut self.pending
    }

    /// Whether audio still waits for room in the ring.
    pub(super) fn has_pending(&self) -> bool {
        self.pending_pushed < self.pending.len()
    }

    /// Timeline frame at which the next audio added to [`Self::pending`]
    /// plays.
    pub(super) fn end(&self) -> u64 {
        let pending = self.pending.len() - self.pending_pushed;
        self.written + (pending / self.channels) as u64
    }

    pub(super) fn unplayed_frames(&self) -> u64 {
        self.written
            .saturating_sub(self.shared.consumed.load(Ordering::Acquire))
    }

    /// Also until the renderer has applied a discard: a full ring takes only
    /// a little new audio before that.
    pub(super) fn refilling(&self) -> bool {
        self.refilling || self.until_discard().is_some()
    }

    /// Frames left to play before the renderer applies a discard, which makes
    /// room in the ring. `None` if there is none to apply.
    pub(super) fn until_discard(&self) -> Option<u64> {
        let consumed = self.shared.consumed.load(Ordering::Acquire);
        let DiscardRange { from, to } = self.discarding;
        (consumed < to).then(|| from.saturating_sub(consumed))
    }

    /// Silence is expected until new audio reaches the ring, whose first
    /// audio wakes the output, as it may sleep meanwhile.
    pub(super) fn expect_gap(&mut self) {
        self.refilling = true;
    }

    /// Pushes the discards and the audio waiting for room.
    pub(super) fn push(&mut self) {
        self.push_discards();
        self.push_pending();
    }

    pub(super) fn discard_all(&mut self) {
        self.discard(0);
        self.pending.clear();
        self.pending_pushed = 0;
    }

    /// `from` can be past what is in the ring: with it full, the end of the
    /// track before `from` may still be waiting in `pending`. Those frames
    /// are kept; only what lies at or after `from` is dropped.
    pub(super) fn discard_from(&mut self, from: u64) {
        self.discard(from);
        self.pending.drain(..self.pending_pushed);
        self.pending_pushed = 0;
        let keep = usize::try_from(from.saturating_sub(self.written))
            .unwrap_or(usize::MAX)
            .min(self.pending.len() / self.channels);
        self.pending.truncate(keep * self.channels);
    }

    fn discard(&mut self, from: u64) {
        self.refilling = true;
        // Before the callback sees the discard: opening or seeking what plays
        // instead can take a while, and the silence until then is no underrun.
        self.shared.expecting_data.store(false, Ordering::Release);
        if self.written > from {
            let to = self.written;
            let earliest = match self.until_discard() {
                Some(_) => from.min(self.discarding.from),
                None => from,
            };
            self.discarding = DiscardRange { from: earliest, to };
            self.pending_discards.push_back(DiscardRange { from, to });
        }
        self.push_discards();
    }

    fn push_discards(&mut self) {
        let mut pushed = false;
        while let Some(&range) = self.pending_discards.front() {
            if self.discards.push(range).is_err() {
                break; // full; retried on the next push
            }
            self.pending_discards.pop_front();
            pushed = true;
        }
        if pushed {
            self.wake.wake();
        }
    }

    fn push_pending(&mut self) {
        let remaining = self.pending.len() - self.pending_pushed;
        let n = remaining.min(self.ring.slots() / self.channels * self.channels);
        if n == 0 {
            return;
        }
        if let Ok(mut chunk) = self.ring.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            let src = &self.pending[self.pending_pushed..self.pending_pushed + n];
            a.copy_from_slice(&src[..a.len()]);
            b.copy_from_slice(&src[a.len()..]);
            chunk.commit_all();
            self.pending_pushed += n;
            self.written += (n / self.channels) as u64;
            if self.refilling {
                self.refilling = false;
                // The stream may have slept while this loaded, and a check
                // can miss audio that is all pushed between two of them.
                self.wake.wake();
            }
        }
        if self.pending_pushed == self.pending.len() {
            self.pending.clear();
            self.pending_pushed = 0;
        }
    }
}

#[cfg(test)]
#[path = "../tests/decode/ring_writer_test.rs"]
mod tests;
