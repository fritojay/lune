//! About Lune, as `AboutDialog.qml`: the icon, the version, and where to
//! look for a newer one.

use std::sync::Arc;

use gpui::{
    App, AppContext, FocusHandle, FontWeight, Image, ImageFormat, IntoElement, Render, Window, div,
    img, prelude::*, px,
};

use crate::dialog::{self, button, frame, overlay};
use crate::theme::{Theme, scaled};

const RELEASES: &str = "https://github.com/fritojay/lune/releases";

pub struct About {
    icon: Arc<Image>,
    focus: FocusHandle,
}

/// The app icon, which the bundles take from `packaging/` too.
pub const ICON_PNG: &[u8] = include_bytes!("../../../packaging/icon/lune-1024.png");

pub fn show(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| About {
        icon: Arc::new(Image::from_bytes(ImageFormat::Png, ICON_PNG.to_vec())),
        focus: cx.focus_handle(),
    });
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

impl Render for About {
    fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let body = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .py(px(12.))
            .child(img(self.icon.clone()).size(px(128.)))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(scaled(1.4))
                    .child("Lune"),
            )
            .child(
                div()
                    .text_color(theme.muted())
                    .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(
                div()
                    .id("check-for-updates")
                    .text_color(theme.highlight)
                    .underline()
                    .cursor_pointer()
                    .child("Check for updates")
                    .on_click(|_, _, cx| cx.open_url(RELEASES)),
            );
        let close = button("close-about", "Close", true, true, &theme)
            .on_click(|_, window, cx| dialog::close(window, cx))
            .into_any_element();
        overlay(&self.focus).child(frame("About Lune".into(), 560., &theme, body, vec![close]))
    }
}
