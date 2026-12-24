#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::new_without_default,
    reason = "test helpers, which fail the test rather than handle errors"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use std::collections::BTreeSet;

use lune_core::{ListTrack, SortColumn};
use proptest::prelude::*;
use proptest::sample::select;

use crate::config::Config;
use crate::services::Services;
use crate::services::ui_thread::UiThread;

/// Each test gets a name no earlier one had: Windows can't create a
/// directory where a dropped one is still pending deletion.
static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let path = create_fresh_dir(
            &std::env::temp_dir(),
            &format!(
                "lune-app-test-{}",
                NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
            ),
        );
        // Canonical, like the paths the scanner stores.
        Self(std::fs::canonicalize(path).unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes a short silent WAV file at `rel`.
    pub fn wav(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::write(&path, wav_bytes(4410)).unwrap();
        path
    }

    pub fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn remove_dir(&self, rel: &str) {
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::remove_dir_all(self.0.join(rel)).unwrap();
    }

    /// Sets the mtime of `rel` to an hour ago, so a scan treats it as
    /// settled.
    pub fn age(&self, rel: &str) {
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        open_for_times(&self.0.join(rel))
            .set_modified(an_hour_ago)
            .unwrap();
    }
}

#[cfg(unix)]
fn open_for_times(path: &Path) -> std::fs::File {
    std::fs::File::open(path).unwrap()
}

/// Windows needs write access to set times, and backup semantics to open a
/// directory at all.
#[cfg(windows)]
fn open_for_times(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap()
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[expect(clippy::disallowed_methods, reason = "removes the test's own temp dir")]
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 16-bit mono PCM at 44.1 kHz, all zeros.
pub fn wav_bytes(frames: u32) -> Vec<u8> {
    let data = frames * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&44_100u32.to_le_bytes());
    b.extend_from_slice(&88_200u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(b.len() + data as usize, 0);
    b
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

/// The app's files, all in `dir`.
pub fn config(dir: &Path) -> Config {
    Config {
        db_path: dir.join("library.sqlite3"),
        config_path: dir.join("config.toml"),
        window_state_path: dir.join("window.json"),
        thumbnail_dir: dir.join("thumbnails"),
        started: std::time::Instant::now(),
        instance_address: String::new(),
        activation_token: String::new(),
    }
}

/// The handles of a part on its own, with no library.
pub fn services() -> Services {
    Services::new(&config(Path::new("")))
}

/// A track of album `album_id` ("Album N" by "A").
pub fn list_track(id: i64, album_id: i64, art_id: Option<i64>) -> ListTrack {
    ListTrack {
        id,
        path: PathBuf::from(format!("{id}.flac")),
        title: format!("Track {id}"),
        album_id,
        album: format!("Album {album_id}"),
        album_key: format!("album {album_id}"),
        album_artist: "A".to_owned(),
        album_artist_key: "a".to_owned(),
        art_id,
        codec: "flac".to_owned(),
        ..Default::default()
    }
}

type QueuedCall<T> = Box<dyn FnOnce(&mut T) + Send>;

/// A UI thread for tests: calls wait until [`QueuedCalls::run`] runs them.
pub struct QueuedCalls<T>(Arc<Mutex<Vec<QueuedCall<T>>>>);

impl<T> Default for QueuedCalls<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> Clone for QueuedCalls<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> QueuedCalls<T> {
    /// Runs the calls queued so far on `object`, and says how many ran.
    pub fn run(&self, object: &mut T) -> usize {
        let calls = std::mem::take(&mut *self.0.lock().unwrap());
        let ran = calls.len();
        for call in calls {
            call(object);
        }
        ran
    }
}

impl<T: 'static> UiThread<T> for QueuedCalls<T> {
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static) {
        self.0.lock().unwrap().push(Box::new(call));
    }
}

pub fn arb_hidden_columns() -> impl Strategy<Value = BTreeSet<SortColumn>> {
    prop::collection::btree_set(select(&SortColumn::ALL[..]), 0..=SortColumn::ALL.len())
}

// Its only test plants a link with `std::os::unix`.
#[cfg(all(test, unix))]
#[path = "test_util_test.rs"]
mod tests;
