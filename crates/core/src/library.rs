use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, TransactionBehavior};

use crate::art;
use crate::folders::{self, FolderScan};
use crate::lists::{self, ListId, Playlist};
use crate::query::{self, AlbumRow, LibraryStats, ListTrack, MissingTrack, TrackProperties};
use crate::queue::{self, Queue, QueueCursor, QueueSnapshot};
use crate::scan::{self, ScanApplied, ScanMode, ScanProgress, ScanReport, ScanWrite};
use crate::{Result, db};

pub struct Library {
    conn: Connection,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            conn: db::open(path)?,
        })
    }

    /// Opens the library database at `path` that [`Library::open`] has
    /// already created and migrated, as it is and read-only: every write
    /// fails.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        Ok(Self {
            conn: db::open_read_only(path)?,
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        Ok(Self {
            conn: db::open_in_memory()?,
        })
    }

    /// Scans `root` and updates the library to match it. Only files under
    /// `root` are added, updated, or marked missing. Music files are opened
    /// read-only. `progress` is called often (per directory listed and per
    /// file read), on this thread.
    pub fn scan(
        &mut self,
        root: &Path,
        mode: ScanMode,
        mut progress: impl FnMut(ScanProgress),
    ) -> Result<ScanReport> {
        scan::scan(&mut self.conn, root, mode, &mut progress)
    }

    /// [`Library::scan`] that only reads this library, which may be
    /// read-only, and hands what it saves to `write` in order, for
    /// [`Library::apply_scan_write`] on the library that writes. It stops
    /// soon after `stop` returns true; see [`ScanReport::stopped`].
    pub fn scan_to(
        &self,
        root: &Path,
        mode: ScanMode,
        mut progress: impl FnMut(ScanProgress),
        stop: impl Fn() -> bool,
        mut write: impl FnMut(ScanWrite) -> Result<ScanApplied>,
    ) -> Result<ScanReport> {
        scan::scan_to(&self.conn, root, mode, &mut progress, &stop, &mut write)
    }

    pub fn apply_scan_write(&mut self, write: ScanWrite) -> Result<ScanApplied> {
        scan::apply(&mut self.conn, write)
    }

    /// Forgets the scans of folders not in `folders` (see
    /// [`crate::Settings`]), then removes tracks under none of `roots`, each
    /// folder as configured and with links resolved, and takes them out of
    /// the playlists. Returns their ids, or `None` for no `roots` (a folder
    /// couldn't be resolved), when nothing is removed.
    pub fn prune(
        &mut self,
        folders: &[PathBuf],
        roots: Option<&[PathBuf]>,
    ) -> Result<Option<Vec<i64>>> {
        folders::prune(&mut self.conn, folders, roots)
    }

    /// `folder` is the path as configured, not canonicalized; one that isn't
    /// UTF-8 is not recorded. [`Library::prune`] forgets removed folders.
    pub fn record_folder_scan(
        &self,
        folder: &Path,
        at: SystemTime,
        mode: ScanMode,
        took: Duration,
    ) -> Result<()> {
        folders::record_folder_scan(&self.conn, folder, at, mode, took)
    }

    /// `None` if never scanned.
    pub fn folder_scans(&self, folders: &[PathBuf]) -> Result<Vec<Option<FolderScan>>> {
        folders::folder_scans(&self.conn, folders)
    }

    /// Deletes the missing tracks among `ids`, and takes them out of the
    /// playlists; the others are left alone. Returns the ids deleted. A file
    /// that comes back is added anew.
    pub fn forget_missing(&mut self, ids: &[i64]) -> Result<Vec<i64>> {
        folders::forget_missing(&mut self.conn, Some(ids))
    }

    /// Deletes every missing track, and takes them out of the playlists.
    /// Returns their ids.
    pub fn forget_all_missing(&mut self) -> Result<Vec<i64>> {
        folders::forget_missing(&mut self.conn, None)
    }

    pub fn stats(&self) -> Result<LibraryStats> {
        query::stats(&self.conn)
    }

    pub fn albums(&self) -> Result<Vec<AlbumRow>> {
        query::albums(&self.conn)
    }

    pub fn album_tracks(&self, album_id: i64) -> Result<Vec<ListTrack>> {
        query::album_tracks(&self.conn, album_id)
    }

    pub fn track_list(&self) -> Result<Vec<ListTrack>> {
        query::track_list(&self.conn)
    }

    pub fn missing_tracks(&self) -> Result<Vec<MissingTrack>> {
        query::missing_tracks(&self.conn)
    }

    /// `None` for an id no track has.
    pub fn track_properties(&self, id: i64) -> Result<Option<TrackProperties>> {
        query::track_properties(&self.conn, id)
    }

    pub fn search(&self, text: &str, limit: u32) -> Result<Vec<ListTrack>> {
        query::search(&self.conn, text, limit)
    }

    /// The cached thumbnail of cover `art_id` (at most `size` pixels on its
    /// longer side) in `dir`, made now if needed. Slow: call off the UI thread.
    pub fn thumbnail(&self, art_id: i64, dir: &Path, size: u32) -> Result<Option<PathBuf>> {
        art::thumbnail(&self.conn, art_id, dir, size)
    }

    /// Deletes cached thumbnails in `dir` whose cover is no longer in the
    /// library. Returns how many.
    pub fn prune_thumbnails(&self, dir: &Path) -> Result<usize> {
        art::prune_thumbnails(&self.conn, dir)
    }

    pub fn load_queue(&self) -> Result<Queue> {
        queue::load(&self.conn)
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        lists::load_playlists(&self.conn)
    }

    /// An id that no stored list has, for a new playlist.
    pub fn unused_list_id(&self) -> Result<ListId> {
        lists::unused_id(&self.conn)
    }

    /// Makes the stored playlists match `playlists`: adds new ones, renames
    /// and refills changed ones, and deletes the rest. `saved` is what was
    /// stored before, so unchanged playlists aren't rewritten. An id that
    /// belongs to another kind of list, such as the queue, is skipped and
    /// logged.
    pub fn save_playlists(&mut self, saved: &[Playlist], playlists: &[Playlist]) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        lists::save_playlists(&tx, saved, playlists)?;
        tx.commit()?;
        Ok(())
    }

    /// Writes only what changed since the last save.
    pub fn save_queue(&mut self, snapshot: &QueueSnapshot) -> Result<()> {
        queue::save(&mut self.conn, snapshot)
    }

    pub fn save_queue_cursor(&self, cursor: &QueueCursor) -> Result<()> {
        queue::save_cursor(&self.conn, cursor)
    }

    /// Records that playback of track `track_id` started at `at`, for Recently
    /// Played. An unknown id (a track removed since it was queued) is ignored.
    pub fn record_play(&self, track_id: i64, at: SystemTime) -> Result<()> {
        query::record_play(&self.conn, track_id, at)
    }

    pub fn search_ids(&self, text: &str) -> Result<HashSet<i64>> {
        query::search_ids(&self.conn, text)
    }
}
