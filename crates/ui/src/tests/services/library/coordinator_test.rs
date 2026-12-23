use super::*;

#[test]
fn a_thorough_scan_is_due_when_there_was_none_or_it_is_old_or_its_time_is_wrong() {
    let every = Duration::from_secs(100);
    let now = UNIX_EPOCH + Duration::from_secs(1_000);
    let secs = |s: i64| s * 1_000_000_000;
    for (thorough_ns, due) in [
        (None, true),
        (Some(secs(1_000)), false),
        (Some(secs(901)), false),
        (Some(secs(900)), true),
        (Some(0), true),
        (Some(secs(1_001)), true),
        (Some(-1), true),
    ] {
        let scan = FolderScan {
            scanned_ns: secs(1_000),
            thorough_ns,
            quick_took_ms: None,
            thorough_took_ms: None,
        };
        assert_eq!(thorough_due(Some(scan), now, every), due, "{thorough_ns:?}");
    }
    assert!(thorough_due(None, now, every), "never scanned");
}
