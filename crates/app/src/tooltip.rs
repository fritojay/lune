//! Tool tips in the window's colors, as `PlainToolTip.qml`: macOS gives the
//! standard ones a see-through background with black text even when dark.

use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use crate::theme::Theme;

pub struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        div()
            .max_w(px(360.))
            .px(px(6.))
            .py(px(3.))
            .bg(theme.window)
            .text_color(theme.text)
            .border_1()
            .border_color(theme.border)
            .child(self.0.clone())
    }
}

/// For `.tooltip(...)`: shows `text`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}
