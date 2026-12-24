//! The main pane's albums as a grid of tiles: a click on a tile opens its tracks
//! in a panel under its row, and the play button on its cover plays it.

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, ListOffset, MouseButton,
    MouseDownEvent, div, img, prelude::*, px,
};

use lune_ui::services::covers;
use lune_ui::services::session;
use lune_ui::state::albums::Album;

use super::TrackList;
use crate::icons::icon;
use crate::layout::on_layout;
use crate::theme::{ALBUM_PADDING, COVER_SIZE, ROW_HEIGHT, Theme};
use crate::tooltip;
use crate::track_rows::RowList;

const TILE_WIDTH: f32 = COVER_SIZE + 2. * ALBUM_PADDING;
const TILE_HEIGHT: f32 = COVER_SIZE + 2. * ALBUM_PADDING + 2. * ROW_HEIGHT;

impl TrackList {
    /// How many tiles fit across the pane.
    pub(super) fn grid_columns(&self) -> usize {
        ((f32::from(self.grid_width.get()) / TILE_WIDTH).floor() as usize).max(1)
    }

    /// The width the open album's track cells have.
    pub(super) fn panel_cells_width(&self) -> f32 {
        let panel = f32::from(self.grid_width.get()) - 2. * ALBUM_PADDING;
        panel
            - super::tracks_left(false)
            - super::tracks_right(false)
            - 2. * crate::theme::CELL_INSET
    }

    /// Lays the grid out again from the view and the width; `reset` closes
    /// the open album and goes back to the top.
    pub(super) fn reload_grid(&mut self, reset: bool) {
        let (top, columns) = (self.grid_rows.logical_scroll_top(), self.grid.columns());
        self.grid = self.grid.reloaded(
            session::catalog(),
            session::view(),
            self.grid_columns(),
            self.grid_shown,
            reset,
        );
        self.follow_open_album();
        let top = (!reset).then(|| ListOffset {
            item_ix: self.grid.relaid_row(top.item_ix, columns),
            offset_in_item: px(0.),
        });
        super::replace_rows(
            &self.grid_rows,
            self.grid.row_count(),
            Some(px(TILE_HEIGHT)),
            top,
        );
    }

    /// The album to open in the next run.
    pub fn album_to_save(&self) -> Option<i64> {
        self.grid.open_album_id().or(self.saved_album)
    }

    /// Opens the album the last run left open. The view can reset more than
    /// once as the library and then the saved search's matches load, so it
    /// opens again after each, until the user goes elsewhere.
    pub(super) fn restore_album(&mut self, cx: &Context<Self>) {
        self.saved_album = self
            .saved_album
            .filter(|_| self.filters.read(cx).browser.as_saved());
        let Some(rows) = self.saved_album.and_then(|id| self.grid.toggle_album(id)) else {
            return;
        };
        self.follow_open_album();
        self.grid_rows_changed(&rows);
        if let Some(&row) = rows.first() {
            self.grid_rows.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
    }

    /// Loads the open album's tracks for its panel.
    fn follow_open_album(&mut self) {
        self.open_album.set_shown(true, self.grid.open_album_id());
        self.open_album = self
            .open_album
            .reloaded(session::catalog(), session::view());
    }

    /// Redraws grid rows `rows` at their new heights.
    pub(super) fn grid_rows_changed(&mut self, rows: &[usize]) {
        for &row in rows {
            self.grid_rows.splice(row..row + 1, 1);
        }
    }

    fn toggle_album(&mut self, album_id: i64, row: usize, cx: &mut Context<Self>) {
        self.saved_album = None;
        self.track_rows
            .selection
            .edit(lune_ui::state::track_selection::Rows::clear);
        if let Some(rows) = self.grid.toggle_album(album_id) {
            self.follow_open_album();
            self.grid_rows_changed(&rows);
            if self.grid.open_album_id().is_some() {
                self.reveal.set(Some(row));
            }
        }
        cx.notify();
    }

    /// Scrolls a just opened album's row into view, from its top if it is
    /// taller than the pane.
    pub(super) fn reveal_opened(&self) -> impl IntoElement + use<> {
        let (rows, reveal) = (self.grid_rows.clone(), self.reveal.clone());
        on_layout(move |_, window| {
            let Some(row) = reveal.take().and_then(|row| rows.bounds_for_item(row)) else {
                return;
            };
            let pane = rows.viewport_bounds();
            let below = (row.bottom() - pane.bottom()).max(px(0.));
            rows.scroll_by(below.min(row.top() - pane.top()));
            window.on_next_frame(|window, _| window.refresh());
        })
    }

    fn close_album(&mut self, cx: &mut Context<Self>) {
        self.saved_album = None;
        self.track_rows
            .selection
            .edit(lune_ui::state::track_selection::Rows::clear);
        if let Some(rows) = self.grid.close_album() {
            self.follow_open_album();
            self.grid_rows_changed(&rows);
        }
        cx.notify();
    }

    pub(super) fn render_grid_row(
        &self,
        row: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tiles) = self.grid.row(row) else {
            return div().into_any_element();
        };
        let cell_width = (f32::from(self.grid_width.get()) / self.grid.columns() as f32).floor();
        let cells = tiles
            .albums
            .iter()
            .enumerate()
            .map(|(i, album)| {
                self.tile(
                    album,
                    row,
                    tiles.open_tile == Some(i),
                    cell_width,
                    theme,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let panel = tiles.open_tile.map(|_| {
            let hover = theme.hover();
            div()
                .px(px(ALBUM_PADDING))
                .pt(px(ALBUM_PADDING / 2.))
                .pb(px(ALBUM_PADDING / 2.))
                .child(
                    div()
                        .relative()
                        .rounded(px(6.))
                        .bg(theme.tint(0.04))
                        .border_1()
                        .border_color(theme.tint(0.12))
                        .children(
                            (0..self.open_album.len()).map(|r| self.album_row(r, true, theme, cx)),
                        )
                        .child(
                            div()
                                .id("close-album")
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .size(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .tooltip(tooltip::text("Close the album"))
                                .child(icon("clear", px(14.), theme.text))
                                .on_click(cx.listener(|list, _, _, cx| list.close_album(cx))),
                        ),
                )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().flex().children(cells))
            .children(panel)
            .into_any_element()
    }

    /// One album: its cover, title, and album artist.
    fn tile(
        &self,
        album: &Album<'_>,
        row: usize,
        open: bool,
        width: f32,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let album_id = album.album_id();
        let first = album.first_index();
        let tracks = album.album_track_count();
        let hover = theme.hover();
        let play_hover = (theme.accent(), theme.base);
        let cover = album
            .cover()
            .and_then(|id| covers::covers().path(id))
            .map(|path| img(path).size_full().into_any_element())
            .unwrap_or_else(|| div().size_full().bg(theme.tint(0.08)).into_any_element());
        let playing_badge = album.playing_index().is_some().then(|| {
            div()
                .absolute()
                .right(px(6.))
                .bottom(px(6.))
                .size(px(24.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.base)
                .child(icon("now-playing", px(14.), theme.accent()))
        });
        // A click opens the album, so playing has its own button rather
        // than a double-click, which would open and close it.
        let play = div()
            .id(("play-album", album_id as u64))
            .absolute()
            .left(px(8.))
            .bottom(px(8.))
            .size(px(32.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.base)
            .invisible()
            .group_hover("tile", |s| s.visible())
            .hover(move |s| s.bg(play_hover.0))
            .child(icon("play", px(18.), theme.text))
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.play(first, cx);
            }));
        div()
            .w(px(width))
            .h(px(TILE_HEIGHT))
            .flex()
            .justify_center()
            .pt(px(ALBUM_PADDING / 2.))
            .child(
                div()
                    .id(("tile", album_id as u64))
                    .group("tile")
                    .w(px(COVER_SIZE + ALBUM_PADDING))
                    .h(px(TILE_HEIGHT - ALBUM_PADDING))
                    .p(px(ALBUM_PADDING / 2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(open, |t| t.bg(theme.tint(0.12)))
                    .when(!open, |t| t.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |list, _: &ClickEvent, _, cx| {
                        list.toggle_album(album_id, row, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |list, event: &MouseDownEvent, window, cx| {
                            list.track_rows
                                .selection
                                .edit(|rows| rows.select_range(first, tracks));
                            list.open_menu(event.position, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .size(px(COVER_SIZE))
                            .child(cover)
                            .children(playing_badge)
                            .child(play),
                    )
                    .child(
                        div()
                            .pt(px(6.))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(album.title()),
                    )
                    .child(
                        div()
                            .text_color(theme.muted())
                            .truncate()
                            .child(album.artist()),
                    ),
            )
            .into_any_element()
    }
}
