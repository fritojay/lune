//! The settings dialog's `Library` object: QML's view of the [`State`]
//! library folders, scan status, unavailable tracks, and errors.

use cxx_qt_lib::QUrl;
use qtbridge::{QmlObject, qobject};
use serde_json::{Map, Value};

use crate::property::set;
use crate::qt::QtThread;
use lune_ui::services::format;
use lune_ui::services::library::{Folder, Update};
use lune_ui::state::library::{Library as State, scan_times, shown_path};

#[derive(Default)]
pub struct Library {
    folders: Vec<Value>,
    busy: bool,
    status: String,
    error: String,
    missing_count: i32,
    left_out_count: i32,
    left_out: String,
    native_folder_dialog: bool,
    state: State,
}

#[qobject(Singleton, ConvertToCamelCase)]
impl Library {
    // `{ path, lastScanned, scanTimes }` per folder; `lastScanned` is epoch
    // ms, absent if never scanned; `scanTimes` says how long its last quick
    // and thorough scans took, absent until one was timed.
    qproperty!("folders", Read = folders, Notify = folders_changed);
    qproperty!("busy", Read = busy, Notify = busy_changed);
    qproperty!("status", Read = status, Notify = status_changed);
    qproperty!("error", Read = error, Notify = error_changed);
    qproperty!(
        "missingCount",
        Read = missing_count,
        Notify = missing_count_changed
    );
    // How many files the scans didn't add (listed by `LeftOutModel`).
    qproperty!(
        "leftOutCount",
        Read = left_out_count,
        Notify = left_out_count_changed
    );
    // Those files counted by why, or empty if there are none.
    qproperty!("leftOut", Read = left_out, Notify = left_out_changed);
    qproperty!(
        "nativeFolderDialog",
        Read = native_folder_dialog,
        Notify = native_folder_dialog_changed
    );

    #[qsignal]
    fn folders_changed(&mut self);
    #[qsignal]
    fn busy_changed(&mut self);
    #[qsignal]
    fn status_changed(&mut self);
    #[qsignal]
    fn error_changed(&mut self);
    #[qsignal]
    fn missing_count_changed(&mut self);
    #[qsignal]
    fn left_out_count_changed(&mut self);
    #[qsignal]
    fn left_out_changed(&mut self);
    #[qsignal]
    fn native_folder_dialog_changed(&mut self);

    fn folders(&self) -> &Vec<Value> {
        &self.folders
    }

    fn busy(&self) -> bool {
        self.busy
    }

    fn status(&self) -> &String {
        &self.status
    }

    fn error(&self) -> &String {
        &self.error
    }

    fn missing_count(&self) -> i32 {
        self.missing_count
    }

    fn left_out_count(&self) -> i32 {
        self.left_out_count
    }

    fn left_out(&self) -> &String {
        &self.left_out
    }

    fn native_folder_dialog(&self) -> bool {
        self.native_folder_dialog
    }

    /// Starts the library thread, which loads the library and scans it.
    #[qslot]
    fn init(&mut self) {
        let handle = QtThread(self.get_thread_handle());
        self.state.init(handle, Self::apply, |library, message| {
            library.state.set_error(message);
            library.sync();
        });
        self.sync();
        set!(
            self.native_folder_dialog,
            native_folder_dialog_changed,
            !lune_ui::config().in_flatpak
        );
    }

    fn apply(&mut self, update: Update) {
        self.state.apply(update);
        self.sync();
    }

    /// Tells QML what changed in the state.
    fn sync(&mut self) {
        let state = &self.state;
        let folders: Vec<Value> = state.folders().iter().map(folder_entry).collect();
        let busy = state.busy();
        let status = state.status().to_owned();
        let error = state.error().unwrap_or_default().to_owned();
        let missing = i32::try_from(state.missing_count()).unwrap_or(i32::MAX);
        let left_out_count = i32::try_from(state.left_out_count()).unwrap_or(i32::MAX);
        let left_out = state.left_out().to_owned();
        set!(self.missing_count, missing_count_changed, missing);
        set!(self.left_out_count, left_out_count_changed, left_out_count);
        set!(self.left_out, left_out_changed, left_out);
        set!(self.folders, folders_changed, folders);
        set!(self.busy, busy_changed, busy);
        set!(self.status, status_changed, status);
        set!(self.error, error_changed, error);
    }

    /// `folder` is a local `file:` URL, as a folder picker returns.
    #[qslot]
    fn add_folder(&mut self, folder: String) {
        match QUrl::from(&folder).to_local_file() {
            Some(path) if !path.is_empty() => self.state.add_folder(path.to_string().into()),
            _ => tracing::warn!(url = folder, "not a local folder"),
        }
    }

    /// `path` is a folder's `path` as `folders` shows it.
    #[qslot]
    fn remove_folder(&mut self, path: String) {
        if let Some(folder) = self.state.folder_shown_as(&path) {
            self.state.remove_folder(&folder);
        }
    }

    /// What removing the folder `path` takes out of the queue and the
    /// playlists, as a sentence, or empty if nothing.
    #[qslot]
    fn listed_in_folder(&self, path: String) -> String {
        self.state
            .folder_shown_as(&path)
            .map(|folder| self.state.listed_in_folder(&folder))
            .unwrap_or_default()
    }

    #[qslot]
    fn rescan(&mut self) {
        self.state.rescan();
    }

    /// Lists the library again in the saved sort order.
    #[qslot]
    fn resort(&mut self) {
        self.state.resort();
    }

    #[qslot]
    fn forget_missing(&mut self, id: i64) {
        self.state.forget_missing(id);
    }

    #[qslot]
    fn forget_all_missing(&mut self) {
        self.state.forget_all_missing();
    }

    /// What removing the unavailable track `id` takes out of the queue and
    /// the playlists, as a sentence, or empty if nothing.
    #[qslot]
    fn listed_missing(&self, id: i64) -> String {
        self.state.listed_missing(id)
    }

    /// Whether removing the unavailable track `id` takes it out of the queue
    /// or a playlist, so the user is asked first.
    #[qslot]
    fn missing_is_listed(&self, id: i64) -> bool {
        self.state.missing_is_listed(id)
    }

    /// `listedMissing` for every unavailable track.
    #[qslot]
    fn listed_all_missing(&self) -> String {
        self.state.listed_all_missing()
    }

    #[qslot]
    fn clear_error(&mut self) {
        self.state.clear_error();
        self.sync();
    }
}

fn folder_entry(folder: &Folder) -> Value {
    let mut entry = Map::new();
    entry.insert("path".into(), shown_path(&folder.path).into());
    if let Some(scan) = folder.scan {
        entry.insert(
            "lastScanned".into(),
            format::epoch_ms(scan.scanned_ns).into(),
        );
        if let Some(times) = scan_times(&scan) {
            entry.insert("scanTimes".into(), times.into());
        }
    }
    entry.into()
}

#[cfg(test)]
#[path = "../tests/api/library_test.rs"]
mod tests;
