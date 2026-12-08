use super::*;

#[test]
fn the_rescan_wait_is_capped_and_ends_at_the_due_time() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let second = Duration::from_secs(1);
    assert_eq!(rescan_wait(t + second, t), Some(second));
    assert_eq!(rescan_wait(t + 3 * MAX_WAIT, t), Some(MAX_WAIT));
    assert_eq!(rescan_wait(t, t), None);
    assert_eq!(
        rescan_wait(t, t + second),
        None,
        "overdue, e.g. after sleep"
    );
}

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
