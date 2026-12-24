#![allow(clippy::unwrap_used, reason = "test helpers, which fail the test")]

use std::path::PathBuf;
use std::time::Instant;

use gpui::App;
use lune_core::{Catalog, Queue, TrackRef};
use lune_ui::config::Config;
use lune_ui::lune::Lune;
use lune_ui::services::library::Update;

use crate::lune::LuneEntity;

/// Not started, so it has no library, files, or audio output.
pub fn lune(cx: &mut App) -> LuneEntity {
    let config = Config {
        db_path: PathBuf::new(),
        config_path: PathBuf::new(),
        window_state_path: PathBuf::new(),
        thumbnail_dir: PathBuf::new(),
        started: Instant::now(),
        instance_address: String::new(),
        activation_token: String::new(),
    };
    LuneEntity::new(Lune::new(config), cx)
}

pub fn synthetic_catalog(tracks: usize) -> Catalog {
    let mut library = lune_core::Library::open_in_memory().unwrap();
    lune_test::synthetic::generate(&mut library, tracks).unwrap();
    Catalog::new(library.track_list().unwrap())
}

/// An empty library, with `track_ids` still queued.
pub fn loaded_queue(track_ids: impl IntoIterator<Item = i64>) -> Update {
    let track = |id| TrackRef {
        id,
        path: format!("/music/{id}.flac").into(),
        replaygain: Default::default(),
    };
    let mut queue = Queue::default();
    let _ = queue.add(track_ids.into_iter().map(track).collect::<Vec<_>>());
    Update::Loaded(Catalog::new(Vec::new()), queue, None)
}
