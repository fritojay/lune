//! Calls a UI object at an interval, from Rust rather than a UI timer, so
//! what it keeps going doesn't depend on the UI.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::services::ui_thread::UiThread;

/// Calls `tick` on `ui`'s object every `interval()`. Once the object is
/// gone, the ticks are dropped, and the thread ends with the app.
pub fn every<T: 'static>(
    ui: impl UiThread<T>,
    interval: impl Fn() -> Duration + Send + 'static,
    tick: fn(&mut T),
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("lune-ticker".into())
        .spawn(move || {
            run(interval, |run_tick| {
                ui.invoke(move |object| {
                    run_tick();
                    tick(object);
                });
                true
            });
        })
        .map(drop)
}

/// Sleeps `interval()`, then asks `queue` to run a tick, which it does by
/// calling the function it is given. A tick isn't queued while the last one
/// hasn't run, so a busy UI thread doesn't build up a backlog. Stops once
/// `queue` returns false.
fn run(interval: impl Fn() -> Duration, mut queue: impl FnMut(Box<dyn FnOnce() + Send>) -> bool) {
    let waiting = Arc::new(AtomicBool::new(false));
    loop {
        std::thread::sleep(interval());
        if waiting.swap(true, Ordering::AcqRel) {
            continue;
        }
        let ran = Arc::clone(&waiting);
        if !queue(Box::new(move || ran.store(false, Ordering::Release))) {
            return;
        }
    }
}

#[cfg(test)]
#[path = "../tests/services/ticker_test.rs"]
mod tests;
