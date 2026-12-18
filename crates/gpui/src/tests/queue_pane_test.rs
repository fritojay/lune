use gpui::{
    Entity, Modifiers, MouseButton, Point, Render, TestAppContext, VisualTestContext, Window, div,
    point, px, size,
};
use lune_core::TrackRef;
use lune_ui::services::session;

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

fn queue_ids() -> Vec<i64> {
    session::lock_queue()
        .items()
        .iter()
        .map(|item| item.track_id)
        .collect()
}

/// Drags row 0 of `source` from the strip onto the queue's rows, and drops it.
fn drop_on_queue(source: TrackSource, cx: &mut TestAppContext) {
    let mut queue = session::lock_queue();
    queue.clear();
    queue.add((1..=6).map(|id| TrackRef {
        id,
        path: format!("/music/{id}.flac").into(),
        replaygain: Default::default(),
    }));
    drop(queue);
    let (_, cx) = cx.add_window_view(|_, cx| {
        let player = cx.new(PlayerBar::unopened);
        let filters = cx.new(FilterPane::new);
        let queue = cx.new(|cx| QueuePane::new(player, filters, cx));
        OverQueue { source, queue }
    });
    cx.simulate_resize(size(px(400.), px(600.)));
    cx.run_until_parked();
    let drag = |cx: &mut VisualTestContext, at: Point<_>| {
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
    };
    cx.simulate_mouse_down(
        point(px(20.), px(10.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    drag(cx, point(px(30.), px(20.)));
    // Over a row well inside the list, past the pane's heading.
    for y in [150., 200., 205.] {
        drag(cx, point(px(100.), px(STRIP + y)));
    }
    cx.simulate_mouse_up(
        point(px(100.), px(STRIP + 205.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
}

// One test: the queue is the process's, which tests running at once share.
#[gpui::test]
fn only_queue_rows_dropped_on_the_queue_move(cx: &mut TestAppContext) {
    drop_on_queue(TrackSource::View, cx);
    assert_eq!(queue_ids(), [1, 2, 3, 4, 5, 6]);
    drop_on_queue(TrackSource::Queue, cx);
    assert_ne!(queue_ids(), [1, 2, 3, 4, 5, 6]);
}
