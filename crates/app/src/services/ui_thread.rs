//! Calling a UI object from other threads without naming the UI toolkit.

/// A handle to one UI object that any thread can use.
pub trait UiThread<T: 'static>: Send + Sync + 'static {
    /// Queues `call` to run with the object on the UI thread. It runs after
    /// whatever the UI thread is doing now, never inside it, and is dropped
    /// if the object is gone by then.
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static);
}
