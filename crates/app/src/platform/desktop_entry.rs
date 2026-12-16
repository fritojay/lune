//! The app's desktop entry name. Linux shells match a window to its
//! installed `.desktop` file (name and icon) by the Wayland app ID, which
//! Qt takes from this; without it, Qt sends the executable name.

use cxx_qt_lib::QString;

use crate::qml::desktop_entry::ffi;

pub const APP_ID: &str = "io.github.fritojay.Lune";

pub fn register() {
    ffi::set_desktop_file_name(&QString::from(APP_ID));
    tracing::debug!(name = %ffi::desktop_file_name(), "desktop entry");
}

pub fn set_version(version: &str) {
    ffi::set_application_version(&QString::from(version));
}

#[cfg(test)]
#[path = "../tests/platform/desktop_entry_test.rs"]
mod tests;
