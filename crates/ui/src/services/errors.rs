//! Errors to show the user, reported from any thread.

use std::sync::{Arc, OnceLock};

type Listener = Box<dyn Fn(&str) + Send + Sync>;

/// Where errors are reported. Clones report to the same place.
#[derive(Clone, Default)]
pub struct Errors(Arc<OnceLock<Listener>>);

impl Errors {
    /// Logs `message` and shows it to the user; call from any thread.
    pub fn report(&self, message: &str) {
        tracing::error!("{message}");
        if let Some(listener) = self.0.get() {
            listener(message);
        }
    }

    /// `listener` is called, on the thread that reports, with each error from
    /// now on. Only the first listener counts.
    pub fn listen(&self, listener: impl Fn(&str) + Send + Sync + 'static) {
        if self.0.set(Box::new(listener)).is_err() {
            tracing::warn!("errors already have a listener");
        }
    }
}

#[cfg(test)]
#[path = "../tests/services/errors_test.rs"]
mod tests;
