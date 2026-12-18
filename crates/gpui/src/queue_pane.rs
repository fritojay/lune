//! The queue pane, as `QueuePane.qml`: what plays next, with its length,
//! and Clear.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, Entity, FontWeight, IntoElement, Render,
    UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};

use lune_ui::services::covers;
use lune_ui::services::session::{self, Change};
use lune_ui::state::queue::QueueList;

use crate::icons::icon;
use crate::player_bar::PlayerBar;
use crate::theme::Theme;
use crate::ui_thread::GpuiThread;

const ROW_HEIGHT: f32 = 38.;
const THUMBNAIL: f32 = 32.;

pub struct QueuePane {
    list: QueueList,
    player: Entity<PlayerBar>,
    /// The row playing, as last drawn.
    playing: Option<usize>,
    scroll: UniformListScrollHandle,
}

impl QueuePane {
    /// Follows the queue, the covers, and the row playing.
    pub fn new(player: Entity<PlayerBar>, cx: &mut Context<Self>) -> Self {
        covers::on_ready(GpuiThread::new(cx), |_: &mut Self, _| {});
        for change in [Change::Catalog, Change::Missing, Change::Queue] {
            session::on_change(GpuiThread::new(cx), change, |pane: &mut Self| {
                pane.list = QueueList::current();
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
            playing,
            scroll: UniformListScrollHandle::new(),
        }
    }

    fn rows(&self, range: Range<usize>, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|row| {
                let queued = self.list.get(row)?;
                let playing = self.playing == Some(row);
                let hover = theme.hover();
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
                    .when(queued.is_missing(), |t| t.text_color(theme.muted()))
                    .child(queued.title().to_owned());
                Some(
                    div()
                        .id(row)
                        .w_full()
                        .h(px(ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .gap_2()
                        .pr(px(12.))
                        .when(row % 2 == 1, |r| r.bg(theme.stripe()))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |pane, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                pane.play(row, cx);
                            }
                        }))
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
                                        .text_color(theme.muted())
                                        .text_size(crate::theme::scaled(0.92))
                                        .child(queued.artist().unwrap_or_default()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme.muted())
                                .child(queued.duration().unwrap_or_default()),
                        )
                        .into_any_element(),
                )
            })
            .collect()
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
        let summary = match count {
            0 => "Empty".to_owned(),
            1 => format!("1 track · {}", self.list.total_duration()),
            n => format!("{n} tracks · {}", self.list.total_duration()),
        };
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
                    .child(
                        div()
                            .text_color(theme.muted())
                            .text_size(crate::theme::scaled(0.92))
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .id("clear-queue")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child("Clear")
                    .on_click(cx.listener(|pane, _, _, cx| {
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
            .child(
                uniform_list(
                    "queue",
                    count,
                    cx.processor(move |pane, range: Range<usize>, _window, cx| {
                        pane.rows(range, &theme, cx)
                    }),
                )
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0(),
            )
    }
}
