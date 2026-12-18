//! Display strings for tag values. Tag text is shown as is; only missing
//! values get a placeholder.

use lune_core::{Field, Filter, FilterValue};

pub fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Long durations, such as a queue's total: hours appear once there are any.
pub fn long_duration(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 3600 {
        return duration(ms);
    }
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// How long a scan took: tenths of a second while that's still telling,
/// then whole seconds, then minutes and seconds.
pub fn scan_time(ms: u64) -> String {
    let tenths = ms.saturating_add(50) / 100;
    if tenths < 100 {
        return format!("{}.{} s", tenths / 10, tenths % 10);
    }
    let secs = ms.saturating_add(500) / 1000;
    if secs < 60 {
        return format!("{secs} s");
    }
    format!("{} min {:02} s", secs / 60, secs % 60)
}

/// A playback position or length; negative or not a number is the start.
pub fn clock(seconds: f64) -> String {
    let ms = if seconds.is_finite() && seconds > 0.0 {
        (seconds * 1000.0) as u64
    } else {
        0
    };
    long_duration(ms)
}

/// The disc is shown only for albums with more than one disc.
pub fn track_number(disc: Option<u32>, track: Option<u32>, multi_disc: bool) -> String {
    match (track, multi_disc) {
        (None, _) => String::new(),
        (Some(no), true) => format!("{}.{no}", disc.unwrap_or(1)),
        (Some(no), false) => no.to_string(),
    }
}

pub fn year(year: Option<i32>) -> String {
    year.map_or_else(|| Field::Year.missing().to_owned(), |y| y.to_string())
}

pub fn artist(name: &str) -> String {
    or(name, Field::Artist.missing())
}

pub fn album(title: &str) -> String {
    or(title, Field::Album.missing())
}

/// Empty when unknown.
pub fn bit_rate(kbps: Option<u32>) -> String {
    kbps.map_or_else(String::new, |kbps| format!("{kbps} kbps"))
}

/// In decimal units, as macOS and most Linux file managers show them.
pub fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 999.95 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

pub fn sample_rate(hz: u32) -> String {
    format!("{} kHz", f64::from(hz) / 1000.0)
}

pub fn channels(count: u8) -> String {
    match count {
        1 => "1 (mono)".to_owned(),
        2 => "2 (stereo)".to_owned(),
        n => n.to_string(),
    }
}

pub fn filter_label(filter: &Filter) -> String {
    if filter.value == FilterValue::All {
        return "All".to_owned();
    }
    or(&filter.label, filter.field.missing())
}

/// Nanoseconds since the Unix epoch, as milliseconds.
pub fn epoch_ms(ns: i64) -> f64 {
    (ns / 1_000_000) as f64
}

/// Capped for QML, whose ints are 32-bit.
pub fn qml_int(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn or(text: &str, placeholder: &str) -> String {
    if text.trim().is_empty() {
        placeholder.to_owned()
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
#[path = "../tests/services/format_test.rs"]
mod tests;
