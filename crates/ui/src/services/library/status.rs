//! The words the library thread shows: its status, and what the scans left out.

use std::path::Path;
use std::sync::Arc;

use lune_core::{LeftOut, LeftOutCounts, LeftOutReason, ScanProgress, ScanReport};

/// Replaces what `left_out` has under the report's root with what the scan
/// found, keeping it in path order. Returns whether that changed it; if not,
/// it is left as it was, still shared.
///
/// Links, non-UTF-8 names, files in a codec that can't be played, and anything
/// under a non-UTF-8 directory stand if
/// a quick scan didn't reach them. It reaches the subdirectories of one it
/// skips by their rows, and only a directory whose path is valid UTF-8 has
/// one, so they stand if the nearest such directory above them was skipped.
/// Other files are always reached (see [`ScanReport::dirs_skipped`]).
pub(super) fn merge_left_out(left_out: &mut Arc<Vec<LeftOut>>, report: ScanReport) -> bool {
    let stands = |file: &LeftOut| {
        if !file.path.starts_with(&report.root) {
            return true;
        }
        let skippable = matches!(
            file.reason,
            LeftOutReason::Link | LeftOutReason::NonUtf8Name | LeftOutReason::UnsupportedCodec(_)
        ) || file.path.to_str().is_none();
        skippable
            && file
                .path
                .ancestors()
                .skip(1)
                .find(|dir| dir.to_str().is_some())
                .is_some_and(|dir| report.dirs_skipped.contains(dir))
    };
    let mut merged: Vec<LeftOut> = left_out.iter().filter(|f| stands(f)).cloned().collect();
    merged.extend(report.left_out);
    merged.sort_by(|a, b| a.path.cmp(&b.path));
    let changed = merged != **left_out;
    if changed {
        *left_out = Arc::new(merged);
    }
    changed
}

/// What `files` are, counted by why they weren't added, if any.
pub fn left_out_summary(files: &[LeftOut]) -> Option<String> {
    let counts = LeftOutCounts::of(files);
    let parts: Vec<String> = [
        (
            counts.tags,
            "file whose tags couldn't be read",
            "files whose tags couldn't be read",
        ),
        (
            counts.links,
            "linked file (links aren't followed)",
            "linked files (links aren't followed)",
        ),
        (
            counts.non_utf8_names,
            "file whose name isn't valid UTF-8",
            "files whose names aren't valid UTF-8",
        ),
        (
            counts.unreadable,
            "file or folder that couldn't be opened",
            "files or folders that couldn't be opened",
        ),
        (
            counts.unsupported_codecs,
            "file in a format that can't be played",
            "files in formats that can't be played",
        ),
    ]
    .into_iter()
    .filter(|&(count, ..)| count > 0)
    .map(|(count, one, many)| format!("{count} {}", if count == 1 { one } else { many }))
    .collect();
    let list = match parts.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    };
    Some(format!("Not added: {list}."))
}

pub(super) fn progress_status(folder: &str, progress: ScanProgress) -> String {
    match progress {
        ScanProgress::Listing { dirs, files } => {
            let s = if files == 1 { "" } else { "s" };
            format!(
                "Scanning {folder} (1/2): checking folders, {dirs} so far, \
                 {files} new or changed file{s}"
            )
        }
        ScanProgress::Reading { done, total } => {
            format!("Scanning {folder} (2/2): reading tags, {done} of {total}")
        }
    }
}

pub(super) fn watch_status(folder: &Path) -> String {
    format!("Preparing to watch {} for changes", folder.display())
}

#[cfg(test)]
#[path = "../../tests/services/library/status_test.rs"]
mod tests;
