use std::path::Path;

use lune_core::{DEFAULT_SCROLL_SPEED, SCROLL_SPEEDS};

use super::*;

use crate::test_util::TempDir;

fn saved(path: &Path) -> Settings {
    Settings::load(path).unwrap().unwrap()
}

#[test]
fn without_a_file_the_defaults_load_and_nothing_is_pruned() {
    let dir = TempDir::new();
    let mut store = Store::load(dir.path().join("config.toml"));
    assert_eq!(store.settings().scroll_speed, DEFAULT_SCROLL_SPEED);
    assert_eq!(store.startup_folders(), None);
    assert_eq!(store.take_load_error(), None);
}

#[test]
fn a_saved_file_loads_with_its_speed_clamped() {
    let dir = TempDir::new();
    let path = dir.write(
        "config.toml",
        b"library_folders = [\"/a\"]\nscroll_speed = 99\n",
    );
    let store = Store::load(path);
    assert_eq!(store.settings().scroll_speed, *SCROLL_SPEEDS.end());
    assert_eq!(store.startup_folders(), Some(vec![PathBuf::from("/a")]));
}

#[test]
fn a_change_is_saved_with_the_other_settings_and_unknown_keys() {
    let dir = TempDir::new();
    let path = dir.write("config.toml", b"library_folders = [\"/a\"]\nfuture = 1\n");
    let mut store = Store::load(path.clone());
    assert_eq!(store.update(|s| s.set_scroll_speed(7)), Ok(()));
    let saved = saved(&path);
    assert_eq!(saved.scroll_speed, 7);
    assert_eq!(saved.library_folders, [PathBuf::from("/a")]);
    assert!(saved.extra.contains_key("future"));
}

#[test]
fn the_first_change_creates_the_file_and_then_its_folders_count() {
    let dir = TempDir::new();
    let path = dir.path().join("config/config.toml");
    let mut store = Store::load(path.clone());
    assert_eq!(store.update(|s| s.set_scroll_speed(5)), Ok(()));
    assert_eq!(saved(&path).scroll_speed, 5);
    assert_eq!(store.startup_folders(), Some(Vec::new()));
}

#[test]
fn nothing_is_saved_without_a_change() {
    let dir = TempDir::new();
    let text = b"# hand-written\nscroll_speed = 4\n";
    let path = dir.write("config.toml", text);
    let mut store = Store::load(path.clone());
    assert_eq!(store.update(|s| s.set_scroll_speed(4)), Ok(()));
    assert_eq!(std::fs::read(&path).unwrap(), text);

    let missing = dir.path().join("missing.toml");
    let mut store = Store::load(missing.clone());
    assert_eq!(store.update(|_| false), Ok(()));
    assert!(!missing.exists());
}

#[test]
fn an_unreadable_file_is_reported_once_never_saved_over_and_prunes_nothing() {
    let dir = TempDir::new();
    let broken = b"library_folders = [";
    let path = dir.write("config.toml", broken);
    let mut store = Store::load(path.clone());
    assert!(store.take_load_error().is_some());
    assert_eq!(store.take_load_error(), None);
    assert_eq!(store.startup_folders(), None);

    let saved = store.update(|s| s.set_scroll_speed(7));
    assert!(saved.is_err_and(|message| message.contains("not saved")));
    assert_eq!(store.settings().scroll_speed, 7, "kept for this run");
    assert_eq!(std::fs::read(&path).unwrap(), broken);
    assert_eq!(store.startup_folders(), None);
}

#[test]
fn a_failed_save_is_reported() {
    let dir = TempDir::new();
    let mut store = Store::load(dir.path().join("config/config.toml"));
    // A file where the settings directory should be.
    dir.write("config", b"");
    let saved = store.update(|s| s.set_scroll_speed(7));
    assert!(saved.is_err_and(|message| message.starts_with("Could not save")));
    assert_eq!(store.startup_folders(), None);
}

#[test]
fn a_file_without_a_folder_list_prunes_nothing_until_a_folder_is_set() {
    let dir = TempDir::new();
    // As a crash can leave it, or a hand edit.
    let path = dir.write("config.toml", b"");
    let mut store = Store::load(path.clone());
    assert_eq!(store.take_load_error(), None);
    assert_eq!(store.startup_folders(), None);

    assert_eq!(store.update(|s| s.set_scroll_speed(7)), Ok(()));
    assert_eq!(Store::load(path.clone()).startup_folders(), None);

    let folders = [PathBuf::from("/a")];
    assert_eq!(store.update(|s| s.set_library_folders(&folders)), Ok(()));
    assert_eq!(store.startup_folders(), Some(folders.to_vec()));
    assert_eq!(Store::load(path).startup_folders(), Some(folders.to_vec()));
}

#[test]
fn an_empty_folder_list_in_the_file_prunes_to_no_folders() {
    let dir = TempDir::new();
    let path = dir.write("config.toml", b"library_folders = []\n");
    assert_eq!(Store::load(path).startup_folders(), Some(Vec::new()));
}
