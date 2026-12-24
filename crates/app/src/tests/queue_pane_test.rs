use std::rc::Rc;

use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, Render, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use lune_core::TrackRef;
use lune_ui::services::session::QueueManager;

use super::*;
use crate::filter_pane::FilterPane;
use crate::player_bar::PlayerBar;
use crate::reorder::{self, DraggedRows};

/// A strip of rows of `source` to drag from, over the queue pane.
struct OverQueue {
    source: TrackSource,
    queue: Entity<QueuePane>,
}

impl Render for OverQueue {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().id("drag-source").h(px(STRIP)).flex_none().on_drag(
                DraggedRows {
                    source: self.source,
                    rows: vec![0],
                },
                reorder::preview,
            ))
            .child(div().flex_1().child(self.queue.clone()))
    }
}

const STRIP: f32 = 30.;

fn queue_ids(queue: &QueueManager) -> Vec<i64> {
    queue
        .get()
        .items()
        .iter()
        .map(|item| item.track_id)
        .collect()
}

/// The queue pane, holding tracks 1 to 6, under a strip of `source` rows.
fn queue_window<'a>(
    source: TrackSource,
    queue: &Rc<QueueManager>,
    cx: &'a mut TestAppContext,
) -> &'a mut VisualTestContext {
    let track = |id| TrackRef {
        id,
        path: format!("/music/{id}.flac").into(),
        replaygain: Default::default(),
    };
    queue.clear();
    queue.add((1..=6).map(track).collect());
    let (_, cx) = cx.add_window_view(|_, cx| {
        let player = cx.new(|cx| PlayerBar::unopened(Rc::clone(queue), cx));
        let filters = cx.new(FilterPane::new);
        let queue = cx.new(|cx| QueuePane::new(player, filters, cx));
        OverQueue { source, queue }
    });
    cx.simulate_resize(size(px(400.), px(600.)));
    cx.run_until_parked();
    cx
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
}

fn drag(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
}

fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// Over a row well inside the list, past the pane's heading.
fn over_row(y: f32) -> Point<Pixels> {
    point(px(100.), px(STRIP + y))
}

/// Drags row 0 of `source` from the strip onto the queue's rows, and drops it.
fn drop_on_queue(source: TrackSource, queue: &Rc<QueueManager>, cx: &mut TestAppContext) {
    let cx = queue_window(source, queue, cx);
    press(cx, point(px(20.), px(10.)));
    drag(cx, point(px(30.), px(20.)));
    for y in [150., 200., 205.] {
        drag(cx, over_row(y));
    }
    release(cx, over_row(205.));
}

/// Drags a queue row over another and lets go outside the list, then
/// drags one again and lets go as soon as the drag starts.
fn cancel_then_drop_at_once(queue: &Rc<QueueManager>, cx: &mut TestAppContext) {
    let cx = queue_window(TrackSource::Queue, queue, cx);
    press(cx, over_row(150.));
    drag(cx, over_row(160.));
    drag(cx, over_row(205.));
    drag(cx, point(px(20.), px(10.)));
    release(cx, point(px(20.), px(10.)));
    press(cx, over_row(150.));
    drag(cx, over_row(160.));
    release(cx, over_row(160.));
}

#[gpui::test]
fn only_queue_rows_dropped_on_the_queue_move(cx: &mut TestAppContext) {
    let queue = Rc::default();
    drop_on_queue(TrackSource::View, &queue, cx);
    assert_eq!(queue_ids(&queue), [1, 2, 3, 4, 5, 6]);
    drop_on_queue(TrackSource::Queue, &queue, cx);
    assert_ne!(queue_ids(&queue), [1, 2, 3, 4, 5, 6]);
    // Where the cancelled drag last landed is forgotten.
    cancel_then_drop_at_once(&queue, cx);
    assert_eq!(queue_ids(&queue), [1, 2, 3, 4, 5, 6]);
}
