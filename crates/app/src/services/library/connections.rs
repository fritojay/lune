//! The app's read-only library connections besides the library thread's.
//! That thread opens the library first, creating and migrating it; the
//! others wait for it, then open the library as it is, so no two connections
//! migrate.

use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

use lune_core::Library;

use crate::services::session;

/// Opens the library for a worker once the library thread has opened it.
/// `None` if either couldn't: the library thread's failure is already shown,
/// and the worker's is shown here, after `unavailable` (what the user loses).
pub fn open(unavailable: &str) -> Option<Library> {
    if !gate().wait() {
        return None;
    }
    Library::open_read_only(&crate::config().db_path)
        .map_err(|err| session::report_error(&format!("{unavailable}: {err}")))
        .ok()
}

/// What the library thread tells the waiting connections, for its notifier
/// to keep: whether it opened the library, or, if it is dropped first (the
/// thread ended or never started), that it didn't.
pub fn opening() -> Opening<'static> {
    Opening { gate: gate() }
}

fn gate() -> &'static Gate {
    static GATE: OnceLock<Gate> = OnceLock::new();
    GATE.get_or_init(Gate::default)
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

pub struct Opening<'a> {
    gate: &'a Gate,
}

impl Opening<'_> {
    pub fn opened(&self, opened: bool) {
        self.gate.say(opened);
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.gate.say(false);
    }
}

#[cfg(test)]
#[path = "../../tests/services/library/connections_test.rs"]
mod tests;
