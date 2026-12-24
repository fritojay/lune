use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, Render, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};

use super::*;
use crate::reorder::{self, DraggedRows};
use crate::test_util;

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

fn queue_ids(lune: &LuneEntity, cx: &mut TestAppContext) -> Vec<i64> {
    let queue = cx.update(|cx| lune.read(cx).player().queue());
    queue.items().iter().map(|item| item.track_id).collect()
}

/// The queue pane, holding tracks 1 to 6, under a strip of `source` rows.
fn queue_window<'a>(
    source: TrackSource,
    lune: &LuneEntity,
    cx: &'a mut TestAppContext,
) -> &'a mut VisualTestContext {
    let loaded = test_util::loaded_queue(1..=6);
    cx.update(|cx| lune.update(cx, |lune| lune.apply(loaded)));
    let lune = lune.clone();
    let (_, cx) = cx.add_window_view(|_, cx| {
        let queue = cx.new(|cx| QueuePane::new(lune, cx));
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
fn drop_on_queue(source: TrackSource, lune: &LuneEntity, cx: &mut TestAppContext) {
    let cx = queue_window(source, lune, cx);
    press(cx, point(px(20.), px(10.)));
    drag(cx, point(px(30.), px(20.)));
    for y in [150., 200., 205.] {
        drag(cx, over_row(y));
    }
    release(cx, over_row(205.));
}

/// Drags a queue row over another and lets go outside the list, then
/// drags one again and lets go as soon as the drag starts.
fn cancel_then_drop_at_once(lune: &LuneEntity, cx: &mut TestAppContext) {
    let cx = queue_window(TrackSource::Queue, lune, cx);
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
    let lune = cx.update(test_util::lune);
    drop_on_queue(TrackSource::View, &lune, cx);
    assert_eq!(queue_ids(&lune, cx), [1, 2, 3, 4, 5, 6]);
    drop_on_queue(TrackSource::Queue, &lune, cx);
    assert_ne!(queue_ids(&lune, cx), [1, 2, 3, 4, 5, 6]);
    // Where the cancelled drag last landed is forgotten.
    cancel_then_drop_at_once(&lune, cx);
    assert_eq!(queue_ids(&lune, cx), [1, 2, 3, 4, 5, 6]);
}
