//! The Unavailable Tracks list: tracks whose files a scan no longer finds.

use lune_core::MissingTrack;

use crate::services::format;
use crate::services::session;

pub struct MissingRow {
    pub label: String,
    pub path: String,
    /// Milliseconds since the Unix epoch.
    pub missing_since_ms: f64,
    pub track_id: i64,
}

/// The session's list as it is now.
pub fn rows() -> Vec<MissingRow> {
    session::missing().iter().map(row).collect()
}

fn row(track: &MissingTrack) -> MissingRow {
    MissingRow {
        label: label(track),
        path: track.path.display().to_string(),
        missing_since_ms: format::epoch_ms(track.missing_ns),
        track_id: track.id,
    }
}

/// Built here rather than with QML's `arg()`, which would also fill in
/// placeholders such as `%2` that the tag text itself contains.
fn label(track: &MissingTrack) -> String {
    format!(
        "{} – {} · {}",
        track.title,
        format::artist(track.artist.as_deref().unwrap_or_default()),
        format::album(&track.album)
    )
}

#[cfg(test)]
#[path = "../tests/state/missing_test.rs"]
mod tests;
