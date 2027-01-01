use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, Render, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};

use lune_core::TrackRef;
use lune_ui::lune::Lune;
use lune_ui::services::library::Update;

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
                    rows: Rc::new(BTreeSet::from([0, 1])),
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

/// Drags rows 0 and 1 of `source` from the strip onto the queue's rows, and
/// drops them at `y`.
fn drop_on_queue(source: TrackSource, y: f32, lune: &LuneEntity, cx: &mut TestAppContext) {
    let cx = queue_window(source, lune, cx);
    drag_from_strip(y, cx);
}

fn drag_from_strip(y: f32, cx: &mut VisualTestContext) {
    press(cx, point(px(20.), px(10.)));
    drag(cx, point(px(30.), px(20.)));
    for y in [150., 200., y] {
        drag(cx, over_row(y));
    }
    release(cx, over_row(y));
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
fn queue_rows_dropped_on_the_queue_move(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    drop_on_queue(TrackSource::Queue, 205., &lune, cx);
    let moved = queue_ids(&lune, cx);
    assert_eq!(moved.len(), 6);
    assert_ne!(moved, [1, 2, 3, 4, 5, 6]);
    drop_on_queue(TrackSource::Queue, BELOW_ROWS, &lune, cx);
    assert_eq!(queue_ids(&lune, cx), [3, 4, 5, 6, 1, 2]);
    // Where the cancelled drag last landed is forgotten.
    cancel_then_drop_at_once(&lune, cx);
    assert_eq!(queue_ids(&lune, cx), [1, 2, 3, 4, 5, 6]);
}

/// In the pane, under the last of six rows.
const BELOW_ROWS: f32 = 500.;

#[gpui::test]
fn view_rows_dropped_on_the_queue_are_added_where_they_land(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    let cx = queue_window(TrackSource::View, &lune, cx);
    edit(&lune, cx, |lune| {
        lune.apply(Update::Library(test_util::synthetic_catalog(20)));
    });
    let dropped = cx.update(|_, cx| lune.read(cx).track_ids(TrackSource::View, &[0, 1]));
    assert_eq!(dropped, [1, 2]);

    drag_from_strip(205., cx);
    assert_eq!(queue_ids(&lune, cx), [1, 2, 3, 4, 1, 2, 5, 6]);
    drag_from_strip(BELOW_ROWS, cx);
    assert_eq!(queue_ids(&lune, cx), [1, 2, 3, 4, 1, 2, 5, 6, 1, 2]);
    edit(&lune, cx, |lune| lune.player_mut().clear_queue());
    drag_from_strip(205., cx);
    assert_eq!(queue_ids(&lune, cx), dropped, "on an empty queue");
}

fn long_queue<'a>(
    lune: &LuneEntity,
    cx: &'a mut TestAppContext,
) -> (Entity<QueuePane>, &'a mut VisualTestContext) {
    let loaded = test_util::loaded_queue(1..=100);
    cx.update(|cx| lune.update(cx, |lune| lune.apply(loaded)));
    let lune = lune.clone();
    let (pane, cx) = cx.add_window_view(|_, cx| QueuePane::new(lune, cx));
    cx.simulate_resize(size(px(400.), px(600.)));
    cx.run_until_parked();
    (pane, cx)
}

fn edit(lune: &LuneEntity, cx: &mut VisualTestContext, act: impl FnOnce(&mut Lune)) {
    cx.update(|_, cx| lune.update(cx, act));
    cx.run_until_parked();
}

fn scroll_top(pane: &Entity<QueuePane>, cx: &mut VisualTestContext) -> Pixels {
    pane.read_with(cx, |pane, _| -pane.scroll.0.borrow().base_handle.offset().y)
}

#[gpui::test]
fn a_track_that_starts_is_scrolled_to_the_top(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    let (pane, cx) = long_queue(&lune, cx);
    for row in [50, 52, 3, 0] {
        edit(&lune, cx, |lune| lune.play(TrackSource::Queue, row));
        assert_eq!(scroll_top(&pane, cx), px(ROW_HEIGHT) * row, "row {row}");
    }
    edit(&lune, cx, |lune| lune.play(TrackSource::Queue, 99));
    let top = scroll_top(&pane, cx);
    assert!(top > px(ROW_HEIGHT) * 80 && top < px(ROW_HEIGHT) * 99);
}

#[gpui::test]
fn a_replaced_queue_is_scrolled_to_its_start_track(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    let (pane, cx) = long_queue(&lune, cx);
    let tracks = |ids: std::ops::RangeInclusive<i64>| -> Vec<TrackRef> {
        ids.map(|id| TrackRef {
            id,
            path: format!("/music/{id}.flac").into(),
            replaygain: Default::default(),
        })
        .collect()
    };
    // The second time, the same track plays at the same row of a new queue.
    for _ in 0..2 {
        edit(&lune, cx, |lune| {
            lune.player_mut().play_tracks(tracks(1..=200), 150);
        });
        assert_eq!(scroll_top(&pane, cx), px(ROW_HEIGHT) * 150);
        pane.read_with(cx, |pane, _| {
            pane.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        });
    }
}

#[gpui::test]
fn queue_edits_leave_the_list_where_it_is(cx: &mut TestAppContext) {
    let lune = cx.update(test_util::lune);
    let (pane, cx) = long_queue(&lune, cx);
    edit(&lune, cx, |lune| lune.play(TrackSource::Queue, 50));
    let top = scroll_top(&pane, cx);
    edit(&lune, cx, |lune| {
        lune.player_mut().move_queue_rows(&[0], 60)
    });
    edit(&lune, cx, |lune| {
        lune.player_mut().remove_queue_rows(&[1, 2])
    });
    // The current track itself, now at row 47.
    edit(&lune, cx, |lune| lune.player_mut().remove_queue_rows(&[47]));
    let current = cx.update(|_, cx| lune.read(cx).player().queue_index());
    assert_eq!(current, None);
    assert_eq!(scroll_top(&pane, cx), top);
}
