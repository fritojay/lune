use std::io::Write;

use proptest::prelude::*;

use super::*;

use crate::test_util::TempDir;

/// Read only once the log is closed: Windows locks bar reading a locked file.
fn contents(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn the_log_is_emptied_at_each_launch() {
    let dir = TempDir::new();
    let log = dir.write("lune.log", b"the last run");
    let (_, mut file) = open_first(std::slice::from_ref(&log)).unwrap();
    write!(file, "this run").unwrap();
    drop(file);
    assert_eq!(contents(&log), "this run");
}

#[test]
fn the_log_reads_while_open_and_later_lines_follow_it() {
    let dir = TempDir::new();
    let log = dir.write("lune.log", b"the last run");
    let (_, mut file) = open_first(std::slice::from_ref(&log)).unwrap();
    assert_eq!(read_last_lines(&mut file).unwrap(), "");
    file.write_all(b"first\n").unwrap();
    assert_eq!(read_last_lines(&mut file).unwrap(), "first\n");
    file.write_all(b"second \xff\n").unwrap();
    assert_eq!(
        read_last_lines(&mut file).unwrap(),
        "first\nsecond \u{fffd}\n"
    );
}

proptest! {
    #[test]
    fn only_the_last_lines_are_read(
        lines in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..400), 0..250),
        ends_with_break in any::<bool>(),
    ) {
        let mut log = lines.join(&b'\n');
        if ends_with_break {
            log.push(b'\n');
        }
        let shown: Vec<&[u8]> = log.split_inclusive(|byte| *byte == b'\n').collect();
        let expected = shown[shown.len().saturating_sub(SHOWN_LINES)..].concat();

        let mut file = std::io::Cursor::new(log);
        prop_assert_eq!(
            read_last_lines(&mut file).unwrap(),
            String::from_utf8_lossy(&expected)
        );
        prop_assert_eq!(file.position(), file.get_ref().len() as u64);
    }
}

#[test]
fn a_log_that_cannot_be_created_falls_back_to_the_next() {
    let dir = TempDir::new();
    let not_a_dir = dir.write("data", b"");
    let fallback = dir.path().join("temp").join("lune.log");
    let (path, mut file) = open_first(&[not_a_dir.join("lune.log"), fallback.clone()]).unwrap();
    assert_eq!(path, fallback);
    write!(file, "logged").unwrap();
    drop(file);
    assert_eq!(contents(&fallback), "logged");
}

#[test]
fn another_instances_log_is_left_alone() {
    let dir = TempDir::new();
    let own = dir.path().join("lune.log");
    let fallback = dir.path().join("temp.log");
    let (_, mut first) = open_first(std::slice::from_ref(&own)).unwrap();
    write!(first, "first").unwrap();

    let (_, mut second) = open_first(&[own.clone(), fallback.clone()]).unwrap();
    write!(second, "second").unwrap();
    drop((first, second));
    assert_eq!(contents(&own), "first");
    assert_eq!(contents(&fallback), "second");
}

#[test]
fn no_usable_log_is_none() {
    let dir = TempDir::new();
    let not_a_dir = dir.write("data", b"");
    assert!(open_first(&[not_a_dir.join("lune.log")]).is_none());
    assert!(open_first(&[]).is_none());
}

#[test]
fn only_the_apps_own_folders_are_logged_to_except_windows_temp() {
    let own = PathBuf::from("data").join("lune.log");
    let fallback = PathBuf::from("cache").join("lune.log");
    let temp: Vec<PathBuf> = cfg!(windows)
        .then(|| std::env::temp_dir().join("lune.log"))
        .into_iter()
        .collect();
    let no_home = || Err(lune_core::CoreError::NoHomeDir);
    for (paths, expected) in [
        (
            [Ok(own.clone()), Ok(fallback.clone())],
            vec![own.clone(), fallback.clone()],
        ),
        ([no_home(), Ok(fallback.clone())], vec![fallback.clone()]),
        ([no_home(), no_home()], vec![]),
    ] {
        let expected: Vec<PathBuf> = expected.into_iter().chain(temp.clone()).collect();
        assert_eq!(log_paths_from(paths), expected);
    }
    #[cfg(unix)]
    assert!(!log_paths().contains(&std::env::temp_dir().join("lune.log")));
}
