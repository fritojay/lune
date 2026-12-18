//! Properties: everything the library knows about one track, read from the
//! DB on a thread of its own, as rows grouped into sections.

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use lune_core::TrackProperties as CoreProperties;
use lune_core::{TagEntry, file_type};
use qtbridge::{QAbstractItemModel, QAbstractItemModelBase, QmlObject, qobject};

use crate::models::list_model::{self, Role, text};
use crate::platform::clipboard;
use crate::platform::file_manager::{self, FileManager};
use crate::services::format;
use crate::services::library::connections;
use crate::services::property::set;
use crate::services::session;
use crate::services::ui_thread::UiThread;

#[derive(Debug, PartialEq)]
pub struct Row {
    section: String,
    name: String,
    value: String,
    /// For a time, shown in the user's locale instead of `value`.
    date_ms: Option<f64>,
}

const ROLES: &[Role<Row>] = &[
    ("section", |r| text(&r.section)),
    ("name", |r| text(&r.name)),
    ("value", |r| text(&r.value)),
    ("date", |r| {
        r.date_ms
            .map_or_else(QVariant::default, |ms| QVariant::from(&ms))
    }),
];

#[derive(Default)]
pub struct TrackProperties {
    title: String,
    loading: bool,
    found: bool,
    revealable: bool,
    message: String,
    rows: Vec<Row>,
    json: String,
    file: Option<PathBuf>,
    /// Counts `show` calls, so a slow read for an earlier one is dropped.
    generation: u64,
    /// Asks for track ids to be read, by generation; started by the first `show`.
    reads: Option<Sender<(u64, i64)>>,
}

const GONE: &str = "This track is no longer in the library";
/// The error itself is reported in the error banner.
const UNREADABLE: &str = "The track's properties couldn't be read";

/// What the dialog shows for one read of a track.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    title: String,
    message: String,
    rows: Vec<Row>,
    json: String,
    /// What Show in Folder reveals; `None` while the track is unavailable.
    file: Option<PathBuf>,
}

impl Shown {
    fn of(read: &lune_core::Result<Option<CoreProperties>>) -> Self {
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

    fn message(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            ..Self::default()
        }
    }
}

#[qobject(Singleton, Base = QAbstractItemModel, ConvertToCamelCase)]
impl TrackProperties {
    qproperty!("title", Read = title, Notify = title_changed);
    qproperty!("loading", Read = loading, Notify = loading_changed);
    qproperty!("found", Read = found, Notify = found_changed);
    qproperty!("revealable", Read = revealable, Notify = revealable_changed);
    qproperty!("message", Read = message, Notify = message_changed);

    #[qsignal]
    fn title_changed(&mut self);
    #[qsignal]
    fn loading_changed(&mut self);
    #[qsignal]
    fn found_changed(&mut self);
    #[qsignal]
    fn revealable_changed(&mut self);
    #[qsignal]
    fn message_changed(&mut self);
    #[qsignal]
    fn shown(&mut self);

    fn title(&self) -> &String {
        &self.title
    }

    fn loading(&self) -> bool {
        self.loading
    }

    fn found(&self) -> bool {
        self.found
    }

    fn revealable(&self) -> bool {
        self.revealable
    }

    fn message(&self) -> &String {
        &self.message
    }

    #[qslot]
    fn show(&mut self, track_id: i64) {
        let generation = self.open(Shown::default(), true);
        let reads = match self.reads.take() {
            Some(reads) => reads,
            None => match start_reads(self.get_thread_handle()) {
                Ok(reads) => reads,
                Err(err) => {
                    session::report_error(&format!("Properties are unavailable: {err}"));
                    self.fail(generation);
                    return;
                }
            },
        };
        if reads.send((generation, track_id)).is_ok() {
            self.reads = Some(reads);
        } else {
            // The thread is gone; the next `show` starts another.
            self.fail(generation);
        }
    }

    #[qslot]
    fn show_selected(
        &mut self,
        view_track_id: i64,
        view_selected_at: i64,
        queue_track_id: i64,
        queue_selected_at: i64,
    ) {
        match selected_track(
            (view_track_id, view_selected_at),
            (queue_track_id, queue_selected_at),
        ) {
            Some(track_id) if track_id >= 0 => self.show(track_id),
            Some(_) => {
                self.open(Shown::message(GONE), false);
            }
            None => {}
        }
    }

    /// Shows `shown` in the dialog, asking for it, and returns the new
    /// generation.
    fn open(&mut self, shown: Shown, loading: bool) -> u64 {
        let generation = self.generation + 1;
        self.generation = generation;
        self.display(shown);
        set!(self.loading, loading_changed, loading);
        self.shown();
        generation
    }

    fn apply(&mut self, generation: u64, read: lune_core::Result<Option<CoreProperties>>) {
        if generation != self.generation {
            return;
        }
        if let Err(err) = &read {
            session::report_error(&format!("The track's properties could not be read: {err}"));
        }
        self.display(Shown::of(&read));
        set!(self.loading, loading_changed, false);
    }

    fn fail(&mut self, generation: u64) {
        if generation != self.generation {
            return;
        }
        self.display(Shown::message(UNREADABLE));
        set!(self.loading, loading_changed, false);
    }

    fn display(&mut self, shown: Shown) {
        let found = !shown.rows.is_empty();
        let revealable = shown.file.is_some();
        self.begin_reset_model();
        self.rows = shown.rows;
        self.json = shown.json;
        self.file = shown.file;
        self.end_reset_model();
        set!(self.title, title_changed, shown.title);
        set!(self.message, message_changed, shown.message);
        set!(self.found, found_changed, found);
        set!(self.revealable, revealable_changed, revealable);
    }

    #[qslot]
    fn copy_json(&self) {
        if !self.json.is_empty() {
            clipboard::set_text(&self.json);
        }
    }

    #[qslot]
    fn show_in_folder(&self) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let report = |err: std::io::Error| {
            session::report_error(&format!("The file could not be shown in its folder: {err}"));
        };
        let spawned = std::thread::Builder::new()
            .name("lune-reveal".into())
            .spawn(move || file_manager::system().reveal(&file).unwrap_or_else(report));
        if let Err(err) = spawned {
            report(err);
        }
    }
}

impl QAbstractItemModel for TrackProperties {
    fn index(&self, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex {
        list_model::index(self, row, column, parent, self.rows.len())
    }

    fn parent(&self, _child: &QModelIndex) -> QModelIndex {
        QModelIndex::default()
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        list_model::row_count(self.rows.len(), parent)
    }

    fn column_count(&self, parent: &QModelIndex) -> i32 {
        list_model::column_count(parent)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        list_model::data(ROLES, list_model::item(&self.rows, index.row()), role)
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        list_model::role_names(ROLES)
    }
}

/// Reads properties on a thread with its own read-only connection.
fn start_reads(ui: impl UiThread<TrackProperties>) -> std::io::Result<Sender<(u64, i64)>> {
    let (tx, rx) = mpsc::channel::<(u64, i64)>();
    std::thread::Builder::new()
        .name("lune-properties".into())
        .spawn(move || {
            let library = connections::open("Properties are unavailable");
            while let Ok(first) = rx.recv() {
                // Only the latest matters: `apply` drops the others.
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
                ui.invoke(move |model| match read {
                    Some(Ok(read)) => model.apply(generation, read),
                    Some(Err(_)) => {
                        session::report_error("Reading the track's properties failed unexpectedly");
                        model.fail(generation);
                    }
                    // Why is already shown.
                    None => model.fail(generation),
                });
            }
        })?;
    Ok(tx)
}

/// The track of the pane `Ctrl+I` uses: of each pane's (first selected
/// track, when it was selected), the one selected last. `None` when neither
/// has a selection. The id is negative for a track no longer in the library.
fn selected_track(view: (i64, i64), queue: (i64, i64)) -> Option<i64> {
    [view, queue]
        .into_iter()
        .filter(|&(_, selected_at)| selected_at > 0)
        .max_by_key(|&(_, selected_at)| selected_at)
        .map(|(track_id, _)| track_id)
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
#[path = "../tests/models/properties_test.rs"]
mod tests;
