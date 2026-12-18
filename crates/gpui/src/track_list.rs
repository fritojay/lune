//! The main pane, as `TrackPane.qml` in its list mode: the source's title
//! and counts, the column headings, and the view's albums, each with its
//! cover beside its tracks.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, Entity, FontWeight, IntoElement,
    ListAlignment, ListState, MouseButton, MouseDownEvent, Pixels, Point, Render, Window, canvas,
    div, img, list, prelude::*, px,
};

use lune_core::SortColumn;
use lune_ui::services::covers;
use lune_ui::services::session::{self, Change};
use lune_ui::state::albums::{Album, AlbumList};
use lune_ui::state::columns::{COLUMNS, SPACING};
use lune_ui::state::playlists::Playlists;
use lune_ui::state::track_selection::{Rows, TrackSelection};
use lune_ui::state::window_layout::column_widths;

use crate::filter_pane::FilterPane;
use crate::icons::icon;
use crate::menu::{ContextMenu, Entry};
use crate::player_bar::{PlayerBar, tool_button};
use crate::reorder::{self, DraggedRows};
use crate::theme::{ALBUM_PADDING, CELL_INSET, COVER_SIZE, ROW_HEIGHT, Theme, scaled};
use crate::track_menu;
use crate::ui_thread::GpuiThread;

pub struct TrackList {
    albums: AlbumList,
    /// The width the headings' cells had at the last frame, which the
    /// columns are fitted to, as `rowWidth` in `TrackPane.qml`.
    cells_width: Rc<Cell<f32>>,
    rows: ListState,
    filters: Entity<FilterPane>,
    player: Entity<PlayerBar>,
    /// By the view's track index.
    pub selection: TrackSelection,
    menu: ContextMenu,
    /// The track a dragged track would land before, in a playlist.
    drop_row: Option<usize>,
}

impl TrackList {
    /// Each shown column's width, as `WindowLayout.columnWidths`: hideable
    /// columns shrink, then drop out (0 wide) when the pane is narrow.
    fn widths(&self) -> Vec<(SortColumn, f32)> {
        let widths = column_widths(
            f64::from(self.cells_width.get()),
            &session::hidden_columns(),
        );
        self.albums
            .shown_columns()
            .iter()
            .zip(widths)
            .filter(|(_, width)| *width > 0.)
            .map(|(&column, width)| (column, width as f32))
            .collect()
    }

    /// Follows the view, the playing track, the columns and the covers.
    pub fn new(
        filters: Entity<FilterPane>,
        player: Entity<PlayerBar>,
        cx: &mut Context<Self>,
    ) -> Self {
        let albums = AlbumList::default().reloaded();
        let rows = ListState::new(albums.len(), ListAlignment::Top, px(400.));
        // A finished cover only needs a redraw, which every call makes.
        covers::on_ready(GpuiThread::new(cx), |_: &mut Self, _| {});
        session::on_change(GpuiThread::new(cx), Change::View, |list: &mut Self| {
            list.refresh(true);
        });
        session::on_change(
            GpuiThread::new(cx),
            Change::ViewRefreshed,
            |list: &mut Self| {
                list.refresh(false);
            },
        );
        session::on_change(
            GpuiThread::new(cx),
            Change::NowPlaying,
            |list: &mut Self| {
                list.albums.now_playing();
            },
        );
        session::on_change(GpuiThread::new(cx), Change::Columns, |list: &mut Self| {
            list.albums.columns_changed();
            list.rows.remeasure();
        });
        // The title, counts, and sort come from the filter pane.
        cx.observe(&filters, |_, _, cx| cx.notify()).detach();
        Self {
            albums,
            cells_width: Rc::new(Cell::new(0.)),
            rows,
            filters,
            player,
            selection: TrackSelection::default(),
            menu: ContextMenu::default(),
            drop_row: None,
        }
    }

    /// `reset` is false when the list should keep its place.
    fn refresh(&mut self, reset: bool) {
        let old = self.albums.len();
        self.albums = self.albums.reloaded();
        self.selection.edit(Rows::clear);
        if reset {
            self.rows.reset(self.albums.len());
        } else {
            self.rows.splice(0..old, self.albums.len());
        }
    }

    fn play(&mut self, index: usize, cx: &mut Context<Self>) {
        let row = i32::try_from(index).unwrap_or(i32::MAX);
        self.player.update(cx, |bar, cx| {
            bar.player.play("view".to_owned(), row);
            cx.notify();
        });
    }

    /// Opens the track menu for the selected rows at `at`, with the
    /// playlist's own items when a playlist shows.
    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.selection.rows().rows().collect();
        let mut entries = track_menu::entries("view", &rows, &self.player, &self.filters, cx);
        let browser = &self.filters.read(cx).browser;
        if browser.source_kind() == "playlists" {
            let reorderable = browser.reorderable();
            let last = i32::try_from(browser.track_count()).unwrap_or(i32::MAX);
            let rows: Vec<i32> = rows
                .iter()
                .map(|&row| i32::try_from(row).unwrap_or(i32::MAX))
                .collect();
            let (top, bottom) = (rows.clone(), rows.clone());
            entries.extend([
                Entry::Separator,
                Entry::item("Remove from Playlist", move |_, _| {
                    Playlists::default().remove_tracks(rows.clone());
                }),
                Entry::item("Move to Top", move |_, _| {
                    Playlists::default().move_tracks(top.clone(), 0);
                })
                .disabled(!reorderable),
                Entry::item("Move to Bottom", move |_, _| {
                    Playlists::default().move_tracks(bottom.clone(), last);
                })
                .disabled(!reorderable),
            ]);
        }
        self.menu = ContextMenu::open(entries, at, |list: &mut Self| &mut list.menu, window, cx);
        cx.notify();
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let browser = &self.filters.read(cx).browser;
        let counts = if browser.flat() {
            plural(browser.track_count(), "track")
        } else {
            format!(
                "{}, {}",
                plural(self.albums.album_count(), "album"),
                plural(browser.track_count(), "track")
            )
        };
        div()
            .flex()
            .items_start()
            .px(px(10.))
            .pt(px(10.))
            .pb(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(scaled(1.6))
                            .font_weight(FontWeight::BOLD)
                            .truncate()
                            .child(browser.title().to_owned()),
                    )
                    .child(div().pt_1().text_color(theme.muted()).child(counts)),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(tool_button("list", "list", theme.text, theme).bg(theme.hover()))
                    .child(
                        tool_button("grid", "grid", theme.text, theme)
                            .opacity(0.5)
                            .cursor_default(),
                    ),
            )
    }

    fn headings(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let flat = self.filters.read(cx).browser.flat();
        let headings = self.filters.read(cx).browser.shown_sort().1.clone();
        let cells = self.widths().into_iter().map(|(column, width)| {
            let name = column.name();
            let (text, active) = headings
                .iter()
                .find(|(n, _, _)| *n == name)
                .map(|(_, text, active)| (text.clone(), *active))
                .unwrap_or_default();
            let text = if column == SortColumn::TrackNumber && !active {
                "#".to_owned()
            } else {
                text
            };
            cell(column, width)
                .id(name)
                .cursor_pointer()
                .text_color(if active { theme.text } else { theme.muted() })
                .child(text)
                .on_click(cx.listener(move |list, _, _, cx| {
                    list.filters
                        .update(cx, |filters, cx| filters.sort_by(name, cx));
                }))
        });
        div()
            .flex()
            .gap(px(SPACING as f32))
            .h(px(ROW_HEIGHT))
            .items_center()
            .pl(px(tracks_left(flat) + CELL_INSET))
            .pr(px(tracks_right(flat) + CELL_INSET))
            .border_b_1()
            .border_color(theme.border)
            .text_size(scaled(0.92))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(SPACING as f32))
                    .children(cells)
                    .child(measure(self.cells_width.clone())),
            )
    }

    fn render_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::of(window);
        let flat = self.filters.read(cx).browser.flat();
        let Some(album) = self.albums.get(row) else {
            return div().into_any_element();
        };
        let first = album.first_index();
        let playing = album.playing_index();
        let columns = album.track_columns();
        let widths = self.widths();
        let count = album.track_count();
        let browser = &self.filters.read(cx).browser;
        let reorderable = browser.reorderable();
        let last_row = browser.track_count().checked_sub(1);
        let drop_row = self.drop_row.filter(|_| cx.has_active_drag());
        let tracks = (0..count).map(|i| {
            let index = first + i;
            let now = playing == Some(i);
            let selected = self.selection.rows().contains(index);
            let hover = theme.hover();
            let line = div()
                .id(index)
                .relative()
                .w_full()
                .h(px(ROW_HEIGHT))
                .flex()
                .items_center()
                .gap(px(SPACING as f32))
                .px(px(CELL_INSET))
                .when(i % 2 == 1, |line| line.bg(theme.stripe()))
                .when(!selected, |line| line.hover(move |s| s.bg(hover)))
                .when(now, |line| line.text_color(theme.accent()))
                .when(selected, |line| {
                    line.bg(theme.highlight).text_color(theme.highlighted_text)
                })
                .on_click(cx.listener(move |list, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        list.play(index, cx);
                    } else {
                        let keys = event.modifiers();
                        list.selection
                            .edit(|rows| rows.click(index, keys.shift, keys.secondary()));
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |list, event: &MouseDownEvent, window, cx| {
                        list.selection.edit(|rows| rows.keep(index));
                        list.open_menu(event.position, window, cx);
                    }),
                )
                .when(reorderable, |line| {
                    line.on_drag(
                        DraggedRows(self.selection.rows().dragged(index)),
                        reorder::preview,
                    )
                    .on_drag_move(cx.listener(
                        move |list, event: &DragMoveEvent<DraggedRows>, _, cx| {
                            if let Some(to) =
                                reorder::target(index, event.bounds, event.event.position)
                                && list.drop_row != Some(to)
                            {
                                list.drop_row = Some(to);
                                cx.notify();
                            }
                        },
                    ))
                })
                .children(reorder::line(index, last_row, drop_row, &theme));
            line.children(widths.iter().map(|&(column, width)| {
                let text = columns
                    .iter()
                    .find(|(c, _)| *c == column)
                    .and_then(|(_, texts)| texts.get(i).cloned())
                    .unwrap_or_default();
                let def = COLUMNS.iter().find(|c| c.column == column);
                let cell = cell(column, width);
                if now && def.is_some_and(|d| d.marks_playing) {
                    cell.child(icon("now-playing", px(14.), theme.accent()))
                } else if def.is_some_and(|d| d.primary) || now || selected {
                    cell.child(text)
                } else {
                    cell.text_color(theme.muted()).child(text)
                }
            }))
        });
        let tracks = div().flex().flex_col().children(tracks);
        if flat {
            return div().w_full().child(tracks).into_any_element();
        }
        let header = album.is_header().then(|| album_header(&album, &theme));
        let album_tracks = album.album_track_count();
        // The cover and header stand for the whole album, as in
        // `AlbumDelegate.qml`. Only an album's first row has them, so its
        // tracks start at `first`.
        let whole_album = |id: &'static str, element: Div| {
            element
                .id((id, row))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |list, event: &MouseDownEvent, window, cx| {
                        list.selection
                            .edit(|rows| rows.select_range(first, album_tracks));
                        list.open_menu(event.position, window, cx);
                    }),
                )
                .on_click(cx.listener(move |list, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2 {
                        list.play(first, cx);
                    }
                }))
        };
        let header = header.map(|header| whole_album("album-header", div().child(header)));
        let cover = album
            .is_header()
            .then(|| whole_album("album-cover", div().child(cover(&album, &theme))));
        div()
            .w_full()
            .flex()
            .gap(px(ALBUM_PADDING))
            .px(px(ALBUM_PADDING))
            .when(album.is_header(), |row| row.pt(px(ALBUM_PADDING)))
            .when(album.is_footer(), |row| row.pb(px(ALBUM_PADDING)))
            .child(div().w(px(COVER_SIZE)).flex_none().children(cover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(header)
                    .child(tracks),
            )
            .into_any_element()
    }
}

/// Records its parent's width in `width`, drawing again when it changed.
fn measure(width: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let measured = f32::from(bounds.size.width);
            if (measured - width.get()).abs() > 0.5 {
                width.set(measured);
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// Where the tracks start in a row, as `tracksLeft` in `TrackPane.qml`.
fn tracks_left(flat: bool) -> f32 {
    if flat {
        0.
    } else {
        2. * ALBUM_PADDING + COVER_SIZE
    }
}

fn tracks_right(flat: bool) -> f32 {
    if flat { 0. } else { ALBUM_PADDING }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// A column's cell, `width` wide, the same in the headings and in each row.
fn cell(column: SortColumn, width: f32) -> Div {
    let def = COLUMNS.iter().find(|c| c.column == column);
    let cell = div()
        .w(px(width))
        .flex_none()
        .overflow_hidden()
        .truncate()
        .whitespace_nowrap();
    match def {
        Some(c) if c.align_right => cell.flex().justify_end().text_right(),
        _ => cell,
    }
}

fn album_header(album: &Album<'_>, theme: &Theme) -> impl IntoElement {
    let details = [
        album.artist(),
        album.year(),
        album.genre().to_owned(),
        album.duration(),
    ]
    .into_iter()
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    div()
        .pb(px(8.))
        .child(
            div()
                .text_size(scaled(1.2))
                .font_weight(FontWeight::BOLD)
                .truncate()
                .child(album.title()),
        )
        .child(div().text_color(theme.muted()).truncate().child(details))
}

fn cover(album: &Album<'_>, theme: &Theme) -> AnyElement {
    match album.cover().and_then(|id| covers::covers().path(id)) {
        Some(path) => img(path).size(px(COVER_SIZE)).into_any_element(),
        None => div()
            .size(px(COVER_SIZE))
            .bg(theme.tint(0.08))
            .into_any_element(),
    }
}

impl Render for TrackList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let rows = div()
            .flex_1()
            .min_h_0()
            .child(
                list(
                    self.rows.clone(),
                    cx.processor(|list, row: usize, window, cx| list.render_row(row, window, cx)),
                )
                .size_full(),
            )
            .on_drop(cx.listener(|list, dragged: &DraggedRows, _, cx| {
                if let Some(to) = list.drop_row.take() {
                    let number = |row: usize| i32::try_from(row).unwrap_or(i32::MAX);
                    let rows = dragged.0.iter().map(|&row| number(row)).collect();
                    Playlists::default().move_tracks(rows, number(to));
                    cx.notify();
                }
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(&theme, cx))
            .child(self.headings(&theme, cx))
            .child(rows)
            .children(self.menu.render())
    }
}
