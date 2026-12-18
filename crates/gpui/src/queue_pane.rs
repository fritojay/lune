//! The queue pane, as `QueuePane.qml`: what plays next, with its length,
//! and Clear.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, DragMoveEvent, Entity, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Point, Render, UniformListScrollHandle, Window, div, img, prelude::*,
    px, uniform_list,
};

use lune_ui::services::covers;
use lune_ui::services::session::{self, Change};
use lune_ui::state::queue::QueueList;
use lune_ui::state::track_selection::{Rows, TrackSelection};

use crate::filter_pane::FilterPane;
use crate::icons::icon;
use crate::menu::{ContextMenu, Entry};
use crate::player_bar::PlayerBar;
use crate::reorder::{self, DraggedRows};
use crate::scroll_bar::scroll_bar;
use crate::theme::Theme;
use crate::tooltip;
use crate::track_list::empty_hint;
use crate::track_menu::{self, on_player};
use crate::ui_thread::GpuiThread;

const ROW_HEIGHT: f32 = 38.;
const THUMBNAIL: f32 = 32.;

pub struct QueuePane {
    list: QueueList,
    player: Entity<PlayerBar>,
    filters: Entity<FilterPane>,
    selection: TrackSelection,
    menu: ContextMenu,
    /// The row a dragged row would land before.
    drop_row: Option<usize>,
    /// The row playing, as last drawn.
    playing: Option<usize>,
    scroll: UniformListScrollHandle,
}

impl QueuePane {
    /// Follows the queue, the covers, and the row playing.
    pub fn new(
        player: Entity<PlayerBar>,
        filters: Entity<FilterPane>,
        cx: &mut Context<Self>,
    ) -> Self {
        covers::on_ready(GpuiThread::new(cx), |_: &mut Self, _| {});
        for change in [Change::Catalog, Change::Missing, Change::Queue] {
            session::on_change(GpuiThread::new(cx), change, |pane: &mut Self| {
                pane.list = QueueList::current();
                // Rows move on every change.
                pane.selection.edit(Rows::clear);
            });
        }
        // The bar redraws as the position moves: only a new row matters here.
        cx.observe(&player, |pane, player, cx| {
            let playing = player.read(cx).player.queue_index();
            if playing != pane.playing {
                pane.playing = playing;
                cx.notify();
            }
        })
        .detach();
        let playing = player.read(cx).player.queue_index();
        Self {
            list: QueueList::current(),
            player,
            filters,
            selection: TrackSelection::default(),
            menu: ContextMenu::default(),
            drop_row: None,
            playing,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn rows(&self, range: Range<usize>, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|row| {
                let queued = self.list.get(row)?;
                let playing = self.playing == Some(row);
                let selected = self.selection.rows().contains(row);
                let drop_row = self.drop_row.filter(|_| cx.has_active_drag());
                let last_row = self.list.len().checked_sub(1);
                let hover = theme.hover();
                let muted = if selected {
                    theme.highlighted_text
                } else {
                    theme.muted()
                };
                let cover = queued
                    .art_id()
                    .and_then(|id| covers::covers().path(id))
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
                    div()
                        .id(row)
                        .when(queued.is_missing(), |r| {
                            r.tooltip(tooltip::text("File not found; skipped when playing"))
                        })
                        .relative()
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .gap_2()
                        .pr(px(12.))
                        .when(row % 2 == 1, |r| r.bg(theme.stripe()))
                        .when(!selected, |r| r.hover(move |s| s.bg(hover)))
                        .when(selected, |r| {
                            r.bg(theme.highlight).text_color(theme.highlighted_text)
                        })
                        .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                pane.play(row, cx);
                            } else {
                                let keys = event.modifiers();
                                pane.selection
                                    .edit(|rows| rows.click(row, keys.shift, keys.secondary()));
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |pane, event: &MouseDownEvent, window, cx| {
                                pane.selection.edit(|rows| rows.keep(row));
                                pane.open_menu(event.position, window, cx);
                            }),
                        )
                        .on_drag(
                            DraggedRows(self.selection.rows().dragged(row)),
                            reorder::preview,
                        )
                        .on_drag_move(cx.listener(
                            move |pane, event: &DragMoveEvent<DraggedRows>, _, cx| {
                                if let Some(to) =
                                    reorder::target(row, event.bounds, event.event.position)
                                    && pane.drop_row != Some(to)
                                {
                                    pane.drop_row = Some(to);
                                    cx.notify();
                                }
                            },
                        ))
                        .children(reorder::line(row, last_row, drop_row, theme))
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

    /// Opens the track menu for the selected rows at `at`, with Remove and
    /// Clear Queue, as `QueuePane.qml`.
    /// The first selected track, or -1 if there is none or it left the
    /// library, and when it was selected, for Ctrl+I.
    pub fn selected_track(&self, cx: &gpui::App) -> (i64, i64) {
        let first = self.selection.rows().rows().next();
        let id = first
            .and_then(|row| {
                let row = i32::try_from(row).ok()?;
                self.player
                    .read(cx)
                    .player
                    .track_id("queue".to_owned(), row)
            })
            .unwrap_or(-1);
        (id, self.selection.selected_at())
    }

    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.selection.rows().rows().collect();
        let mut entries = track_menu::entries("queue", &rows, &self.player, &self.filters, cx);
        let rows: Vec<i32> = rows
            .iter()
            .map(|&row| i32::try_from(row).unwrap_or(i32::MAX))
            .collect();
        entries.extend([
            Entry::Separator,
            Entry::item(
                "Remove",
                on_player(&self.player, move |player| {
                    player.remove_queue_rows(rows.clone());
                }),
            ),
            Entry::item(
                "Clear Queue",
                on_player(&self.player, |player| player.clear_queue()),
            ),
        ]);
        self.menu = ContextMenu::open(entries, at, |pane: &mut Self| &mut pane.menu, window, cx);
        cx.notify();
    }

    fn play(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = i32::try_from(row).unwrap_or(i32::MAX);
        self.player.update(cx, |bar, cx| {
            bar.player.play("queue".to_owned(), row);
            cx.notify();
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
                        if count == 0 {
                            return;
                        }
                        pane.player.update(cx, |bar, cx| {
                            bar.player.clear_queue();
                            cx.notify();
                        });
                    })),
            );
        div()
            .w(px(300.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme.border)
            .bg(theme.window)
            .child(header)
            .when(count == 0, |pane| {
                pane.child(empty_hint(
                    "The queue is empty.\nDouble-click a track to play it, or right-click to add it here.",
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
                    .child(scroll_bar("queue-bar", &self.scroll, &theme, window, cx))
                    .child(
                uniform_list(
                    "queue",
                    count,
                    cx.processor(move |pane, range: Range<usize>, _window, cx| {
                        pane.rows(range, &theme, cx)
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .on_drop(cx.listener(|pane, dragged: &DraggedRows, _, cx| {
                    if let Some(to) = pane.drop_row.take() {
                        let rows = dragged.0.iter().map(|&row| row_number(row)).collect();
                        pane.player.update(cx, |bar, cx| {
                            bar.player.move_queue_rows(rows, row_number(to));
                            cx.notify();
                        });
                    }
                })),
                    ),
            )
            .children(self.menu.render())
    }
}

fn row_number(row: usize) -> i32 {
    i32::try_from(row).unwrap_or(i32::MAX)
}
