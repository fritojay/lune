//! Tool tips in the window's colors: macOS gives the
//! standard ones a see-through background with black text even when dark.

use std::rc::Rc;

use gpui::{
    Anchor, AnyView, App, Context, IntoElement, Pixels, Point, Render, SharedString, Window,
    anchored, div, prelude::*, px,
};

use crate::theme::{self, Theme, scaled};

const GAP_ABOVE_POINTER: f32 = 4.;
/// Clears the pointer's arrow, which hangs down from its position.
const GAP_BELOW_POINTER: f32 = 20.;

pub struct Tooltip {
    text: Rc<dyn Fn(&App) -> SharedString>,
    /// Where the pointer was when the tip opened.
    pointer: Point<Pixels>,
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        // gpui puts tips under the pointer. This one goes above it, or below
        // where there is no room; the padding is the gap on either side.
        anchored()
            .position(self.pointer)
            .anchor(Anchor::BottomLeft)
            .child(
                div()
                    .pt(px(GAP_BELOW_POINTER))
                    .pb(px(GAP_ABOVE_POINTER))
                    .child(
                        div()
                            .debug_selector(|| "tooltip".into())
                            .max_w(px(360.))
                            .px(px(6.))
                            .py(px(3.))
                            .bg(theme.window)
                            .font(theme::font(cx))
                            .text_size(scaled(0.92))
                            .text_color(theme.text)
                            .border_1()
                            .border_color(theme.border)
                            .child((self.text)(cx)),
                    ),
            )
    }
}

/// For `.tooltip(...)`: shows `text`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    showing(move |_| text.clone())
}

/// For `.tooltip(...)`: shows what `text` says of `cx`'s entity now. For a
/// text that can change under the pointer: gpui builds a tip from how things
/// were when the pointer came, even if a click changes them before it shows.
pub fn live<T: 'static>(
    cx: &Context<T>,
    text: fn(&T, &App) -> SharedString,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let entity = cx.weak_entity();
    showing(move |cx| entity.read_with(cx, text).unwrap_or_default())
}

fn showing(
    text: impl Fn(&App) -> SharedString + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: Rc<dyn Fn(&App) -> SharedString> = Rc::new(text);
    move |window, cx| {
        let pointer = window.mouse_position();
        cx.new(|_| Tooltip {
            text: text.clone(),
            pointer,
        })
        .into()
    }
}

#[cfg(test)]
#[path = "tests/tooltip_test.rs"]
mod tests;
