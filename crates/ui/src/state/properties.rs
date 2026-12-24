//! Properties: everything the library knows about one track, read from the
//! DB on a thread of its own, as rows grouped into sections.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

use lune_core::TrackProperties as CoreProperties;
use lune_core::{TagEntry, file_type};

use crate::platform::file_manager::{self, FileManager};
use crate::services::errors::Errors;
use crate::services::library::connections::Connections;
use crate::services::ui_thread::UiThread;
use crate::services::{Services, format};

#[derive(Debug, PartialEq)]
pub struct Row {
    pub section: String,
    pub name: String,
    pub value: String,
    /// For a time, shown in the user's locale instead of `value`.
    pub date_ms: Option<f64>,
}

pub const GONE: &str = "This track is no longer in the library";
/// The error itself is reported in the error banner.
pub const UNREADABLE: &str = "The track's properties couldn't be read";

/// What the dialog shows for one read of a track.
#[derive(Debug, Default, PartialEq)]
pub struct Shown {
    pub title: String,
    pub message: String,
    pub rows: Vec<Row>,
    pub json: String,
    /// What Show in Folder reveals; `None` while the track is unavailable.
    pub file: Option<PathBuf>,
}

impl Shown {
    pub fn of(read: &lune_core::Result<Option<CoreProperties>>) -> Self {
        let properties = match read {
            Ok(Some(properties)) => properties,
            Ok(None) => return Self::message(GONE),
            Err(_) => return Self::message(UNREADABLE),
        };
        let json = properties.to_json().unwrap_or_else(|err| {
            tracing::warn!(%err, "could not write the track's properties as JSON");
            String::new()
        });
        Self {
            title: Path::new(&properties.path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            message: String::new(),
            rows: rows(properties),
            json,
            file: properties
                .missing_ns
                .is_none()
                .then(|| PathBuf::from(&properties.path)),
        }
    }

    pub fn message(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            ..Self::default()
        }
    }
}

impl Shown {
    pub fn found(&self) -> bool {
        !self.rows.is_empty()
    }

    /// Opens the track's folder in the file manager, in the background.
    pub fn show_in_folder(&self, errors: &Errors) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let errors = errors.clone();
        let report = move |err: std::io::Error| {
            errors.report(&format!("The file could not be shown in its folder: {err}"));
        };
        let failed = report.clone();
        let spawned = std::thread::Builder::new()
            .name("lune-reveal".into())
            .spawn(move || file_manager::system().reveal(&file).unwrap_or_else(report));
        if let Err(err) = spawned {
            failed(err);
        }
    }
}

/// Reads properties on a thread with its own read-only connection, started
/// by the first request. Each request has a generation, so a slow read for
/// an earlier one can be dropped.
pub struct Reader {
    connections: Connections,
    errors: Errors,
    generation: u64,
    reads: Option<Sender<(u64, i64)>>,
}

impl Reader {
    pub fn new(services: &Services) -> Self {
        Self {
            connections: services.connections.clone(),
            errors: services.errors.clone(),
            generation: 0,
            reads: None,
        }
    }

    pub fn errors(&self) -> &Errors {
        &self.errors
    }

    /// A new generation, which makes the earlier ones stale.
    pub fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    /// Reads track `track_id` for `generation`, then calls `done` with what
    /// to show on `ui`'s object. False when it can't be read.
    pub fn request<T: 'static>(
        &mut self,
        generation: u64,
        track_id: i64,
        ui: impl UiThread<T>,
        done: fn(&mut T, u64, Shown),
    ) -> bool {
        let reads = match self.reads.take() {
            Some(reads) => reads,
            None => match start_reads(self.connections.clone(), self.errors.clone(), ui, done) {
                Ok(reads) => reads,
                Err(err) => {
                    self.errors
                        .report(&format!("Properties are unavailable: {err}"));
                    return false;
                }
            },
        };
        // If the thread is gone, the next request starts another.
        let sent = reads.send((generation, track_id)).is_ok();
        if sent {
            self.reads = Some(reads);
        }
        sent
    }
}

fn start_reads<T: 'static>(
    connections: Connections,
    errors: Errors,
    ui: impl UiThread<T>,
    done: fn(&mut T, u64, Shown),
) -> std::io::Result<Sender<(u64, i64)>> {
    let (tx, rx) = mpsc::channel::<(u64, i64)>();
    std::thread::Builder::new()
        .name("lune-properties".into())
        .spawn(move || {
            let library = connections.open("Properties are unavailable");
            while let Ok(first) = rx.recv() {
                // Only the latest matters: the others are stale.
                let Some((generation, track_id)) =
                    std::iter::once(first).chain(rx.try_iter()).last()
                else {
                    continue;
                };
                // A read leaves nothing half-done in the connection, so it is
                // still fine to use after a panic.
                let read = library.as_ref().map(|library| {
                    std::panic::catch_unwind(AssertUnwindSafe(|| {
                        library.track_properties(track_id)
                    }))
                });
                let shown = match read {
                    Some(Ok(read)) => {
                        if let Err(err) = &read {
                            errors.report(&format!(
                                "The track's properties could not be read: {err}"
                            ));
                        }
                        Shown::of(&read)
                    }
                    Some(Err(_)) => {
                        errors.report("Reading the track's properties failed unexpectedly");
                        Shown::message(UNREADABLE)
                    }
                    // Why is already shown.
                    None => Shown::message(UNREADABLE),
                };
                ui.invoke(move |object| done(object, generation, shown));
            }
        })?;
    Ok(tx)
}

/// A track list's first selected track, `None` if it left the library, and
/// the list's `TrackSelection::selected_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    pub track_id: Option<i64>,
    pub selected_at: i64,
}

/// The selection `Ctrl+I` shows: the list's selected last. `None` when no
/// list has a selection.
pub fn selected_last(lists: impl IntoIterator<Item = Selected>) -> Option<Selected> {
    lists
        .into_iter()
        .filter(|list| list.selected_at > 0)
        .max_by_key(|list| list.selected_at)
}

#[derive(Default)]
struct Rows(Vec<Row>);

impl Rows {
    fn add(&mut self, section: &str, name: &str, value: String) {
        self.push(section, name, value, None);
    }

    /// "Never" when there's no time.
    fn date(&mut self, name: &str, ns: Option<i64>) {
        let value = if ns.is_some() { "" } else { "Never" };
        self.push("File", name, value.to_owned(), ns.map(format::epoch_ms));
    }

    fn push(&mut self, section: &str, name: &str, value: String, date_ms: Option<f64>) {
        self.0.push(Row {
            section: section.to_owned(),
            name: name.to_owned(),
            value,
            date_ms,
        });
    }
}

fn rows(p: &CoreProperties) -> Vec<Row> {
    let mut rows = Rows::default();
    rows.add("File", "Location", p.path.clone());
    rows.add("File", "Size", format::file_size(p.size));
    rows.date("Modified", p.modified_ns);
    rows.date("Added", p.added_ns);
    rows.date("Last Played", p.played_ns);
    if p.missing_ns.is_some() {
        rows.date("Unavailable Since", p.missing_ns);
    }

    let audio = p.details.as_ref().map(|d| &d.properties);
    rows.add("Audio", "Format", file_type(&p.codec));
    rows.add("Audio", "Duration", format::long_duration(p.duration_ms));
    if let Some(hz) = audio.and_then(|a| a.sample_rate).or(p.sample_rate) {
        rows.add("Audio", "Sample Rate", format::sample_rate(hz));
    }
    if let Some(bits) = audio.and_then(|a| a.bit_depth) {
        rows.add("Audio", "Bit Depth", format!("{bits}-bit"));
    }
    if let Some(count) = audio.and_then(|a| a.channels) {
        rows.add("Audio", "Channels", format::channels(count));
    }
    if p.bitrate_kbps.is_some() {
        rows.add("Audio", "Bit Rate", format::bit_rate(p.bitrate_kbps));
    }
    if let Some(kbps) = audio.and_then(|a| a.overall_bitrate_kbps) {
        rows.add("Audio", "Overall Bit Rate", format::bit_rate(Some(kbps)));
    }

    match &p.details {
        None => rows.add("Tags", "", "Read at the next library scan".to_owned()),
        Some(details) if details.tags.is_empty() => rows.add("Tags", "", "None".to_owned()),
        Some(details) => {
            for entry in &details.tags {
                rows.add(&entry.tag, &entry.key, entry_value(entry));
            }
        }
    }
    for picture in p.details.iter().flat_map(|d| &d.pictures) {
        let mut parts: Vec<String> = picture.mime.iter().cloned().collect();
        if let (Some(w), Some(h)) = (picture.width, picture.height) {
            parts.push(format!("{w} × {h}"));
        }
        parts.push(format::file_size(picture.bytes as u64));
        parts.extend(picture.description.iter().cloned());
        rows.add("Pictures", &picture.kind, parts.join(", "));
    }
    rows.0
}

fn entry_value(entry: &TagEntry) -> String {
    match (&entry.value, entry.bytes) {
        (Some(text), _) => text.clone(),
        (None, Some(bytes)) => format!("Binary data, {}", format::file_size(bytes as u64)),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
#[path = "../tests/state/properties_test.rs"]
mod tests;
