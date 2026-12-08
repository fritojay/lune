//! Reading the tags of the files a walk found new or changed, and saving
//! them in batches.

use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;

use rusqlite::Transaction;

use super::checkpoint::Checkpoints;
use super::report::{LeftOutReason, ScanProgress, ScanReport};
use super::walk::FoundFile;
use super::{ScanApplied, ScanWrite, Write};
use crate::error::guarded;
use crate::tags::{PLAYABLE_CODECS, TrackMeta};
use crate::tracks::{NewTrack, Touched, TrackRow, delete_track, upsert_track};
use crate::{CoreError, Result};

pub(super) const BATCH_SIZE: usize = 500;

pub(super) fn read_and_write(
    files: Vec<FoundFile>,
    reader: &(impl Fn(&Path) -> Result<TrackMeta> + Sync),
    checkpoints: &mut Checkpoints,
    report: &mut ScanReport,
    progress: &mut dyn FnMut(ScanProgress),
    stop: &dyn Fn() -> bool,
    write: &mut dyn FnMut(ScanWrite) -> Result<ScanApplied>,
) -> Result<()> {
    let total = files.len();
    if total == 0 {
        return Ok(());
    }
    progress(ScanProgress::Reading { done: 0, total });
    std::thread::scope(|scope| {
        let (sender, receiver) = sync_channel(BATCH_SIZE * 2);
        // One file at a time, so a network share or spinning disk sees one
        // request in flight. Reading runs on its own thread so DB writes
        // overlap it.
        scope.spawn(move || {
            for file in files {
                let path = Path::new(&file.path);
                let meta = guarded(path, CoreError::TagPanic, || reader(path));
                // A send error means the writer stopped (DB error); stop reading too.
                if sender.send((file, meta)).is_err() {
                    break;
                }
            }
        });

        let mut batch = Batch::default();
        for (done, (file, meta)) in receiver.into_iter().enumerate() {
            batch.add(file, meta, checkpoints, report);
            progress(ScanProgress::Reading {
                done: done + 1,
                total,
            });
            if batch.files >= BATCH_SIZE {
                batch.send(write, report)?;
            }
            // Dropping the receiver stops the reader. What it read is saved.
            if stop() {
                report.stopped = true;
                break;
            }
        }
        batch.send(write, report)
    })
}

/// Files read since the last write, with the directories they finished, so
/// stopping after any batch leaves the DB consistent.
#[derive(Default)]
struct Batch {
    files: usize,
    tracks: Vec<NewTrack>,
    unplayable: Vec<String>,
    dirs: Vec<(String, i64)>,
}

impl Batch {
    fn add(
        &mut self,
        file: FoundFile,
        meta: Result<TrackMeta>,
        checkpoints: &mut Checkpoints,
        report: &mut ScanReport,
    ) {
        self.files += 1;
        let path = file.path.clone();
        match meta {
            Ok(meta) if !PLAYABLE_CODECS.contains(&meta.codec.as_str()) => {
                tracing::info!(path, codec = meta.codec, "skipping unplayable file");
                self.unplayable.push(file.path);
                // Its directory isn't marked failed, unlike for a tags
                // failure: reading it again can't help until it changes.
                report.left_out(
                    PathBuf::from(&path),
                    LeftOutReason::UnsupportedCodec(meta.codec),
                );
            }
            Ok(meta) => self.tracks.push(NewTrack {
                path: file.path,
                modified: file.modified,
                size: file.size,
                added: file.added,
                meta,
            }),
            Err(err) => {
                tracing::warn!(%err, "skipping unreadable file");
                checkpoints.fail(&path);
                let cause = err.file_cause();
                let reason = match err {
                    CoreError::Io { .. } => LeftOutReason::Unreadable(cause),
                    _ => LeftOutReason::Tags(cause),
                };
                report.left_out(PathBuf::from(&path), reason);
            }
        }
        self.dirs.extend(checkpoints.read(&path));
    }

    fn send(
        &mut self,
        write: &mut dyn FnMut(ScanWrite) -> Result<ScanApplied>,
        report: &mut ScanReport,
    ) -> Result<()> {
        if self.files == 0 {
            return Ok(());
        }
        let Self {
            tracks,
            unplayable,
            dirs,
            ..
        } = std::mem::take(self);
        report.count(write(ScanWrite(Write::Read {
            tracks: tracks.into_iter().map(TrackRow::from).collect(),
            unplayable,
            dirs,
        }))?);
        Ok(())
    }
}

pub(super) fn save_read(
    tx: &Transaction<'_>,
    tracks: &[TrackRow],
    unplayable: &[String],
    touched: &mut Touched,
    applied: &mut ScanApplied,
) -> Result<()> {
    for path in unplayable {
        if delete_track(tx, path, touched)? {
            applied.removed += 1;
        }
    }
    for track in tracks {
        if upsert_track(tx, track, touched)? {
            applied.added += 1;
        } else {
            applied.updated += 1;
        }
    }
    Ok(())
}
