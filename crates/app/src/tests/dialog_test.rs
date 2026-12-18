use gpui::{Focusable, TestAppContext};

use super::*;

struct Plain(FocusHandle);

impl Render for Plain {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}

impl Focusable for Plain {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

#[gpui::test]
fn each_closed_dialog_gives_the_focus_back_to_what_had_it(cx: &mut TestAppContext) {
    let (main, cx) = cx.add_window_view(|_, cx| Plain(cx.focus_handle()));
    let first = cx.new(|cx| Plain(cx.focus_handle()));
    let second = cx.new(|cx| Plain(cx.focus_handle()));
    let focused = |view: &Entity<Plain>, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| view.focus_handle(cx).is_focused(window))
    };
    cx.update(|window, cx| {
        window.focus(&main.focus_handle(cx), cx);
        show(first.clone().into(), &first.focus_handle(cx), window, cx);
        show(second.clone().into(), &second.focus_handle(cx), window, cx);
    });
    assert!(focused(&second, cx));
    assert_eq!(cx.update(|_, cx| shown(cx).len()), 2);
    cx.update(close);
    assert!(focused(&first, cx));
    cx.update(close);
    assert!(focused(&main, cx));
    assert!(cx.update(|_, cx| shown(cx).is_empty()));
}
