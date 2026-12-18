use std::io::Write;
use std::sync::Mutex;

use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

use super::*;

#[derive(Clone, Default)]
struct Captured(std::sync::Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What reaches the log when Qt sends `message` at `msg_type`.
fn logged_from_qt(msg_type: QtMsgType, message: &str) -> String {
    ffi::install_qt_message_handler(log_qt_message);
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::registry().with(
        fmt::layer()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .with_filter(LevelFilter::DEBUG),
    );
    let context = QMessageLogContext::new(c"qrhid3d11.cpp", 1, c"beginFrame", c"qt.rhi.general");
    tracing::subscriber::with_default(subscriber, || {
        cxx_qt_lib::qt_message_output(msg_type, &context, &QString::from(message));
    });
    String::from_utf8(captured.0.lock().unwrap().clone()).unwrap()
}

#[test]
fn qt_messages_are_logged_at_their_level_with_their_category() {
    for (msg_type, level) in [
        (QtMsgType::QtDebugMsg, "DEBUG"),
        (QtMsgType::QtInfoMsg, "INFO"),
        (QtMsgType::QtWarningMsg, "WARN"),
        (QtMsgType::QtCriticalMsg, "ERROR"),
    ] {
        let logged = logged_from_qt(msg_type, "Device lost");
        assert!(logged.contains(level), "{logged}");
        assert!(logged.contains("qt: Device lost"), "{logged}");
        assert!(logged.contains("category=qt.rhi.general"), "{logged}");
    }
}

#[test]
fn a_qt_message_is_logged_verbatim() {
    let logged = logged_from_qt(QtMsgType::QtWarningMsg, "Gerät \"π\" {}");
    assert!(logged.contains("Gerät \"π\" {}"), "{logged}");
}
