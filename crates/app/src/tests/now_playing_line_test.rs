use gpui::TestAppContext;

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

#[gpui::test]
fn only_a_line_too_long_to_fit_asks_for_frames_and_only_while_playing(cx: &mut TestAppContext) {
    let (line, cx) = cx.add_window_view(|_, cx| {
        let player = cx.new(|cx| PlayerBar::unopened(Rc::default(), cx));
        NowPlayingLine::new(&player, cx)
    });
    let mut frames = |heading: String, playing| {
        line.update(cx, |line, cx| {
            let shown = Shown {
                heading: heading.into(),
                detail: None,
                playing,
            };
            line.show(shown, cx);
        });
        // The first frames measure the line.
        for _ in 0..3 {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
        }
        cx.update(|window, cx| window.simulate_next_frame(cx))
    };
    let long = "Title ".repeat(500);
    assert_eq!(frames("Title".to_owned(), true), 0);
    assert_ne!(frames(long.clone(), true), 0);
    assert_eq!(frames(long, false), 0);
}
