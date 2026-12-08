//! Errors to show the user, reported from any thread.

use std::sync::{Mutex, OnceLock, PoisonError};

type ErrorListener = Box<dyn Fn(&str) + Send>;

fn error_listeners() -> &'static Mutex<Vec<ErrorListener>> {
    static LISTENERS: OnceLock<Mutex<Vec<ErrorListener>>> = OnceLock::new();
    LISTENERS.get_or_init(Mutex::default)
}

/// Logs `message` and shows it to the user; call from any thread.
pub fn report_error(message: &str) {
    tracing::error!("{message}");
    let listeners = error_listeners()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for listener in listeners.iter() {
        listener(message);
    }
}

/// `listener` is called, on the thread that reports, with each error.
pub fn subscribe_errors(listener: impl Fn(&str) + Send + 'static) {
    error_listeners()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Box::new(listener));
}

#[cfg(test)]
#[path = "../../tests/services/session/errors_test.rs"]
mod tests;
