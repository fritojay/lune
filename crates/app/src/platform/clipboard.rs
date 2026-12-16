use cxx_qt_lib::QString;

use crate::qml::clipboard::ffi;

pub fn set_text(text: &str) {
    ffi::set_clipboard_text(&QString::from(text));
}
