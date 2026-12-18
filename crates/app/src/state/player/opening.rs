//! When to open the audio output again, and where a new one goes on from.

use std::time::{Duration, Instant};

use lune_engine::{EntryId, PlaybackState, Status};

const REOPEN_EVERY: Duration = Duration::from_secs(2);
/// Longest wait between tries while no output opens, e.g. on a machine
/// without sound.
const REOPEN_AT_MOST_EVERY: Duration = Duration::from_secs(30);

/// Where a new output goes on from: the entry heard, its position, and
/// whether it was playing (a paused one waits to be resumed).
pub(super) type Resume = (EntryId, Duration, bool);

#[derive(Debug, Default)]
pub(super) struct Opening {
    running: bool,
    device: Option<String>,
    /// The last open asked for while one was running wants another device,
    /// so the running one is opened again.
    reconnect_output_device: bool,
    last_start: Option<Instant>,
    /// Opens failed in a row; each one waits twice as long.
    failures: u32,
    /// Kept until an output opens, so one that fails to open doesn't lose it.
    resume: Option<Resume>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Finished<T, E> {
    /// With what opened, if it did, to close.
    Again(Option<T>),
    /// With what to go on from.
    Opened(T, Option<Resume>),
    /// And whether it's the first failure in a row.
    Failed(E, bool),
}

impl Opening {
    /// Whether to start an open of `device` now; else one is running, and
    /// another follows it if it opens another device.
    pub(super) fn start(
        &mut self,
        device: Option<&str>,
        resume: Option<Resume>,
        now: Instant,
    ) -> bool {
        if resume.is_some() {
            self.resume = resume;
        }
        if self.running {
            self.reconnect_output_device = self.device.as_deref() != device;
            return false;
        }
        self.running = true;
        self.device = device.map(str::to_owned);
        self.last_start = Some(now);
        true
    }

    pub(super) fn finish<T, E>(&mut self, opened: Result<T, E>) -> Finished<T, E> {
        self.running = false;
        if std::mem::take(&mut self.reconnect_output_device) {
            return Finished::Again(opened.ok());
        }
        match opened {
            Ok(opened) => {
                self.failures = 0;
                Finished::Opened(opened, self.resume.take())
            }
            Err(err) => {
                self.failures = self.failures.saturating_add(1);
                Finished::Failed(err, self.failures == 1)
            }
        }
    }

    /// Whether what the next output goes on from plays, if there is one.
    pub(super) fn resumes_playing(&self) -> Option<bool> {
        self.resume.map(|(_, _, playing)| playing)
    }

    /// Pauses or unpauses what the next output goes on from, so a pause
    /// while there is no output isn't undone when one opens.
    pub(super) fn toggle_resume(&mut self) -> Option<bool> {
        let (_, _, playing) = self.resume.as_mut()?;
        *playing = !*playing;
        Some(*playing)
    }

    pub(super) fn seek_resume(&mut self, position: Duration) {
        if let Some((_, at, _)) = &mut self.resume {
            *at = position;
        }
    }

    /// The user chose what plays while there was no output, so the next
    /// one doesn't go back to where the old one was. Returns whether there
    /// was somewhere to go back to.
    pub(super) fn forget_resume(&mut self) -> bool {
        self.resume.take().is_some()
    }

    /// Whether to open the output again: there is none, it failed, or it
    /// plays in place of the preferred device, which is back. At most once
    /// per [`REOPEN_EVERY`], doubled for each open that failed in a row.
    pub(super) fn due(&self, status: Option<&Status>, now: Instant) -> bool {
        let wanted = status.is_none_or(|status| status.output_failed || status.preferred_back);
        let wait = REOPEN_EVERY
            .saturating_mul(2u32.saturating_pow(self.failures))
            .min(REOPEN_AT_MOST_EVERY);
        !self.running
            && wanted
            && self
                .last_start
                .is_none_or(|at| now.duration_since(at) >= wait)
    }
}

pub(super) fn resume_from(status: &Status) -> Option<Resume> {
    let entry = status.entry?;
    Some((
        entry,
        status.position,
        status.state == PlaybackState::Playing,
    ))
}

#[cfg(test)]
#[path = "../../tests/state/player/opening_test.rs"]
mod tests;
