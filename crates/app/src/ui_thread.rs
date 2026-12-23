//! gpui's side of [`UiThread`]: other threads queue calls on an entity, and
//! a task on the main thread runs each one and redraws the entity, unless
//! it is asked to redraw changes only.

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::Context;

use lune_ui::services::session::{self, Change, Subscription};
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
    pub fn new(cx: &mut Context<T>) -> Self {
        Self::redrawing_if(cx, |_| true)
    }

    /// One whose calls redraw the entity only when they leave `shown`
    /// different from the last call, for calls that often change nothing.
    pub fn redrawing_changes<S: PartialEq + 'static>(
        cx: &mut Context<T>,
        shown: fn(&T) -> S,
    ) -> Self {
        let mut last = None;
        Self::redrawing_if(cx, move |object| {
            let now = Some(shown(object));
            let changed = now != last;
            last = now;
            changed
        })
    }

    fn redrawing_if(cx: &mut Context<T>, mut changed: impl FnMut(&T) -> bool + 'static) -> Self {
        let (sender, mut calls) = unbounded::<Call<T>>();
        cx.spawn(async move |entity, cx| {
            while let Some(call) = calls.next().await {
                let ran = entity.update(cx, |object, cx| {
                    call(object);
                    if changed(object) {
                        cx.notify();
                    }
                });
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

/// Calls `changed` on the entity with each `change`, then redraws it. It is
/// queued, so it never runs inside another entity's update.
pub fn on_change<T: 'static>(
    change: Change,
    cx: &mut Context<T>,
    changed: fn(&mut T, &mut Context<T>),
) -> Subscription {
    let (sender, mut changes) = unbounded::<()>();
    cx.spawn(async move |entity, cx| {
        while changes.next().await.is_some() {
            let ran = entity.update(cx, |object, cx| {
                changed(object, cx);
                cx.notify();
            });
            if ran.is_err() {
                break;
            }
        }
    })
    .detach();
    session::subscribe(change, move || {
        let _ = sender.unbounded_send(());
    })
}

#[cfg(test)]
#[path = "tests/ui_thread_test.rs"]
mod tests;
