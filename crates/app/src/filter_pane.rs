//! The filter pane: the values of the grouping shown
//! (artists, albums, and so on), which choose the main pane's tracks. It
//! holds the browser, which the grouping bar and the track pane use too.

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    Context, FontWeight, IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Render,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};

use lune_core::{FilterValue, ListId, SortColumn};
use lune_ui::services::format;
use lune_ui::services::session::Change;
use lune_ui::state::filters::{Browsed, Browser};
use lune_ui::state::playlists::Playlists;
use lune_ui::state::sources::Tab;

use crate::menu::ContextMenu;
use crate::playlists;
use crate::scroll_bar::scroll_bar;
use crate::theme::Theme;
use crate::ui_thread::{GpuiThread, on_change};

/// Every row the same, as `uniform_list` needs.
const ROW_HEIGHT: f32 = 28.;

/// The search was cleared other than from the field, which empties it.
pub struct SearchCleared;

impl gpui::EventEmitter<SearchCleared> for FilterPane {}

gpui::actions!(lune, [SelectPrevious, SelectNext]);

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        gpui::KeyBinding::new("up", SelectPrevious, Some("FilterList")),
        gpui::KeyBinding::new("down", SelectNext, Some("FilterList")),
    ]);
}

pub struct FilterPane {
    pub browser: Browser,
    /// The list's, which a click on a row or Escape in the search gives it.
    pub focus: gpui::FocusHandle,
    /// Listed in place of the browser's rows on the Playlists tab.
    playlists: Playlists,
    menu: ContextMenu,
    scroll: UniformListScrollHandle,
}

impl FilterPane {
    /// Starts the search thread, and follows the library from now on.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut pane = Self {
            browser: Browser::default(),
            focus: cx.focus_handle(),
            playlists: Playlists::default(),
            menu: ContextMenu::default(),
            scroll: UniformListScrollHandle::new(),
        };
        pane.playlists.set(Playlists::current());
        pane.browser
            .start_search(GpuiThread::new(cx), Self::apply_search);
        on_change(Change::Catalog, cx, |pane: &mut Self, _| {
            let first = pane.browser.loading();
            pane.rebuild(first);
            pane.browser.loaded();
            if first && let Some(row) = pane.current_row() {
                pane.scroll
                    .scroll_to_item(row, gpui::ScrollStrategy::Center);
            }
        })
        .detach();
        on_change(Change::Played, cx, |pane: &mut Self, _| {
            if pane.browser.played() {
                pane.rebuild(false);
            }
        })
        .detach();
        on_change(Change::Browse, cx, |pane: &mut Self, _| {
            pane.playlists.show_current();
        })
        .detach();
        on_change(Change::Playlists, cx, |pane: &mut Self, _| {
            pane.playlists.set(Playlists::current());
            if pane.browser.playlists_changed() {
                pane.rebuild(false);
            }
        })
        .detach();
        on_change(Change::Folders, cx, |pane: &mut Self, _| {
            pane.browser.show_empty_pane();
        })
        .detach();
        pane
    }

    fn apply_search(&mut self, generation: u64, matches: HashSet<i64>) {
        if self.browser.apply_search(generation, matches) {
            self.rebuild(true);
        }
    }

    pub fn show_source(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.browser.show_source(tab);
        self.rebuild(true);
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    /// The search field's text. A blank one is applied here at once; the
    /// rest comes back from the search thread.
    pub fn set_search(&mut self, text: String, cx: &mut Context<Self>) {
        if self.browser.set_search(text) {
            self.rebuild(true);
        }
        cx.notify();
    }

    pub fn show_playlist(&mut self, id: ListId, cx: &mut Context<Self>) {
        self.browser.show_playlist(id);
        self.rebuild(true);
        self.playlists.show_current();
        cx.notify();
    }

    fn len(&self) -> usize {
        if self.browser.shows_playlists() {
            self.playlists.len()
        } else {
            self.browser.len()
        }
    }

    fn current_row(&self) -> Option<usize> {
        if self.browser.shows_playlists() {
            self.playlists.current_row()
        } else {
            Some(self.browser.current_row())
        }
    }

    fn open_menu(
        &mut self,
        row: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = playlists::menu(row, &self.playlists);
        if !entries.is_empty() {
            self.menu =
                ContextMenu::open(entries, at, |pane: &mut Self| &mut pane.menu, window, cx);
            cx.notify();
        }
    }

    /// Shows the album of track `track_id`, clearing the search, as
    /// `Filters.showAlbum`.
    pub fn show_album(&mut self, track_id: i64, cx: &mut Context<Self>) {
        if self.browser.show_album(track_id) {
            self.rebuild(true);
            cx.emit(SearchCleared);
        }
        cx.notify();
    }

    /// A pick in the sort menu: `column` is `None` for album order.
    pub fn set_sort(
        &mut self,
        column: Option<SortColumn>,
        descending: bool,
        cx: &mut Context<Self>,
    ) {
        if self.browser.set_sort(column, descending) {
            self.rebuild(true);
        }
        cx.notify();
    }

    pub fn sort_by(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        self.browser.sort_by(column);
        cx.notify();
    }

    /// Rebuilds the pane, keeping the selection if it still has tracks
    /// (otherwise "All"), and then the view.
    fn rebuild(&mut self, reset: bool) {
        let Some(Browsed {
            rows,
            selected_row,
            view,
        }) = self.browser.rebuild()
        else {
            return;
        };
        self.browser.show_rows(rows, selected_row);
        self.browser.show_view(view, reset);
    }

    /// Up or Down: the entry before or after the current one.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let current = self.current_row();
        let row = match (current, forward) {
            (None, _) => 0,
            (Some(row), true) => (row + 1).min(self.len().saturating_sub(1)),
            (Some(row), false) => row.saturating_sub(1),
        };
        if self.len() > 0 && Some(row) != current {
            self.select(row, cx);
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Center);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.browser.shows_playlists() {
            if let Some(id) = self.playlists.select(row) {
                self.show_playlist(id, cx);
            }
        } else {
            self.browser.select(row);
        }
        cx.notify();
    }

    fn rows(
        &self,
        range: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let playlists = self.browser.shows_playlists();
        let current = self.current_row();
        range
            .filter_map(|row| {
                let (label, count, all) = if playlists {
                    let playlist = self.playlists.get(row)?;
                    (playlist.name.clone(), playlist.track_ids.len(), false)
                } else {
                    let filter = self.browser.get(row)?;
                    let all = filter.value == FilterValue::All;
                    (format::filter_label(filter), filter.tracks, all)
                };
                let item = div()
                    .id(row)
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |pane, _, _, cx| pane.select(row, cx)))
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
                Some(
                    item.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(all, |label| label.font_weight(FontWeight::BOLD))
                            .child(label),
                    )
                    .child(div().flex_none().text_color(muted).child(count.to_string()))
                    .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for FilterPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let new_playlist = self.browser.shows_playlists().then(|| {
            let loaded = self.playlists.loaded();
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
                    .on_click(cx.listener(move |_, _, window, cx| {
                        if loaded {
                            playlists::create(Vec::new(), Some(cx.entity()), window, cx);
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
                            self.len(),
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
