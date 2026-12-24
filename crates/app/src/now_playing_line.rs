//! The line naming the track playing, at the top of the now-playing bar:
//! while playing, a line too long to fit scrolls like a news ticker. A second
//! copy follows the first, so the loop restarts without a jump.
//!
//! It is a view beside the bar's, not in it: a view's redraw redraws the
//! views it is in, and scrolling redraws on every frame.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, FontWeight, IntoElement, MouseButton, Pixels, Render, SharedString, Window, div,
    prelude::*, px,
};

use lune_ui::services::changes::Change;

use crate::layout::record_width;
use crate::lune::LuneEntity;
use crate::player_bar;
use crate::theme::Theme;

/// Between the line and its copy.
const GAP: f32 = 48.;
/// At the start of each pass.
const PAUSE: Duration = Duration::from_secs(2);
/// Pixels a second.
const SPEED: f32 = 40.;

pub struct NowPlayingLine {
    shown: Shown,
    /// When the line started scrolling.
    started: Option<Instant>,
    /// As last drawn: the line's own width and the room it has.
    line_width: Rc<Cell<Pixels>>,
    room: Rc<Cell<Pixels>>,
}

#[derive(Clone, PartialEq)]
struct Shown {
    heading: SharedString,
    detail: Option<SharedString>,
    playing: bool,
}

impl Shown {
    fn of(lune: &LuneEntity, cx: &App) -> Self {
        let player = lune.read(cx).player();
        let (heading, detail) = player_bar::heading(player);
        Self {
            heading,
            detail,
            playing: player.playing(),
        }
    }
}

impl NowPlayingLine {
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        let shown = Shown::of(&lune, cx);
        lune.clone()
            .on_change(cx, move |line, change, cx| {
                if change == Change::Playback {
                    line.show(Shown::of(&lune, cx), cx);
                }
            })
            .detach();
        Self {
            shown,
            started: None,
            line_width: Rc::default(),
            room: Rc::default(),
        }
    }

    /// Another track reads from the start.
    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        if shown == self.shown {
            return;
        }
        if (&shown.heading, &shown.detail) != (&self.shown.heading, &self.shown.detail) {
            self.started = None;
        }
        self.shown = shown;
        cx.notify();
    }
}

impl Render for NowPlayingLine {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let scrolls = self.shown.playing && self.line_width.get() > self.room.get();
        if scrolls {
            self.started.get_or_insert_with(Instant::now);
            window.request_animation_frame();
        } else {
            // A paused line reads from the start.
            self.started = None;
        }
        let shift = self.started.map_or(0., |started| {
            shift(started.elapsed(), f32::from(self.line_width.get()))
        });
        let muted = theme.muted();
        let Shown {
            heading, detail, ..
        } = self.shown.clone();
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
            .px(px(10.))
            .pt(px(8.))
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.window)
            // Stops a click in the bar from reaching the list behind.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .w_full()
                    .overflow_hidden()
                    .child(record_width(self.room.clone()))
                    .child(
                        div()
                            .relative()
                            .left(px(-shift))
                            .flex()
                            .gap(px(GAP))
                            .child(line(Some(self.line_width.clone())))
                            .when(scrolls, |row| row.child(line(None))),
                    ),
            )
    }
}

/// How far the line has moved `elapsed` into scrolling: each pass waits,
/// then moves by the line and the gap, where its copy takes its place.
fn shift(elapsed: Duration, line_width: f32) -> f32 {
    let distance = line_width + GAP;
    let pause = PAUSE.as_secs_f32();
    let phase = elapsed.as_secs_f32() % (pause + distance / SPEED);
    ((phase - pause) * SPEED).clamp(0., distance)
}

#[cfg(test)]
#[path = "tests/now_playing_line_test.rs"]
mod tests;
