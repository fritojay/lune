use std::path::PathBuf;

use lune_core::FolderScan;

use super::*;

#[test]
fn a_scanned_folder_entry_has_its_path_time_in_ms_and_scan_times() {
    let entry = folder_entry(&Folder {
        path: PathBuf::from("/music/a"),
        scan: Some(FolderScan {
            scanned_ns: 1_700_000_000_123_456_789,
            thorough_ns: None,
            quick_took_ms: Some(2_340),
            thorough_took_ms: None,
        }),
    });
    assert_eq!(entry["path"], "/music/a");
    assert_eq!(entry["lastScanned"], 1_700_000_000_123.0);
    assert_eq!(
        entry["scanTimes"],
        "Quick scan 2.3 s · No thorough scan yet"
    );
}

#[test]
fn a_never_scanned_folder_entry_has_no_time() {
    let entry = folder_entry(&Folder {
        path: PathBuf::from("/music/a"),
        scan: None,
    });
    assert!(entry.get("lastScanned").is_none());
    assert!(entry.get("scanTimes").is_none());
}
