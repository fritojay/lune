//! The grouping bar, as `GroupingBar.qml`: a tab for each way to group the
//! library, and Playlists.

use gpui::{Context, Entity, FontWeight, IntoElement, Render, Window, div, prelude::*, px};

use lune_ui::services::session::{self, Change};
use lune_ui::state::sources::{Sources, Tab};

use crate::filter_pane::FilterPane;
use crate::theme::Theme;
use crate::ui_thread::GpuiThread;

pub struct GroupingBar {
    sources: Sources,
    filters: Entity<FilterPane>,
}

impl GroupingBar {
    /// Follows the source the main pane shows from now on.
    pub fn new(filters: Entity<FilterPane>, cx: &mut Context<Self>) -> Self {
        session::on_change(GpuiThread::new(cx), Change::Browse, |bar: &mut Self| {
            bar.sources.browsed();
        })
        .detach();
        Self {
            sources: Sources::default(),
            filters,
        }
    }
}

impl Render for GroupingBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let tabs = (0..self.sources.len()).filter_map(|row| {
            let source = *self.sources.get(row)?;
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
                    bar.sources.choose(tab);
                    bar.filters
                        .update(cx, |filters, cx| filters.show_source(tab, cx));
                    cx.notify();
                }));
            let divider = (source.tab == Tab::Playlists)
                .then(|| div().w(px(1.)).h(px(18.)).mx_1().bg(theme.border));
            Some(div().flex().items_center().children(divider).child(tab))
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
