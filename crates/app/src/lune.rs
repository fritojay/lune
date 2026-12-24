//! gpui's side of [`Lune`]: the one entity that holds it. Views read it here,
//! and every call on it tells them what changed.

use gpui::{App, AppContext, Context, Entity, EventEmitter, Subscription};

use lune_ui::lune::Lune;
use lune_ui::services::changes::Change;
use lune_ui::services::ui_thread::Part;

use crate::ui_thread::GpuiThread;

struct State(Lune);

impl EventEmitter<Change> for State {}

impl State {
    fn emit_changes(&mut self, cx: &mut Context<Self>) {
        for change in self.0.take_changes() {
            cx.emit(change);
        }
    }
}

/// The app's one [`Lune`]. Clones are the same one.
#[derive(Clone)]
pub struct LuneEntity(Entity<State>);

impl LuneEntity {
    pub fn new(lune: Lune, cx: &mut App) -> Self {
        Self(cx.new(|_| State(lune)))
    }

    /// See [`Lune::start`].
    pub fn start(&self, cx: &mut App) {
        self.0.update(cx, |state, cx| {
            let thread = GpuiThread::running(cx, |state: &mut State, call, cx| {
                call(state);
                state.emit_changes(cx);
            });
            state
                .0
                .start(Part::new(thread, |state: &mut State| &mut state.0, |_| {}));
            state.emit_changes(cx);
        });
    }

    pub fn read<'a>(&self, cx: &'a App) -> &'a Lune {
        &self.0.read(cx).0
    }

    /// Calls `act`, then tells the views what it changed.
    pub fn update<R>(&self, cx: &mut App, act: impl FnOnce(&mut Lune) -> R) -> R {
        self.0.update(cx, |state, cx| {
            let result = act(&mut state.0);
            state.emit_changes(cx);
            result
        })
    }

    /// Calls `changed` on the view with each change, which redraws only what
    /// it asks to.
    pub fn on_change<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut changed: impl FnMut(&mut T, Change, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe(&self.0, move |view, _, change, cx| {
            changed(view, *change, cx);
        })
    }
}

#[cfg(test)]
#[path = "tests/lune_test.rs"]
mod tests;
