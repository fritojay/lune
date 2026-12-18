//! Qt's side of the toolkit-neutral services: its thread handles, file URLs,
//! and the rows and lists QML names.

use std::path::Path;

use cxx_qt_lib::{QString, QUrl};
use qtbridge::{QObjectHolder, QThreadHandle};

use lune_ui::services::selection::TrackSource;
use lune_ui::services::ui_thread::UiThread;

/// A Qt object's thread, as the services call it.
pub struct QtThread<T>(pub QThreadHandle<T>);

impl<T: QObjectHolder + 'static> UiThread<T> for QtThread<T> {
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static) {
        self.0.invoke_mut(call);
    }
}

/// `None` for a path that isn't valid UTF-8 (only possible in an unusual
/// cache directory): the cover is then shown as missing.
pub fn file_url(path: &Path) -> Option<QUrl> {
    // Not a plain `file` scheme and path: a Windows path needs the leading
    // `/` and forward slashes that `fromLocalFile` adds.
    Some(QUrl::from_local_file(&QString::from(path.to_str()?)))
}

/// QML's rows, without the negative ones.
pub fn indices(rows: &[i32]) -> Vec<usize> {
    rows.iter()
        .filter_map(|&row| usize::try_from(row).ok())
        .collect()
}

/// The track list QML names `name`.
pub fn track_source(name: &str) -> Option<TrackSource> {
    let source = TrackSource::from_name(name);
    if source.is_none() {
        tracing::error!(name, "no such track list");
    }
    source
}

#[cfg(test)]
#[path = "tests/qt_test.rs"]
mod tests;
