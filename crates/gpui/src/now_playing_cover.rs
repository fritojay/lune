//! The playing track's cover, under the filter pane.

use std::path::PathBuf;

use gpui::{Context, Entity, IntoElement, Render, Window, div, img, prelude::*, px};

use crate::player_bar::PlayerBar;

pub struct NowPlayingCover {
    cover: Option<PathBuf>,
}

impl NowPlayingCover {
    pub fn new(player: Entity<PlayerBar>, cx: &mut Context<Self>) -> Self {
        // The bar redraws as the position moves: only a new cover matters here.
        cx.observe(&player, |this, player, cx| {
            let cover = player.read(cx).player.cover().map(PathBuf::from);
            if cover != this.cover {
                this.cover = cover;
                cx.notify();
            }
        })
        .detach();
        Self {
            cover: player.read(cx).player.cover().map(PathBuf::from),
        }
    }
}

impl Render for NowPlayingCover {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().p(px(6.)).children(self.cover.clone().map(|path| {
            img(path)
                .w_full()
                .h_auto()
                .object_fit(gpui::ObjectFit::Contain)
        }))
    }
}
