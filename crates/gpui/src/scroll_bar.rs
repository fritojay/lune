//! Scroll bars, as `ListScrollBar.qml` on Qt's Fusion style: a rounded
//! handle in a tint of the text color, darker while pressed, that shows while
//! the view scrolls or the pointer is on the bar, and fades soon after. A
//! press on the bar outside the handle moves the handle there. gpui draws
//! none of its own.
//!
//! Put the bar last in a `relative` box the size of the scrolling view: it
//! covers the view's right edge.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, Div, ElementId, Entity, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Stateful,
    UniformListScrollHandle, Window, canvas, div, point, prelude::*, px,
};

use crate::theme::Theme;

/// The bar's width, as Fusion's: a 6 px handle with 2 px around it.
pub const WIDTH: f32 = 10.;
const HANDLE_WIDTH: f32 = 6.;
const MIN_HANDLE: f32 = 24.;
/// How long the bar stays after the view stops: Fusion's pause and fade.
const LINGER: Duration = Duration::from_millis(650);

/// What a bar scrolls.
#[derive(Clone)]
pub enum Scrolled {
    /// A `list`, whose rows are measured as they are drawn.
    List(ListState),
    /// A scrolling `div`, or a `uniform_list`'s handle.
    Handle(ScrollHandle),
}

impl From<&ListState> for Scrolled {
    fn from(list: &ListState) -> Self {
        Self::List(list.clone())
    }
}

impl From<&ScrollHandle> for Scrolled {
    fn from(handle: &ScrollHandle) -> Self {
        Self::Handle(handle.clone())
    }
}

impl From<&UniformListScrollHandle> for Scrolled {
    fn from(handle: &UniformListScrollHandle) -> Self {
        Self::Handle(handle.0.borrow().base_handle.clone())
    }
}

impl Scrolled {
    /// How far the view is scrolled down, and how far it can go.
    fn position(&self) -> (Pixels, Pixels) {
        match self {
            Self::List(list) => (
                -list.scroll_px_offset_for_scrollbar().y,
                list.max_offset_for_scrollbar().y,
            ),
            Self::Handle(handle) => (-handle.offset().y, handle.max_offset().y),
        }
    }

    fn scroll_to(&self, y: Pixels) {
        match self {
            Self::List(list) => list.set_offset_from_scrollbar(point(px(0.), -y)),
            Self::Handle(handle) => {
                let x = handle.offset().x;
                handle.set_offset(point(x, -y));
            }
        }
    }

    fn drag(&self, started: bool) {
        if let Self::List(list) = self {
            if started {
                list.scrollbar_drag_started();
            } else {
                list.scrollbar_drag_ended();
            }
        }
    }
}

#[derive(Default)]
struct BarState {
    /// Where in the handle it was grabbed, while it is dragged.
    grab: Option<Pixels>,
    hovered: bool,
    /// The offset last drawn; `None` before the first frame.
    last_offset: Option<Pixels>,
    /// Until when it shows after the view last moved.
    shown_until: Option<Instant>,
}

/// The bar for `scrolled`, or nothing while everything fits. `id` must be
/// unique in the view.
pub fn scroll_bar(
    id: impl Into<ElementId>,
    scrolled: impl Into<Scrolled>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = id.into();
    let scrolled = scrolled.into();
    let state = window.use_keyed_state(id.clone(), cx, |_, _| BarState::default());
    let (offset, max) = scrolled.position();
    if max <= px(0.) {
        return div().into_any_element();
    }
    note_scroll(&state, offset, cx);
    let bar = state.read(cx);
    let pressed = bar.grab.is_some();
    let shown =
        pressed || bar.hovered || bar.shown_until.is_some_and(|until| Instant::now() < until);
    let color = theme.tint(if pressed { 0.65 } else { 0.45 });
    let (hover, press, drag, release) = (state.clone(), state.clone(), state.clone(), state);
    let (press_scroll, drag_scroll, release_scroll) =
        (scrolled.clone(), scrolled.clone(), scrolled);
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(WIDTH))
        .occlude()
        .on_hover(move |hovered, _, cx| {
            hover.update(cx, |bar, cx| {
                bar.hovered = *hovered;
                cx.notify();
            });
        })
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |_, bounds: Bounds<Pixels>, window, _| {
                    let track = bounds.size.height;
                    let length = handle_length(track, max);
                    let top = (track - length) * (offset / max);
                    if shown {
                        let handle = Bounds::new(
                            point(
                                bounds.right() - px((WIDTH + HANDLE_WIDTH) / 2.),
                                bounds.top() + top,
                            ),
                            gpui::size(px(HANDLE_WIDTH), length),
                        );
                        window.paint_quad(
                            gpui::PaintQuad::new(handle)
                                .background(color)
                                .corner_radii(px(HANDLE_WIDTH / 2.)),
                        );
                    }
                    // Where the handle's top goes for a pointer at `y`, grabbed
                    // `grab` below its top.
                    let to = move |y: Pixels, grab: Pixels| {
                        let room = (track - length).max(px(1.));
                        max * ((y - bounds.top() - grab) / room).clamp(0., 1.)
                    };
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !bounds.contains(&event.position)
                        {
                            return;
                        }
                        let y = event.position.y - bounds.top();
                        // Off the handle, the handle jumps there, centered.
                        let grab = if y >= top && y <= top + length {
                            y - top
                        } else {
                            length / 2.
                        };
                        press_scroll.drag(true);
                        press_scroll.scroll_to(to(event.position.y, grab));
                        press.update(cx, |bar, cx| {
                            bar.grab = Some(grab);
                            cx.notify();
                        });
                        cx.stop_propagation();
                        window.refresh();
                    });
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        let grab = drag.read(cx).grab;
                        if phase == DispatchPhase::Bubble
                            && let Some(grab) = grab
                            && event.pressed_button == Some(MouseButton::Left)
                        {
                            drag_scroll.scroll_to(to(event.position.y, grab));
                            cx.stop_propagation();
                            window.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && release.read(cx).grab.is_some()
                        {
                            release_scroll.drag(false);
                            release.update(cx, |bar, cx| {
                                bar.grab = None;
                                cx.notify();
                            });
                            window.refresh();
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// The handle's length: the share of the content in view, but at least
/// long enough to grab.
fn handle_length(track: Pixels, max: Pixels) -> Pixels {
    let content = track + max;
    (track * (track / content)).max(px(MIN_HANDLE)).min(track)
}

/// Shows the bar for a while after the view moved, then hides it.
fn note_scroll(state: &Entity<BarState>, offset: Pixels, cx: &mut App) {
    state.update(cx, |bar, cx| {
        let last = bar.last_offset.replace(offset);
        // The first frame is where the view starts, not a scroll.
        if last.is_none_or(|last| last == offset) {
            return;
        }
        let until = Instant::now() + LINGER;
        bar.shown_until = Some(until);
        cx.spawn(async move |bar, cx| {
            cx.background_executor().timer(LINGER).await;
            bar.update(cx, |bar, cx| {
                if bar.shown_until == Some(until) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    });
}

/// `content`, a scrolling `div`, with its bar over its right edge. Size the
/// box this returns, and make `content` fill it, or let `content` size it.
pub fn with_bar(
    id: &'static str,
    content: Stateful<Div>,
    handle: &ScrollHandle,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    // Clipped, so its content's height doesn't count toward the box's.
    div()
        .relative()
        .overflow_hidden()
        .child(content.overflow_y_scroll().track_scroll(handle))
        .child(scroll_bar(id, handle, theme, window, cx))
}
