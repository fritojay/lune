//! The grouping bar: a tab for each way to group the
//! library, and Playlists.

use gpui::{Context, Entity, FontWeight, IntoElement, Render, Window, div, prelude::*, px};

use lune_ui::services::changes::Change;
use lune_ui::state::sources::{Tab, sources};

use crate::filter_pane::FilterPane;
use crate::lune::LuneEntity;
use crate::theme::Theme;

pub struct GroupingBar {
    lune: LuneEntity,
    filters: Entity<FilterPane>,
}

impl GroupingBar {
    /// Follows the source the main pane shows from now on.
    pub fn new(lune: LuneEntity, filters: Entity<FilterPane>, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, |_, change, cx| {
            if change == Change::Browse {
                cx.notify();
            }
        })
        .detach();
        Self { lune, filters }
    }
}

impl Render for GroupingBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let shown = self.lune.read(cx).browser().source();
        let tabs = sources(shown).into_iter().map(|source| {
            let tab = source.tab;
            let hover = theme.hover();
            let tab = div()
                .id(tab.id())
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if source.current {
                    theme.highlight
                } else {
                    crate::theme::transparent()
                })
                .hover(move |s| s.bg(hover))
                .when(source.current, |tab| tab.font_weight(FontWeight::BOLD))
                .when(!source.current, |tab| tab.text_color(theme.muted()))
                .child(source.tab.title())
                .on_click(cx.listener(move |bar, _, _, cx| {
                    bar.filters
                        .update(cx, |filters, cx| filters.show_source(tab, cx));
                }));
            let divider = (source.tab == Tab::Playlists)
                .then(|| div().w(px(1.)).h(px(18.)).mx_1().bg(theme.border));
            div().flex().items_center().children(divider).child(tab)
        });
        div()
            .flex()
            .items_center()
            .px(px(6.))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.window)
            .children(tabs)
    }
}
