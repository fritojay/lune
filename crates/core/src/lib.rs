//! This crate must stay free of UI toolkit types and platform-specific (`std::os::*`) APIs.
//! Music files are only ever opened read-only.

mod art;
mod browse;
mod db;
mod error;
mod folders;
mod id3_repair;
mod lenient;
mod library;
mod lists;
pub mod m3u;
pub mod normalize;
mod paths;
mod query;
mod queue;
mod replaygain;
mod scan;
mod search;
mod settings;
mod tag_details;
mod tags;
#[cfg(test)]
#[path = "tests/test_util.rs"]
mod test_util;
mod tracks;
mod watch;
mod window_state;

pub use browse::{
    Browsed, Catalog, Field, Filter, FilterValue, Grouping, MenuChoice, Sort, SortColumn, Source,
    TrackFilter, View, file_type, menu_choice, sort_state,
};
pub use error::{CoreError, Result};
pub use folders::{FolderScan, tracks_outside};
pub use library::Library;
pub use lists::{ListId, Playlist};
pub use paths::{
    LibraryLock, default_config_path, default_db_path, default_fallback_log_path, default_log_path,
    instance_name, lock_library, thumbnail_dir, window_state_path,
};
pub use query::{AlbumRow, LibraryStats, ListTrack, MissingTrack, TrackProperties};
pub use queue::{
    Queue, QueueChange, QueueCursor, QueueItem, QueueSnapshot, Repeat, SlotId, TrackRef,
};
pub use replaygain::{
    GainSource, Gains, PREAMP_DB, PreferredGain, ReplayGain, ReplayGainMode, UNTAGGED_DB, Unity,
    clamp_db, gain_source,
};
pub use scan::{
    LeftOut, LeftOutCounts, LeftOutReason, ScanApplied, ScanMode, ScanProgress, ScanReport,
    ScanWrite,
};
pub use settings::{
    ColorScheme, DEFAULT_SCROLL_SPEED, SCROLL_SPEEDS, Settings, SortOrder, THOROUGH_SCAN_EVERY,
    add_folder, clamp_scroll_speed, remove_folder,
};
pub use tag_details::{AudioProperties, PictureInfo, TagEntry, TrackDetails};
pub use tags::{
    EmbeddedArt, MoreValues, PLAYABLE_CODECS, TrackMeta, is_audio_path, read_track_meta,
};
pub use tracks::NewTrack;
pub use watch::{FolderWatcher, collapse_nested};
pub use window_state::{BrowseState, MAX_VOLUME_PERCENT, WindowState};
