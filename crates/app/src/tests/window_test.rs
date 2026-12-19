use gpui::{Bounds, point, px, size};

use super::*;

/// A 1000-wide window from x = 100: 600 of it is room the panes can take.
fn panes() -> Bounds<Pixels> {
    Bounds::new(point(px(100.), px(0.)), size(px(1000.), px(800.)))
}

#[test]
fn the_filter_pane_follows_the_divider_within_its_bounds() {
    let width = |x: f32, queue| pane_width(Divider::Filter, px(x), panes(), 0., queue);
    assert_eq!(width(400., None), 300.);
    assert_eq!(width(120., None), MIN_FILTER_WIDTH);
    assert_eq!(width(1000., None), 600.);
    assert_eq!(width(1000., Some(250.)), 350.);
}

#[test]
fn the_queue_follows_the_divider_within_its_bounds() {
    let width = |x: f32| pane_width(Divider::Queue, px(x), panes(), 250., None);
    assert_eq!(width(800.), 300.);
    assert_eq!(width(1050.), MIN_QUEUE_WIDTH);
    assert_eq!(width(200.), 350.);
}

#[test]
fn panes_keep_their_minimums_in_a_window_too_narrow_for_them() {
    let narrow = Bounds::new(point(px(0.), px(0.)), size(px(500.), px(800.)));
    assert_eq!(
        pane_width(Divider::Filter, px(400.), narrow, 0., Some(200.)),
        MIN_FILTER_WIDTH
    );
    assert_eq!(
        pane_width(Divider::Queue, px(0.), narrow, 300., None),
        MIN_QUEUE_WIDTH
    );
}

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui::test]
fn a_window_closed_before_the_app_quits_is_still_saved(cx: &mut gpui::TestAppContext) {
    thread_local!(static SAVED: Cell<u32> = const { Cell::new(0) });
    let window = cx.add_window(|_, _| Empty);
    window
        .update(cx, |_, window, cx| {
            at_quit(cx.entity(), cx, |_, _| SAVED.set(SAVED.get() + 1));
            window.remove_window();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    cx.quit();
    assert_eq!(SAVED.get(), 1);
}
