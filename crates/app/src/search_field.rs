//! The search field above the filter pane: it
//! searches as you type, and Escape or its clear button empties it.

use gpui::{
    ColorExt, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Window, div,
    prelude::*, px, rgb_to_hsla,
};
use gpui_elements::editable_text::actions::Escape;
use gpui_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_input};
use lune_ui::services::changes::Change;

use crate::filter_pane::FilterPane;
use crate::icons::icon;
use crate::lune::LuneEntity;
use crate::theme::Theme;

pub struct SearchField {
    text: Entity<EditableTextState>,
    filters: Entity<FilterPane>,
}

impl SearchField {
    pub fn new(lune: LuneEntity, filters: Entity<FilterPane>, cx: &mut Context<Self>) -> Self {
        let saved = StringStorage::from(lune.read(cx).browser().search_text());
        let text = cx.new(|cx| EditableTextState::new(saved, cx));
        let searched = lune.clone();
        cx.subscribe(&text, move |_, text, _: &TextChanged, cx| {
            let search = text.read(cx).as_str().to_owned();
            searched.update(cx, |lune| lune.set_search(search));
            cx.notify();
        })
        .detach();
        lune.on_change(cx, |field, change, cx| {
            if change == Change::SearchCleared {
                field.clear(cx);
            }
        })
        .detach();
        Self { text, filters }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.emplace("", cx));
    }
}

impl Focusable for SearchField {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for SearchField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let focused = self.text.focus_handle(cx).is_focused(window);
        let empty = self.text.read(cx).as_str().is_empty();
        let hover = theme.hover();
        let clear = (!empty).then(|| {
            div()
                .id("clear-search")
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon("clear", px(12.), theme.text))
                .on_click(cx.listener(|field, _, _, cx| field.clear(cx)))
        });
        div()
            .p(px(6.))
            .pb_0()
            // Before the field's own Escape, which only blurs it.
            // Escape empties it and moves on to the list.
            .capture_action(cx.listener(|field, _: &Escape, window, cx| {
                field.clear(cx);
                let list = field.filters.read(cx).focus.clone();
                window.focus(&list, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .relative()
                    .rounded_sm()
                    .border_1()
                    .border_color(if focused {
                        theme.highlight
                    } else {
                        theme.border
                    })
                    .bg(theme.base)
                    .child(
                        text_input("search")
                            .state(self.text.downgrade())
                            .placeholder("Search")
                            .placeholder_color(theme.tint(0.45))
                            .caret_color(rgb_to_hsla(theme.text))
                            .selection_color(rgb_to_hsla(theme.highlight).opacity(0.35))
                            .caret_blink_interval_500ms()
                            .w_full()
                            .whitespace_nowrap()
                            .pl(px(6.))
                            .pr(px(28.))
                            .py(px(4.)),
                    )
                    .children(clear),
            )
    }
}
