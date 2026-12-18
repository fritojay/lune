//! Sends Qt's own messages to the app's log ([`lune_ui::logging`]).

use cxx_qt_lib::{QMessageLogContext, QString, QtMsgType};

use crate::qml::logging::ffi;

pub fn init() {
    lune_ui::logging::init();
    ffi::install_qt_message_handler(log_qt_message);
}

/// Without this, a release build on Windows sends Qt's messages, such as the
/// scene graph's when the GPU fails, only to the debugger.
fn log_qt_message(msg_type: QtMsgType, context: &QMessageLogContext, message: &QString) {
    let category = context.category().to_string_lossy();
    match msg_type {
        QtMsgType::QtDebugMsg => tracing::debug!(target: "qt", %category, "{message}"),
        QtMsgType::QtInfoMsg => tracing::info!(target: "qt", %category, "{message}"),
        QtMsgType::QtCriticalMsg | QtMsgType::QtFatalMsg => {
            tracing::error!(target: "qt", %category, "{message}")
        }
        _ => tracing::warn!(target: "qt", %category, "{message}"),
    }
}

#[cfg(test)]
#[path = "tests/logging_test.rs"]
mod tests;
