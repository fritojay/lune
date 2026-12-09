use super::*;
use crate::test_util::TempDir;

#[test]
fn each_library_gets_its_own_window_state() {
    assert_ne!(
        window_state_path(Path::new("/data/library.sqlite3")),
        window_state_path(Path::new("/data/scratch.sqlite3"))
    );
}

#[test]
fn the_window_state_sits_beside_the_db() {
    assert_eq!(
        window_state_path(Path::new("/data/library.sqlite3")),
        Path::new("/data/library.sqlite3.window.toml")
    );
}

#[test]
fn the_window_state_lock_and_thumbnails_are_never_the_db_itself() {
    for db in [
        "library",
        "/",
        "",
        "data/..",
        "library.window.toml",
        "library.lock",
    ] {
        for suffix in [".window.toml", ".lock", ".thumbnails"] {
            assert_ne!(beside_db(Path::new(db), suffix), Path::new(db), "{db:?}");
        }
    }
}

#[test]
fn a_library_is_locked_until_its_holder_lets_go() {
    let dir = TempDir::new();
    let db = dir.path().join("new folder").join("library.sqlite3");
    let held = lock_library(&db).unwrap();
    assert!(matches!(lock_library(&db), Err(CoreError::LibraryInUse(path)) if path == db));
    let other = dir.path().join("other.sqlite3");
    let _other = lock_library(&other).unwrap();
    drop(held);
    let _again = lock_library(&db).unwrap();
    assert!(!db.exists(), "the lock never creates the DB");
}

#[test]
fn each_library_answers_to_its_own_short_name() {
    let dir = TempDir::new();
    let names: Vec<String> = ["library.sqlite3", "other.sqlite3", "deep/library.sqlite3"]
        .iter()
        .map(|db| instance_name(&dir.path().join(db)))
        .collect();
    for name in &names {
        assert!(name.len() <= 24 && name.is_ascii(), "{name:?}");
    }
    assert_ne!(names[0], names[1]);
    assert_ne!(names[0], names[2]);
    assert_eq!(
        instance_name(&dir.path().join("library.sqlite3")),
        instance_name(&dir.path().join("./library.sqlite3"))
    );
}

#[cfg(unix)]
#[test]
fn a_library_reached_through_links_is_the_same_library() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new();
    let real_dir = dir.path().join("data");
    let db = real_dir.join("library.sqlite3");
    drop(lock_library(&db).unwrap());
    symlink(&real_dir, dir.path().join("linked")).unwrap();
    symlink(&db, dir.path().join("link.sqlite3")).unwrap();
    symlink("data/library.sqlite3", dir.path().join("relative.sqlite3")).unwrap();
    symlink("link.sqlite3", dir.path().join("link-to-link.sqlite3")).unwrap();
    let links = [
        "linked/library.sqlite3",
        "link.sqlite3",
        "relative.sqlite3",
        "link-to-link.sqlite3",
    ]
    .map(|link| dir.path().join(link));
    // Before and after the DB is made: a link to it can lead nowhere yet.
    for made in [false, true] {
        if made {
            dir.touch("data/library.sqlite3");
        }
        let held = lock_library(&db).unwrap();
        for link in &links {
            assert!(
                matches!(lock_library(link), Err(CoreError::LibraryInUse(path)) if &path == link),
                "{link:?}, made: {made}"
            );
            assert_eq!(instance_name(link), instance_name(&db), "{link:?}");
        }
        drop(held);
        let held = lock_library(&links[3]).unwrap();
        assert!(matches!(lock_library(&db), Err(CoreError::LibraryInUse(_))));
        drop(held);
    }
}

#[cfg(unix)]
#[test]
fn links_in_a_loop_still_lock() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new();
    let a = dir.path().join("a.sqlite3");
    symlink("b.sqlite3", &a).unwrap();
    symlink("a.sqlite3", dir.path().join("b.sqlite3")).unwrap();
    let _held = lock_library(&a).unwrap();
}

#[test]
fn only_the_default_library_keeps_its_thumbnails_in_the_cache_folder() {
    let install = TempDir::new();
    let data = install.path().join(PORTABLE_DIR);
    std::fs::create_dir(&data).unwrap();
    let dirs = dirs_for(Some(&install.path().join("lune.exe"))).unwrap();
    let default = dirs.db_path();
    let other = install.path().join("scratch.sqlite3");
    for db in [
        default.clone(),
        data.join("..").join(PORTABLE_DIR).join("library.sqlite3"),
    ] {
        assert_eq!(
            thumbnail_dir_in(Some(&dirs), &db),
            dirs.thumbnail_dir(),
            "{db:?}"
        );
    }
    let beside = install.path().join("scratch.sqlite3.thumbnails");
    assert_eq!(thumbnail_dir_in(Some(&dirs), &other), beside);
    assert_eq!(thumbnail_dir_in(None, &other), beside);
    assert_eq!(
        thumbnail_dir_in(None, &default),
        data.join("library.sqlite3.thumbnails")
    );
}

#[test]
fn a_data_folder_beside_the_exe_holds_everything() {
    let install = TempDir::new();
    let data = install.path().join(PORTABLE_DIR);
    std::fs::create_dir(&data).unwrap();
    let dirs = dirs_for(Some(&install.path().join("lune.exe"))).unwrap();
    assert_eq!(dirs.db_path(), data.join("library.sqlite3"));
    assert_eq!(dirs.config_path(), data.join("config.toml"));
    assert_eq!(dirs.log_path(), data.join("lune.log"));
    assert!(dirs.fallback_log_path().starts_with(&data), "{dirs:?}");
    assert_ne!(dirs.fallback_log_path(), dirs.log_path());
    assert!(dirs.thumbnail_dir().starts_with(&data), "{dirs:?}");
}

#[test]
fn the_portable_cache_never_holds_the_db_or_settings() {
    let install = TempDir::new();
    std::fs::create_dir(install.path().join(PORTABLE_DIR)).unwrap();
    let dirs = dirs_for(Some(&install.path().join("lune.exe"))).unwrap();
    for own in [dirs.db_path(), dirs.config_path(), dirs.log_path()] {
        assert!(!own.starts_with(dirs.thumbnail_dir()), "{own:?}");
    }
}

#[test]
fn without_a_data_folder_the_user_profile_is_used() {
    let install = TempDir::new();
    let dirs = dirs_for(Some(&install.path().join("lune.exe"))).unwrap();
    for path in [
        dirs.db_path(),
        dirs.config_path(),
        dirs.thumbnail_dir(),
        dirs.log_path(),
        dirs.fallback_log_path(),
    ] {
        assert!(!path.starts_with(install.path()), "{path:?}");
    }
    assert_ne!(dirs.fallback_log_path(), dirs.log_path());
}

#[test]
fn a_data_file_does_not_make_the_install_portable() {
    let install = TempDir::new();
    install.touch(PORTABLE_DIR);
    let dirs = dirs_for(Some(&install.path().join("lune.exe"))).unwrap();
    assert!(!dirs.db_path().starts_with(install.path()), "{dirs:?}");
}

#[test]
fn an_own_file_is_replaced_whole_and_no_temp_file_is_left_even_when_it_fails() {
    let dir = TempDir::new();
    let target = dir.path().join("config.toml");
    write_own_file(&target, b"first").unwrap();
    write_own_file(&target, b"second").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"second");

    // A folder in the way: the rename fails.
    dir.touch("busy/inside");
    assert!(write_own_file(&dir.path().join("busy"), b"x").is_err());
    let mut names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["busy", "config.toml"]);
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_never_shares_the_installed_apps_folders() {
    let installed = directories::ProjectDirs::from("io.github", "fritojay", "Lune").unwrap();
    let installed = [
        installed.data_dir(),
        installed.config_dir(),
        installed.cache_dir(),
    ];
    let dirs = dirs_for(None).unwrap();
    for own in [&dirs.data, &dirs.config, &dirs.cache] {
        for theirs in installed {
            assert!(
                !own.starts_with(theirs) && !theirs.starts_with(own),
                "{own:?} and {theirs:?}"
            );
        }
    }
}
