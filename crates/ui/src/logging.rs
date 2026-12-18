//! Logs to the console when there is one, and always to a log file, so a
//! bug report has the log even when the app was started from the desktop.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

/// False exactly where `windows_subsystem = "windows"` applies (main.rs).
pub const HAS_CONSOLE: bool = !cfg!(all(windows, not(debug_assertions)));

struct LogFile {
    path: PathBuf,
    file: Mutex<File>,
}

impl LogFile {
    fn lock(&self) -> MutexGuard<'_, File> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static LOG: OnceLock<LogFile> = OnceLock::new();

pub fn log_path() -> Option<&'static Path> {
    LOG.get().map(|log| log.path.as_path())
}

const SHOWN_LINES: usize = 100;

pub fn log_text() -> Option<io::Result<String>> {
    LOG.get().map(|log| read_last_lines(&mut *log.lock()))
}

// Through the writing handle: Windows bars other handles from reading the file.
fn read_last_lines(file: &mut (impl Read + Seek)) -> io::Result<String> {
    let tail = read_tail(file);
    file.seek(SeekFrom::End(0))?;
    Ok(String::from_utf8_lossy(&tail?).into_owned())
}

fn read_tail(file: &mut (impl Read + Seek)) -> io::Result<Vec<u8>> {
    let len = file.seek(SeekFrom::End(0))?;
    let mut size = 8 * 1024;
    loop {
        let start = len.saturating_sub(size);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.by_ref().take(len - start).read_to_end(&mut bytes)?;
        if let Some(from) = start_of_shown_lines(&bytes) {
            return Ok(bytes.split_off(from));
        }
        if start == 0 {
            return Ok(bytes);
        }
        size *= 2;
    }
}

fn start_of_shown_lines(bytes: &[u8]) -> Option<usize> {
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let breaks = body
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| **byte == b'\n');
    breaks.map(|(at, _)| at + 1).nth(SHOWN_LINES - 1)
}

/// One event's line, written while holding the log, so a read sees whole lines.
struct LogWriter(MutexGuard<'static, File>);

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Warnings are logged too unless `RUST_LOG` says otherwise (it is awkward
/// to set for a GUI app), and so are panics. The UI toolkit's own messages
/// are its to forward.
pub fn init() {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::WARN.into())
        .from_env_lossy();
    let file = open_first(&log_paths()).and_then(|(path, file)| {
        let file = Mutex::new(file);
        LOG.set(LogFile { path, file }).ok()?;
        let log = LOG.get()?;
        Some(
            fmt::layer()
                .with_ansi(false)
                .with_writer(move || LogWriter(log.lock())),
        )
    });
    let console = HAS_CONSOLE.then(fmt::layer);
    tracing_subscriber::registry()
        .with(filter)
        .with(console)
        .with(file)
        .init();
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::capture();
        match backtrace.status() {
            std::backtrace::BacktraceStatus::Captured => tracing::error!("{info}\n{backtrace}"),
            _ => tracing::error!("{info}"),
        }
    }));
}

/// The app's own log, then one in its cache folder for when the first can't
/// be written (another running instance has it, or its folder is read-only). On Windows, last, one in the user's temp folder,
/// for when the app's folders can't be written (a portable install unzipped
/// into Program Files, say). Elsewhere the temp folder may be shared by all
/// users (`/tmp`), where anyone could plant a file or link at a fixed name.
fn log_paths() -> Vec<PathBuf> {
    log_paths_from([
        lune_core::default_log_path(),
        lune_core::default_fallback_log_path(),
    ])
}

fn log_paths_from(own: [lune_core::Result<PathBuf>; 2]) -> Vec<PathBuf> {
    own.into_iter()
        .filter_map(Result::ok)
        .chain(cfg!(windows).then(|| std::env::temp_dir().join("lune.log")))
        .collect()
}

/// The first of `paths` that can be created and isn't another running
/// instance's log, emptied so it only holds this run.
fn open_first(paths: &[PathBuf]) -> Option<(PathBuf, File)> {
    paths
        .iter()
        .find_map(|path| Some((path.clone(), open_log(path)?)))
}

#[expect(
    clippy::disallowed_methods,
    reason = "opens the app's own log file, never a music file"
)]
fn open_log(path: &Path) -> Option<File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    // Not truncated on open: another instance's log is only emptied once we
    // know it isn't in use.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.try_lock().ok()?;
    file.set_len(0).ok()?;
    Some(file)
}

#[cfg(test)]
#[path = "tests/logging_test.rs"]
mod tests;
