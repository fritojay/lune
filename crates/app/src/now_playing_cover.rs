//! The playing track's cover, under the filter pane: a click on it goes to
//! its album.

use std::path::PathBuf;

use gpui::{Context, IntoElement, Render, Window, div, img, prelude::*, px};

use lune_ui::services::changes::Change;

use crate::lune::LuneEntity;
use crate::tooltip;

pub struct NowPlayingCover {
    lune: LuneEntity,
    /// The cover and album, as last drawn.
    shown: (Option<PathBuf>, String),
}

impl NowPlayingCover {
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, |this, change, cx| {
            if change != Change::Playback {
                return;
            }
            let shown = shown(&this.lune, cx);
            if shown != this.shown {
                this.shown = shown;
                cx.notify();
            }
        })
        .detach();
        Self {
            shown: shown(&lune, cx),
            lune,
        }
    }
}

fn shown(lune: &LuneEntity, cx: &gpui::App) -> (Option<PathBuf>, String) {
    let player = lune.read(cx).player();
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
                .tooltip(tooltip::live(cx, |this: &Self, _| {
                    format!("Go to the album “{}”", this.shown.1).into()
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    let track = this.lune.read(cx).player().current_track_id();
                    if let Some(track) = track {
                        this.lune.update(cx, |lune| lune.show_album(track));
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
