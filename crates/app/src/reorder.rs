//! Dragging rows to a new place in a playlist or the queue, or from the track
//! list to the queue: a line shows where they would land, and dropping them
//! there puts them there, keeping their order.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, Entity, FontWeight, IntoElement, Pixels, Point, Render, Window, div,
    prelude::*, px,
};

use lune_ui::services::selection::TrackSource;
use lune_ui::state::track_selection::{DropLine, drop_line};

use crate::theme::{self, Theme};

/// The rows a drag carries: the selection if it started on a selected row,
/// otherwise that row alone.
#[derive(Clone)]
pub struct DraggedRows {
    pub source: TrackSource,
    pub rows: Rc<BTreeSet<usize>>,
}

impl DraggedRows {
    /// The drag under way, if it carries rows.
    pub fn active(cx: &App) -> Option<&Self> {
        cx.active_drag()?.value.downcast_ref::<Self>()
    }
}

/// What follows the pointer: how many tracks are moving.
pub struct Preview(usize);

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let text = if self.0 == 1 {
            "1 track".to_owned()
        } else {
            format!("{} tracks", self.0)
        };
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded_sm()
            .bg(theme.highlight)
            .text_color(theme.highlighted_text)
            .font(theme::font(cx))
            .font_weight(FontWeight::BOLD)
            .child(text)
    }
}

pub fn preview(
    rows: &DraggedRows,
    _: Point<Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> Entity<Preview> {
    cx.new(|_| Preview(rows.rows.len()))
}

/// The row a drag at `position` over `row`, drawn at `bounds`, lands
/// before: that row, or the next one from its lower half on.
pub fn landing(row: usize, bounds: Bounds<Pixels>, position: Point<Pixels>) -> Option<usize> {
    if !bounds.contains(&position) {
        return None;
    }
    let lower = position.y > bounds.center().y;
    Some(row + usize::from(lower))
}

/// The line over or under `row` where a drag would land, if it lands by it.
pub fn line(
    row: usize,
    last_row: Option<usize>,
    drop_row: Option<usize>,
    theme: &Theme,
) -> Option<Div> {
    let line = div()
        .absolute()
        .left_0()
        .right_0()
        .h(px(2.))
        .bg(theme.highlight);
    match drop_line(row, last_row, drop_row) {
        DropLine::None => None,
        DropLine::Above => Some(line.top(px(-1.))),
        DropLine::Below => Some(line.bottom(px(-1.))),
    }
}

#[cfg(test)]
#[path = "tests/reorder_test.rs"]
mod tests;
