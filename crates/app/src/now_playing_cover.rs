//! The playing track's cover, under the filter pane: a click on it goes to
//! its album.

use std::path::PathBuf;

use gpui::{Context, Entity, IntoElement, Render, Window, div, img, prelude::*, px};

use crate::filter_pane::FilterPane;
use crate::player_bar::PlayerBar;
use crate::tooltip;

pub struct NowPlayingCover {
    player: Entity<PlayerBar>,
    filters: Entity<FilterPane>,
    /// The cover and album, as last drawn.
    shown: (Option<PathBuf>, String),
}

impl NowPlayingCover {
    pub fn new(
        player: Entity<PlayerBar>,
        filters: Entity<FilterPane>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The bar redraws as the position moves: only a new cover matters here.
        cx.observe(&player, |this, player, cx| {
            let shown = shown(&player, cx);
            if shown != this.shown {
                this.shown = shown;
                cx.notify();
            }
        })
        .detach();
        Self {
            shown: shown(&player, cx),
            player,
            filters,
        }
    }
}

fn shown(player: &Entity<PlayerBar>, cx: &gpui::App) -> (Option<PathBuf>, String) {
    let player = &player.read(cx).player;
    (player.cover().map(PathBuf::from), player.album().to_owned())
}

impl Render for NowPlayingCover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cover = self.shown.0.clone();
        // Square and as wide as the pane: an automatic height would be the
        // file's own, not the shown width's.
        div().px(px(6.)).pb(px(6.)).children(cover.map(|path| {
            div()
                .id("now-playing-cover")
                .relative()
                .w_full()
                .aspect_square()
                .cursor_pointer()
                .tooltip(tooltip::live(cx, |this: &Self| {
                    format!("Go to the album “{}”", this.shown.1).into()
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    let track = this.player.read(cx).player.current_track_id();
                    if let Some(track) = track {
                        this.filters
                            .update(cx, |filters, cx| filters.show_album(track, cx));
                    }
                }))
                .child(
                    img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(gpui::ObjectFit::Contain),
                )
        }))
    }
}
