//! Calling a UI object from other threads without naming the UI toolkit.

use std::sync::Arc;

/// A handle to one UI object that any thread can use.
pub trait UiThread<T: 'static>: Send + Sync + 'static {
    /// Queues `call` to run with the object on the UI thread. It runs after
    /// whatever the UI thread is doing now, never inside it, and is dropped
    /// if the object is gone by then.
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static);
}

/// So one handle can serve several threads or listeners.
impl<T: 'static, U: UiThread<T>> UiThread<T> for Arc<U> {
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static) {
        (**self).invoke(call);
    }
}

type Call<T> = Box<dyn FnOnce(&mut T) + Send>;

/// A [`UiThread`] of any type, to keep in a struct and share.
pub struct AnyUiThread<T>(Arc<dyn Fn(Call<T>) + Send + Sync>);

impl<T> Clone for AnyUiThread<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: 'static> AnyUiThread<T> {
    pub fn new(ui: impl UiThread<T>) -> Self {
        Self(Arc::new(move |call: Call<T>| ui.invoke(call)))
    }
}

impl<T: 'static> UiThread<T> for AnyUiThread<T> {
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static) {
        (self.0)(Box::new(call));
    }
}

/// A handle to `S`, the state inside UI object `T`: each call runs on the
/// state, then `changed` runs on the object, so it shows what changed.
pub struct Part<T, S, U> {
    ui: U,
    part: fn(&mut T) -> &mut S,
    changed: fn(&mut T),
}

impl<T, S, U> Part<T, S, U> {
    pub fn new(ui: U, part: fn(&mut T) -> &mut S, changed: fn(&mut T)) -> Self {
        Self { ui, part, changed }
    }
}

impl<T: 'static, S: 'static, U: UiThread<T>> UiThread<S> for Part<T, S, U> {
    fn invoke(&self, call: impl FnOnce(&mut S) + Send + 'static) {
        let (part, changed) = (self.part, self.changed);
        self.ui.invoke(move |object| {
            call(part(object));
            changed(object);
        });
    }
}

#[cfg(test)]
#[path = "../tests/services/ui_thread_test.rs"]
mod tests;
