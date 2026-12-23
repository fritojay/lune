use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{
    EntryId, OutputKind, PlayId, PlaybackState, Player, PlayerConfig, QueueEntry, Upcoming,
};

/// Each test gets a name no earlier one had: Windows can't create a
/// directory where a dropped one is still pending deletion.
static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

/// A directory under the system temp dir, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let path = create_fresh_dir(
            &std::env::temp_dir(),
            &format!(
                "lune-engine-test-{}",
                NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
            ),
        );
        Self(path)
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[expect(clippy::disallowed_methods, reason = "removes the test's own temp dir")]
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes a 16-bit PCM WAV of `frames` frames: a quiet 440 Hz sine whose
/// phase continues from `start_frame`, so consecutive segments join smoothly.
pub fn write_wav(path: &Path, rate: u32, channels: u16, start_frame: u64, frames: u64) {
    let data_len = u32::try_from(frames * u64::from(channels) * 2).unwrap();
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    // Wraps so tests can write hostile rates; decoders ignore this field.
    let byte_rate = rate.wrapping_mul(u32::from(channels) * 2);
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&(channels * 2).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for n in start_frame..start_frame + frames {
        let t = n as f64 / f64::from(rate);
        let s = (0.25 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
        for _ in 0..channels {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
    }
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&bytes).unwrap();
}

pub fn capture_frames(path: &Path, channels: usize) -> u64 {
    let bytes = std::fs::read(path).unwrap();
    let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
    u64::from(data) / (4 * channels as u64)
}

pub fn capture(path: &Path, rate: u32) -> PlayerConfig {
    PlayerConfig {
        output: OutputKind::Capture {
            path: Some(path.to_path_buf()),
            rate,
            channels: 2,
            realtime: false,
        },
        ..PlayerConfig::default()
    }
}

/// Waits until `player` reports Stopped. Panics after 20 s.
pub fn wait_stopped(player: &Player) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while player.status().state != PlaybackState::Stopped {
        assert!(Instant::now() < deadline, "player never stopped");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn play_to_end(dir: &TempDir, rate: u32, queue: &VecQueue) -> u64 {
    play_to_end_with(dir, |out| capture(out, rate), queue)
}

/// [`play_to_end`] with the config `config` makes for the capture file.
pub fn play_to_end_with(
    dir: &TempDir,
    config: impl FnOnce(&Path) -> PlayerConfig,
    queue: &VecQueue,
) -> u64 {
    let out = dir.join("capture.wav");
    {
        let player = Player::new(config(&out), |_| {}).unwrap();
        play(&player, queue, EntryId(0));
        wait_stopped(&player);
    }
    capture_frames(&out, 2)
}

/// Plays `id`, then all that follows it in `queue`.
pub fn play(player: &Player, queue: &VecQueue, id: EntryId) {
    let entry = queue.entry(id).unwrap();
    let upcoming = upcoming_after(queue, id, usize::MAX);
    player
        .play(PlayId::default(), entry, Duration::ZERO, upcoming)
        .unwrap();
}

/// A new directory `<prefix>-<pid>-<n>` in `parent`. `create_dir` fails on
/// anything already there, so a link planted at a predictable name in a
/// shared temp dir is skipped instead of written through.
pub fn create_fresh_dir(parent: &Path, prefix: &str) -> PathBuf {
    let mut n = 0u64;
    loop {
        let path = parent.join(format!("{prefix}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(err) => panic!("could not create {}: {err}", path.display()),
        }
    }
}

/// The app's queue, as far as the engine is told about it.
pub trait PlayQueue {
    fn entry(&self, id: EntryId) -> Option<QueueEntry>;
    fn next_after(&self, id: EntryId) -> Option<QueueEntry>;
    fn previous_before(&self, id: EntryId) -> Option<QueueEntry>;
    fn repeats(&self) -> bool {
        false
    }
}

/// The list after `id`, of up to `limit` entries.
pub fn upcoming_after(queue: &dyn PlayQueue, id: EntryId, limit: usize) -> Upcoming {
    let after = |entry: &QueueEntry| queue.next_after(entry.id);
    let mut rest = std::iter::successors(queue.next_after(id), after);
    let entries: Vec<_> = rest.by_ref().take(limit).collect();
    let entry = queue.entry(id);
    Upcoming {
        after: id,
        gain: entry.as_ref().map(|entry| entry.gain),
        repeat: queue.repeats() && entry.is_some(),
        complete: entries.len() < limit,
        entries,
    }
}

#[derive(Debug, Default)]
pub struct VecQueue {
    entries: Mutex<Vec<QueueEntry>>,
}

impl VecQueue {
    pub fn new(entries: Vec<QueueEntry>) -> Self {
        Self {
            entries: Mutex::new(entries),
        }
    }

    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self::new(
            paths
                .into_iter()
                .zip(0u64..)
                .map(|(path, i)| QueueEntry::new(EntryId(i), path))
                .collect(),
        )
    }

    pub fn first(&self) -> Option<QueueEntry> {
        self.lock().first().cloned()
    }

    pub fn set(&self, entries: Vec<QueueEntry>) {
        *self.lock() = entries;
    }

    fn lock(&self) -> MutexGuard<'_, Vec<QueueEntry>> {
        // The data is a plain Vec; a panic elsewhere can't leave it inconsistent.
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn position(entries: &[QueueEntry], id: EntryId) -> Option<usize> {
        entries.iter().position(|e| e.id == id)
    }
}

impl PlayQueue for VecQueue {
    fn entry(&self, id: EntryId) -> Option<QueueEntry> {
        let entries = self.lock();
        Self::position(&entries, id).map(|i| entries[i].clone())
    }

    fn next_after(&self, id: EntryId) -> Option<QueueEntry> {
        let entries = self.lock();
        let i = Self::position(&entries, id)?;
        entries.get(i + 1).cloned()
    }

    fn previous_before(&self, id: EntryId) -> Option<QueueEntry> {
        let entries = self.lock();
        let i = Self::position(&entries, id)?;
        i.checked_sub(1).and_then(|i| entries.get(i)).cloned()
    }
}

// Its only test plants a link with `std::os::unix`.
#[cfg(unix)]
#[path = "test_util_test.rs"]
mod tests;
