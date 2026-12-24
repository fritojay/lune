//! The filter pane: the values of the grouping shown
//! (artists, albums, and so on), or the playlists, which choose the main
//! pane's tracks.

use std::ops::Range;

use gpui::{
    Context, FontWeight, IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Render,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use lune_core::FilterValue;
use lune_ui::services::changes::Change;
use lune_ui::services::format;
use lune_ui::state::sources::Tab;

use crate::lune::LuneEntity;
use crate::menu::ContextMenu;
use crate::playlists;
use crate::scroll_bar::scroll_bar;
use crate::theme::Theme;

/// Every row the same, as `uniform_list` needs.
const ROW_HEIGHT: f32 = 28.;

gpui::actions!(lune, [SelectPrevious, SelectNext]);

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("up", SelectPrevious, Some("FilterList")),
        gpui::KeyBinding::new("down", SelectNext, Some("FilterList")),
    ]);
}

pub struct FilterPane {
    lune: LuneEntity,
    /// The list's, which a click on a row or Escape in the search gives it.
    pub focus: gpui::FocusHandle,
    /// Whether the library has loaded.
    loaded: bool,
    menu: ContextMenu,
    scroll: UniformListScrollHandle,
}

impl FilterPane {
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, |pane, change, cx| match change {
            Change::Catalog => {
                let browser = pane.lune.read(cx).browser();
                if !pane.loaded
                    && let Some(row) = browser.current_row()
                {
                    pane.scroll
                        .scroll_to_item(row, gpui::ScrollStrategy::Center);
                }
                pane.loaded = true;
                cx.notify();
            }
            Change::Browse | Change::Playlists => cx.notify(),
            _ => {}
        })
        .detach();
        Self {
            lune,
            focus: cx.focus_handle(),
            loaded: false,
            menu: ContextMenu::default(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Shows a grouping bar tab, from its first row.
    pub fn show_source(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.lune.update(cx, |lune| lune.show_source(tab));
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    }

    fn open_menu(
        &mut self,
        row: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = playlists::menu(row, &self.lune, cx);
        if !entries.is_empty() {
            self.menu =
                ContextMenu::open(entries, at, |pane: &mut Self| &mut pane.menu, window, cx);
            cx.notify();
        }
    }

    /// Up or Down: the entry before or after the current one.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(row) = self.lune.read(cx).browser().next_row(forward) {
            self.lune.update(cx, |lune| lune.select(row));
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Center);
        }
    }

    fn rows(
        &self,
        range: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let browser = self.lune.read(cx).browser();
        let playlists = browser.shows_playlists();
        let current = browser.current_row();
        let labels: Vec<_> = range
            .filter_map(|row| {
                Some(if playlists {
                    let playlist = browser.playlists().get(row)?;
                    let tracks = playlist.track_ids.len();
                    (row, playlist.name.clone(), tracks, false)
                } else {
                    let filter = browser.get(row)?;
                    let all = filter.value == FilterValue::All;
                    (row, format::filter_label(filter), filter.tracks, all)
                })
            })
            .collect();
        labels
            .into_iter()
            .map(|(row, label, count, all)| {
                let item = div()
                    .id(row)
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        pane.lune.update(cx, |lune| lune.select(row));
                    }))
                    .when(playlists, |item| {
                        item.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |pane, event: &MouseDownEvent, window, cx| {
                                pane.open_menu(row, event.position, window, cx);
                            }),
                        )
                    });
                let (item, muted) = if current == Some(row) {
                    (
                        item.bg(theme.highlight).text_color(theme.highlighted_text),
                        theme.highlighted_text,
                    )
                } else {
                    let hover = theme.hover();
                    (item.hover(move |s| s.bg(hover)), theme.muted())
                };
                item.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(all, |label| label.font_weight(FontWeight::BOLD))
                        .child(label),
                )
                .child(div().flex_none().text_color(muted).child(count.to_string()))
                .into_any_element()
            })
            .collect()
    }
}

impl Render for FilterPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let lune = self.lune.read(cx);
        let rows = lune.browser().len();
        let loaded = lune.collection().playlists_loaded();
        let new_playlist = lune.browser().shows_playlists().then(|| {
            let hover = theme.hover();
            div().px(px(6.)).pb(px(6.)).child(
                div()
                    .id("new-playlist")
                    .py(px(5.))
                    .flex()
                    .justify_center()
                    .rounded_sm()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.base)
                    .when(loaded, |b| b.cursor_pointer().hover(move |s| s.bg(hover)))
                    .when(!loaded, |b| b.text_color(theme.tint(0.4)))
                    .child("New Playlist…")
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if loaded {
                            playlists::create(&pane.lune, Vec::new(), true, window, cx);
                        }
                    })),
            )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("FilterList")
            .on_action(cx.listener(|pane, _: &SelectPrevious, _, cx| pane.step(false, cx)))
            .on_action(cx.listener(|pane, _: &SelectNext, _, cx| pane.step(true, cx)))
            .children(new_playlist)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "filters",
                            rows,
                            cx.processor(move |pane, range: Range<usize>, _window, cx| {
                                pane.rows(range, &theme, cx)
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .child(scroll_bar("filters-bar", &self.scroll, &theme, window, cx)),
            )
            .children(self.menu.render())
    }
}
