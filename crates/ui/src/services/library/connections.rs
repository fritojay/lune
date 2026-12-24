//! The app's read-only library connections besides the library thread's.
//! That thread opens the library first, creating and migrating it; the
//! others wait for it, then open the library as it is, so no two connections
//! migrate.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use lune_core::Library;

use crate::services::errors::Errors;

/// Opens connections for the workers. Clones wait for the same library thread.
#[derive(Clone)]
pub struct Connections {
    db_path: PathBuf,
    gate: Arc<Gate>,
    errors: Errors,
}

impl Connections {
    pub fn new(db_path: &Path, errors: Errors) -> Self {
        Self {
            db_path: db_path.to_owned(),
            gate: Arc::default(),
            errors,
        }
    }

    /// Opens the library for a worker once the library thread has opened it.
    /// `None` if either couldn't: the library thread's failure is already
    /// shown, and the worker's is shown here, after `unavailable` (what the
    /// user loses).
    pub fn open(&self, unavailable: &str) -> Option<Library> {
        if !self.gate.wait() {
            return None;
        }
        Library::open_read_only(&self.db_path)
            .map_err(|err| self.errors.report(&format!("{unavailable}: {err}")))
            .ok()
    }

    /// What the library thread tells the waiting connections, for its
    /// notifier to keep: whether it opened the library, or, if it is dropped
    /// first (the thread ended or never started), that it didn't.
    pub fn opening(&self) -> Opening {
        Opening {
            gate: Arc::clone(&self.gate),
        }
    }
}

/// Whether the library thread opened the library, `None` until it says.
#[derive(Default)]
struct Gate {
    opened: Mutex<Option<bool>>,
    said: Condvar,
}

impl Gate {
    /// Only the first call counts.
    fn say(&self, opened: bool) {
        let mut state = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        if state.is_none() {
            *state = Some(opened);
            self.said.notify_all();
        }
    }

    fn wait(&self) -> bool {
        let state = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        let state = self
            .said
            .wait_while(state, |state| state.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        *state == Some(true)
    }
}

pub struct Opening {
    gate: Arc<Gate>,
}

impl Opening {
    pub fn opened(&self, opened: bool) {
        self.gate.say(opened);
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.gate.say(false);
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/connections_test.rs"]
mod tests;
