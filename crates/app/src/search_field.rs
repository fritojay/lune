//! The search field above the filter pane: it
//! searches as you type, and Escape or its clear button empties it. The
//! button beside it shows example searches.

use gpui::{
    App, ColorExt, Context, Entity, EntityInputHandler, FocusHandle, Focusable, IntoElement,
    Render, Window, div, prelude::*, px, rgb_to_hsla,
};
use gpui_elements::editable_text::actions::Escape;
use gpui_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_input};
use lune_ui::services::changes::Change;

use crate::dialog::Dialog;
use crate::filter_pane::FilterPane;
use crate::icons::icon;
use crate::lune::LuneEntity;
use crate::theme::Theme;
use crate::tooltip;

const EXAMPLES: [(&str, &str); 11] = [
    ("Any text", "strokes last nite"),
    ("Title", "title:yesterday"),
    ("Artist", "artist:\"the strokes\""),
    ("Album artist", "album_artist:\"daft punk\""),
    ("Album", "album:\"abbey road\""),
    ("Genre", "genre:rock"),
    ("File type", "file_type:flac"),
    ("Year", "year:1994"),
    ("Years", "year:1990-1999"),
    ("Combined", "genre:rock year:2001-2006 strokes"),
    ("Spaces", "Put quotes around a value with spaces"),
];

fn show_examples(window: &mut Window, cx: &mut App) {
    let rows = EXAMPLES
        .map(|(what, example)| (what.into(), example.into()))
        .to_vec();
    Dialog::table("Search Examples", rows, window, cx);
}

pub struct SearchField {
    text: Entity<EditableTextState>,
    filters: Entity<FilterPane>,
    edited: bool,
}

impl SearchField {
    pub fn new(lune: LuneEntity, filters: Entity<FilterPane>, cx: &mut Context<Self>) -> Self {
        let saved = StringStorage::from(lune.read(cx).browser().search_text());
        let text = cx.new(|cx| EditableTextState::new(saved, cx));
        let searched = lune.clone();
        cx.subscribe(&text, move |field: &mut Self, text, _: &TextChanged, cx| {
            let search = text.read(cx).as_str().to_owned();
            searched.update(cx, |lune| lune.set_search(search));
            field.edited = true;
            cx.notify();
        })
        .detach();
        lune.on_change(cx, |field, change, cx| {
            if change == Change::SearchCleared {
                field.clear(cx);
            }
        })
        .detach();
        Self {
            text,
            filters,
            edited: false,
        }
    }

    /// gpui-ce 0.3.0 scrolls to the caret when it is moved, but not when
    /// typing moves it, and only once the new text is laid out.
    fn scroll_to_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| {
            let caret = text
                .selected_text_range(true, window, cx)
                .map(|selection| selection.range)
                .filter(|range| range.is_empty())
                .and_then(|range| text.text_for_range(0..range.start, &mut None, window, cx));
            if let Some(before) = caret {
                text.move_to(before.len(), cx);
            }
        });
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.update(cx, |text, cx| text.emplace("", cx));
    }
}

impl Focusable for SearchField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text.focus_handle(cx)
    }
}

impl Render for SearchField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.edited) {
            cx.on_next_frame(window, Self::scroll_to_caret);
        }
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
        let help = div()
            .id("search-help")
            .debug_selector(|| "search-help".into())
            .flex_none()
            .w(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .tooltip(tooltip::text("Search examples"))
            .child(icon("help", px(16.), theme.text))
            .on_click(|_, window, cx| show_examples(window, cx));
        div()
            .flex()
            .gap(px(4.))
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
                    .flex_1()
                    .min_w_0()
                    .rounded_sm()
                    .border_1()
                    .border_color(if focused {
                        theme.highlight
                    } else {
                        theme.border
                    })
                    .bg(theme.base)
                    .when(!empty, |field| field.pr(px(26.)))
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
                            .overflow_x_scroll()
                            .px(px(6.))
                            .py(px(4.)),
                    )
                    .children(clear),
            )
            .child(help)
    }
}

#[cfg(test)]
#[path = "tests/search_field_test.rs"]
mod tests;
