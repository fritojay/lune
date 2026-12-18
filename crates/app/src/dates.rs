//! Times as the dialogs show them, in the local time zone.

/// `ns` since the Unix epoch, as "2026-12-17 20:16".
pub fn local(ns: i64) -> String {
    chrono::DateTime::from_timestamp_nanos(ns)
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// `ms` since the Unix epoch, as [`local`].
pub fn local_ms(ms: f64) -> String {
    local((ms * 1_000_000.) as i64)
}
