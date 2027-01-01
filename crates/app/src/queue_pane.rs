//! The queue pane: what plays next, with its length,
//! and Clear.

use std::ops::Range;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, Pixels, Point, Render, ScrollStrategy,
    UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};

use lune_core::SlotId;
use lune_ui::services::changes::Change;
use lune_ui::services::selection::TrackSource;
use lune_ui::state::properties::Selected;
use lune_ui::state::queue::QueueList;
use lune_ui::state::track_selection::Rows;

use crate::icons::icon;
use crate::lune::LuneEntity;
use crate::menu::{ContextMenu, Entry};
use crate::scroll_bar::scroll_bar;
use crate::theme::Theme;
use crate::tooltip;
use crate::track_list::empty_hint;
use crate::track_menu::{self, on_lune};
use crate::track_rows::{self, RowList, TrackRows};

const ROW_HEIGHT: f32 = 38.;
const THUMBNAIL: f32 = 32.;

pub struct QueuePane {
    list: QueueList,
    lune: LuneEntity,
    track_rows: TrackRows,
    menu: ContextMenu,
    scroll: UniformListScrollHandle,
    scrolled_to: Option<SlotId>,
}

impl QueuePane {
    /// Follows the queue, the covers, and the row playing.
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, |pane, change, cx| match change {
            Change::Catalog | Change::Missing | Change::Queue => {
                pane.list = queue_list(&pane.lune, cx);
                // Rows move on every change.
                pane.track_rows.selection.edit(Rows::clear);
                pane.scroll_to_new_current(cx);
                cx.notify();
            }
            Change::NowPlaying => {
                pane.scroll_to_new_current(cx);
                cx.notify();
            }
            Change::Covers => cx.notify(),
            _ => {}
        })
        .detach();
        let mut pane = Self {
            list: queue_list(&lune, cx),
            lune,
            track_rows: TrackRows::default(),
            menu: ContextMenu::default(),
            scroll: UniformListScrollHandle::new(),
            scrolled_to: None,
        };
        pane.scroll_to_new_current(cx);
        pane
    }

    fn scroll_to_new_current(&mut self, cx: &gpui::App) {
        let queue = self.lune.read(cx).player().queue();
        let current = queue.current_slot();
        if current == self.scrolled_to {
            return;
        }
        self.scrolled_to = current;
        if let Some(row) = queue.current_index() {
            self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        }
    }

    fn rows(&self, range: Range<usize>, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.lune.read(cx).player().queue_index();
        range
            .filter_map(|row| {
                let queued = self.list.get(row)?;
                let playing = current == Some(row);
                let selected = self.track_rows.is_selected(row);
                let last_row = self.list.len().checked_sub(1);
                let muted = if selected {
                    theme.highlighted_text
                } else {
                    theme.muted()
                };
                let cover = queued
                    .art_id()
                    .and_then(|id| self.lune.read(cx).services().covers.path(id))
                    .map(|path| img(path).size(px(THUMBNAIL)).into_any_element())
                    .unwrap_or_else(|| {
                        div()
                            .size(px(THUMBNAIL))
                            .bg(theme.tint(0.1))
                            .into_any_element()
                    });
                let title = div()
                    .truncate()
                    .when(playing, |t| t.font_weight(FontWeight::BOLD))
                    .when(queued.is_missing(), |t| t.text_color(muted))
                    .child(queued.title().to_owned());
                Some(
                    self.track_rows
                        .row(row, row % 2 == 1, true, last_row, theme, cx)
                        .when(queued.is_missing(), |r| {
                            r.tooltip(tooltip::text("File not found; skipped when playing"))
                        })
                        .h(px(ROW_HEIGHT))
                        .gap_2()
                        .pr(px(12.))
                        .child(div().w(px(24.)).flex().justify_center().children(
                            playing.then(|| icon("now-playing", px(14.), theme.accent())),
                        ))
                        .child(cover)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(title)
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(muted)
                                        .text_size(crate::theme::scaled(0.92))
                                        .child(queued.artist().unwrap_or_default()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(muted)
                                .child(queued.duration().unwrap_or_default()),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    pub fn selected(&self, cx: &gpui::App) -> Selected {
        track_menu::selected(
            TrackSource::Queue,
            &self.track_rows.selection,
            &self.lune,
            cx,
        )
    }
}

fn queue_list(lune: &LuneEntity, cx: &gpui::App) -> QueueList {
    let lune = lune.read(cx);
    let collection = lune.collection();
    QueueList::of(
        &lune.player().queue(),
        collection.catalog(),
        collection.missing(),
    )
}

impl RowList for QueuePane {
    const SOURCE: TrackSource = TrackSource::Queue;
    const TAKES: &'static [TrackSource] = &[TrackSource::View, TrackSource::Queue];

    fn track_rows(&mut self) -> &mut TrackRows {
        &mut self.track_rows
    }

    /// Opens the track menu for the selected rows at `at`, with Remove and
    /// Clear Queue.
    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.track_rows.selection.rows().rows().collect();
        let mut entries = track_menu::entries(TrackSource::Queue, &rows, &self.lune, cx);
        entries.extend([
            Entry::Separator,
            Entry::item(
                "Remove",
                on_lune(&self.lune, move |lune| {
                    lune.player_mut().remove_queue_rows(&rows);
                }),
            ),
            Entry::item(
                "Clear Queue",
                on_lune(&self.lune, |lune| lune.player_mut().clear_queue()),
            ),
        ]);
        self.menu = ContextMenu::open(entries, at, |pane: &mut Self| &mut pane.menu, window, cx);
        cx.notify();
    }

    fn play(&mut self, row: usize, cx: &mut Context<Self>) {
        self.lune
            .update(cx, |lune| lune.play(TrackSource::Queue, row));
    }

    fn drop_rows(
        &mut self,
        source: TrackSource,
        rows: &[usize],
        to: usize,
        cx: &mut Context<Self>,
    ) {
        self.lune.update(cx, |lune| match source {
            TrackSource::View => lune.insert_in_queue(source, rows, to),
            TrackSource::Queue => lune.player_mut().move_queue_rows(rows, to),
        });
    }
}

impl Render for QueuePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let count = self.list.len();
        let summary = (count > 0).then(|| match count {
            1 => format!("1 track · {}", self.list.total_duration()),
            n => format!("{n} tracks · {}", self.list.total_duration()),
        });
        let hover = theme.hover();
        let header = div()
            .flex()
            .items_center()
            .px(px(10.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .child(div().font_weight(FontWeight::BOLD).child("Queue"))
                    .children(summary.map(|summary| {
                        div()
                            .text_color(theme.muted())
                            .text_size(crate::theme::scaled(0.92))
                            .child(summary)
                    })),
            )
            .child(
                div()
                    .id("clear-queue")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .when(count > 0, |b| {
                        b.cursor_pointer().hover(move |s| s.bg(hover))
                    })
                    .when(count == 0, |b| b.text_color(theme.tint(0.4)))
                    .child("Clear")
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        if count > 0 {
                            pane.lune.update(cx, |lune| lune.player_mut().clear_queue());
                        }
                    })),
            );
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(count == 0, |pane| {
                pane.child(empty_hint(
                    "The queue is empty.\nDouble-click a track to play it, or drag it here to add it.",
                    &theme,
                ))
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Empty, it leaves the pane to the hint.
                    .when(count == 0, |list| list.flex_none().h_0())
                    .child(
                        uniform_list(
                            "queue",
                            count,
                            cx.processor(move |pane, range: Range<usize>, _window, cx| {
                                pane.rows(range, &theme, cx)
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .child(scroll_bar("queue-bar", &self.scroll, &theme, window, cx)),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.window)
            .child(header)
            .child(track_rows::drop_area(body, count, cx))
            .children(self.menu.render())
    }
}

#[cfg(test)]
#[path = "tests/queue_pane_test.rs"]
mod tests;
