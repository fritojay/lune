//! The filter pane, as `FilterPane.qml`: the values of the grouping shown
//! (artists, albums, and so on), which choose the main pane's tracks. It
//! holds the browser, which the grouping bar and the track pane use too.

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    Context, FontWeight, IntoElement, Render, UniformListScrollHandle, Window, div, prelude::*, px,
    uniform_list,
};

use lune_core::FilterValue;
use lune_ui::services::format;
use lune_ui::services::session::{self, Change};
use lune_ui::state::filters::{Browsed, Browser};

use crate::theme::Theme;
use crate::ui_thread::GpuiThread;

/// Every row the same, as `uniform_list` needs.
const ROW_HEIGHT: f32 = 28.;

/// The search was cleared other than from the field, which empties it.
pub struct SearchCleared;

impl gpui::EventEmitter<SearchCleared> for FilterPane {}

pub struct FilterPane {
    pub browser: Browser,
    scroll: UniformListScrollHandle,
}

impl FilterPane {
    /// Starts the search thread, and follows the library from now on.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut pane = Self {
            browser: Browser::default(),
            scroll: UniformListScrollHandle::new(),
        };
        pane.browser
            .start_search(GpuiThread::new(cx), Self::apply_search);
        session::on_change(GpuiThread::new(cx), Change::Catalog, |pane: &mut Self| {
            let first = pane.browser.loading();
            pane.rebuild(first);
            pane.browser.loaded();
        });
        session::on_change(GpuiThread::new(cx), Change::Played, |pane: &mut Self| {
            if pane.browser.played() {
                pane.rebuild(false);
            }
        });
        session::on_change(GpuiThread::new(cx), Change::Playlists, |pane: &mut Self| {
            if pane.browser.playlists_changed() {
                pane.rebuild(false);
            }
        });
        session::on_change(GpuiThread::new(cx), Change::Folders, |pane: &mut Self| {
            pane.browser.show_empty_pane();
        });
        pane
    }

    fn apply_search(&mut self, generation: u64, matches: HashSet<i64>) {
        if self.browser.apply_search(generation, matches) {
            self.rebuild(true);
        }
    }

    /// Shows a grouping bar tab, by its `Tab::id`.
    pub fn show_source(&mut self, source_id: &str, cx: &mut Context<Self>) {
        if self.browser.show_source(source_id) {
            self.rebuild(true);
            self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        }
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

    /// Shows the album of track `track_id`, clearing the search, as
    /// `Filters.showAlbum`.
    pub fn show_album(&mut self, track_id: i64, cx: &mut Context<Self>) {
        if self.browser.show_album(track_id) {
            self.rebuild(true);
            cx.emit(SearchCleared);
        }
        cx.notify();
    }

    /// A pick in the sort menu, as `Filters.setSort`.
    pub fn set_sort(&mut self, column: &str, descending: bool, cx: &mut Context<Self>) {
        if self.browser.set_sort(column, descending) {
            self.rebuild(true);
        }
        cx.notify();
    }

    /// A click on a column heading, by `SortColumn::name`.
    pub fn sort_by(&mut self, column: &str, cx: &mut Context<Self>) {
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

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.browser.select(row);
        cx.notify();
    }

    fn rows(
        &self,
        range: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let current = self.browser.current_row();
        range
            .filter_map(|row| {
                let filter = self.browser.get(row)?;
                let all = filter.value == FilterValue::All;
                let item = div()
                    .id(row)
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |pane, _, _, cx| pane.select(row, cx)));
                let (item, muted) = if row == current {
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
                            .child(format::filter_label(filter)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(muted)
                            .child(filter.tracks.to_string()),
                    )
                    .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for FilterPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        uniform_list(
            "filters",
            self.browser.len(),
            cx.processor(move |pane, range: Range<usize>, _window, cx| {
                pane.rows(range, &theme, cx)
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
    }
}
