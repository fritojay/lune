//! gpui's side of [`UiThread`]: other threads queue calls on an entity, and
//! a task on the main thread runs each one.

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::Context;

use lune_ui::services::ui_thread::UiThread;

type Call<T> = Box<dyn FnOnce(&mut T) + Send>;

/// An entity's thread, as the services call it. It stops taking calls once
/// the entity is gone.
pub struct GpuiThread<T>(UnboundedSender<Call<T>>);

impl<T> Clone for GpuiThread<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> GpuiThread<T> {
    /// Redraws the entity after each call.
    pub fn new(cx: &mut Context<T>) -> Self {
        Self::running(cx, |object, call, cx| {
            call(object);
            cx.notify();
        })
    }

    /// Has `run` run each call.
    pub fn running(
        cx: &mut Context<T>,
        run: impl Fn(&mut T, Call<T>, &mut Context<T>) + 'static,
    ) -> Self {
        let (sender, mut calls) = unbounded::<Call<T>>();
        cx.spawn(async move |entity, cx| {
            while let Some(call) = calls.next().await {
                let ran = entity.update(cx, |object, cx| run(object, call, cx));
                if ran.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self(sender)
    }
}

impl<T: 'static> UiThread<T> for GpuiThread<T> {
    fn invoke(&self, call: impl FnOnce(&mut T) + Send + 'static) {
        // Fails only once the entity is gone, when there's nothing to update.
        let _ = self.0.unbounded_send(Box::new(call));
    }
}

#[cfg(test)]
#[path = "tests/ui_thread_test.rs"]
mod tests;
