use std::time::Duration;

use gpui::{Bounds, Modifiers, TestAppContext, point, size};

use super::*;

struct Hovered(&'static str);

impl Render for Hovered {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("hovered").size_full().tooltip(text(self.0))
    }
}

/// Where the tip for `tip` is drawn with the pointer at `pointer`.
fn shown_at(tip: &'static str, pointer: Point<Pixels>, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let (_, cx) = cx.add_window_view(|_, _| Hovered(tip));
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    cx.simulate_mouse_move(pointer, None, Modifiers::default());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.debug_bounds("tooltip").expect("the tip is shown")
}

#[gpui::test]
fn a_tip_never_covers_the_pointer_and_stays_in_the_window(cx: &mut TestAppContext) {
    let long = "Some tracks are much louder than others, so you keep turning the volume up and down. ReplayGain does that for you.";
    let window = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    for tip in ["Next", long] {
        for x in [1., 400., 799.] {
            for (y, above) in [(1., false), (300., true), (599., true)] {
                let pointer = point(px(x), px(y));
                let tip = shown_at(tip, pointer, cx);
                if above {
                    assert!(tip.bottom() < pointer.y, "{pointer:?}: {tip:?}");
                } else {
                    assert!(tip.top() >= pointer.y + px(16.), "{pointer:?}: {tip:?}");
                }
                assert_eq!(tip.intersect(&window), tip, "{pointer:?}");
                assert!(tip.size.width <= px(360.), "{pointer:?}: {tip:?}");
            }
        }
    }
}

struct Toggle(bool);

impl Toggle {
    fn tip(&self, _: &App) -> SharedString {
        if self.0 { "Shuffle is on" } else { "Off" }.into()
    }
}

impl Render for Toggle {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().id("toggle").size_full().tooltip(live(cx, Self::tip))
    }
}

#[gpui::test]
fn a_live_tip_shows_a_change_made_before_or_after_it_opens(cx: &mut TestAppContext) {
    let pointer = point(px(400.), px(300.));
    let off = shown_at("Off", pointer, cx);
    let on = shown_at("Shuffle is on", pointer, cx);
    assert_ne!(on, off);

    let (toggle, cx) = cx.add_window_view(|_, _| Toggle(false));
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    cx.simulate_mouse_move(pointer, None, Modifiers::default());
    let set = |on, cx: &mut gpui::VisualTestContext| {
        toggle.update(cx, |toggle, cx| {
            toggle.0 = on;
            cx.notify();
        });
        cx.run_until_parked();
    };
    set(true, cx);
    assert_eq!(cx.debug_bounds("tooltip"), None, "not open yet");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("tooltip"), Some(on));
    set(false, cx);
    assert_eq!(cx.debug_bounds("tooltip"), Some(off));
}
