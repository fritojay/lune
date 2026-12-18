//! The now-playing line, as `NowPlayingBar.qml`'s: while playing, a line
//! too long to fit scrolls like a news ticker. A second copy follows the
//! first, so the loop restarts without a jump.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, Pixels, SharedString, Window, canvas, div,
    prelude::*, px,
};

use crate::theme::Theme;

/// Between the line and its copy.
const GAP: f32 = 48.;
/// At the start of each pass.
const PAUSE: Duration = Duration::from_secs(2);
/// Pixels a second.
const SPEED: f32 = 40.;

#[derive(Default)]
struct TickerState {
    /// What the line showed, so a changed track reads from the start.
    text: SharedString,
    /// When the line started scrolling.
    started: Option<Instant>,
    /// As last drawn: the line's own width and the room it has.
    line_width: Rc<Cell<Pixels>>,
    room: Rc<Cell<Pixels>>,
}

pub fn ticker(
    id: impl Into<ElementId>,
    heading: SharedString,
    detail: Option<SharedString>,
    playing: bool,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(id, cx, |_, _| TickerState::default());
    let text: SharedString = match &detail {
        Some(detail) => format!("{heading}\n{detail}").into(),
        None => heading.clone(),
    };
    let (line_width, room, scrolls, shift) = state.update(cx, |state, _| {
        let scrolls = playing && state.line_width.get() > state.room.get();
        // Stopping leaves the line where it was; a paused or changed track
        // reads from the start.
        if !scrolls || state.text != text {
            state.started = None;
            state.text = text;
        }
        if scrolls && state.started.is_none() {
            state.started = Some(Instant::now());
        }
        let shift = state.started.map_or(0., |started| {
            shift(started.elapsed(), f32::from(state.line_width.get()))
        });
        (state.line_width.clone(), state.room.clone(), scrolls, shift)
    });
    if scrolls {
        window.request_animation_frame();
    }
    let muted = theme.muted();
    let line = move |width: Option<Rc<Cell<Pixels>>>| {
        div()
            .relative()
            .flex_none()
            .flex()
            .gap_2()
            .whitespace_nowrap()
            .child(div().font_weight(FontWeight::BOLD).child(heading.clone()))
            .children(detail.clone().map(|d| div().text_color(muted).child(d)))
            .children(width.map(record_width))
    };
    div()
        .relative()
        .w_full()
        .overflow_hidden()
        .child(record_width(room))
        .child(
            div()
                .relative()
                .left(px(-shift))
                .flex()
                .gap(px(GAP))
                .child(line(Some(line_width)))
                .when(scrolls, |row| row.child(line(None))),
        )
        .into_any_element()
}

/// How far the line has moved `elapsed` into scrolling: each pass waits,
/// then moves by the line and the gap, where its copy takes its place.
fn shift(elapsed: Duration, line_width: f32) -> f32 {
    let distance = line_width + GAP;
    let pause = PAUSE.as_secs_f32();
    let phase = elapsed.as_secs_f32() % (pause + distance / SPEED);
    ((phase - pause) * SPEED).clamp(0., distance)
}

/// Records its parent's drawn width in `width`, redrawing when it changes
/// so the next frame knows whether the line fits.
fn record_width(width: Rc<Cell<Pixels>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if width.replace(bounds.size.width) != bounds.size.width {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_waits_then_moves_the_copy_into_place() {
        let at = |secs: f32| shift(Duration::from_secs_f32(secs), 352.);
        assert_eq!(at(0.), 0.);
        assert_eq!(at(1.9), 0.);
        assert!((at(3.) - 40.).abs() < 0.01);
        // 400 px at 40 px/s ends 12 s in, where the next pass waits again.
        assert!((at(11.99) - 399.6).abs() < 0.1);
        assert_eq!(at(12.5), 0.);
    }
}
