//! The main pane in its list mode: the source's title
//! and counts, the column headings, and the view's albums, each with its
//! cover beside its tracks.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, IntoElement, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, Pixels, Point, Render, Window, div, img, list,
    prelude::*, px,
};

use lune_core::{Catalog, SortColumn, View};
use lune_ui::services::changes::Change;
use lune_ui::services::selection::TrackSource;
use lune_ui::state::album_grid::AlbumGrid;
use lune_ui::state::albums::{Album, AlbumList};
use lune_ui::state::browser::EmptyPane;
use lune_ui::state::columns::{COLUMNS, SPACING};
use lune_ui::state::properties::Selected;
use lune_ui::state::sort_menu::{SortItem, SortMenu};
use lune_ui::state::track_selection::Rows;
use lune_ui::state::window_layout::column_widths;

use crate::icons::icon;
use crate::layout::record_width;
use crate::library;
use crate::lune::LuneEntity;
use crate::menu::{ContextMenu, Entry};
use crate::menus::SetSort;
use crate::player_bar::tool_button;
use crate::scroll_bar::scroll_bar;
use crate::theme::{ALBUM_PADDING, CELL_INSET, COVER_SIZE, ROW_HEIGHT, Theme, scaled};
use crate::tooltip;
use crate::track_menu::{self, on_lune};
use crate::track_rows::{self, RowList, TrackRows};

mod grid;

pub struct TrackList {
    albums: AlbumList,
    /// The width the headings' cells had at the last frame, which the
    /// columns are fitted to.
    cells_width: Rc<Cell<Pixels>>,
    /// The [`Self::widths`] this render worked out, and the cells' width they
    /// fit, which can change between the headings and the rows.
    fitted: RefCell<Option<(f32, ColumnWidths)>>,
    rows: ListState,
    lune: LuneEntity,
    /// By the view's track index.
    pub track_rows: TrackRows,
    menu: ContextMenu,
    /// Albums as a grid rather than a list.
    pub album_grid: bool,
    /// Whether the grid shows: it does for albums, not a flat list.
    grid_shown: bool,
    /// Whether the rows have had their height estimate since they were
    /// reloaded, which needs to know if the view is flat.
    estimated: bool,
    grid: AlbumGrid,
    grid_rows: ListState,
    /// The grid's width at the last frame, which decides its columns.
    grid_width: Rc<Cell<Pixels>>,
    /// The grid row to scroll into view once it is measured.
    reveal: Rc<Cell<Option<usize>>>,
    /// The album open in the grid, for its panel.
    open_album: AlbumList,
    /// The album the last run left open, to open while its view still shows.
    saved_album: Option<i64>,
}

type ColumnWidths = Rc<[(SortColumn, f32)]>;

/// An album header's height, as drawn: its title and details lines.
const HEADER_HEIGHT: f32 = 52.;

impl TrackList {
    /// Each shown column's width: hideable columns shrink, then drop out when
    /// the pane is narrow.
    fn widths(&self, cx: &App) -> ColumnWidths {
        let available = if self.grid_shown {
            self.panel_cells_width()
        } else {
            f32::from(self.cells_width.get())
        };
        let mut fitted = self.fitted.borrow_mut();
        if let Some((width, widths)) = &*fitted
            && *width == available
        {
            return widths.clone();
        }
        let widths = column_widths(
            f64::from(available),
            self.lune.read(cx).browser().hidden_columns(),
        );
        let widths: ColumnWidths = self
            .albums
            .shown_columns()
            .iter()
            .zip(widths)
            .filter(|(_, width)| *width > 0.)
            .map(|(&column, width)| (column, width as f32))
            .collect();
        *fitted = Some((available, widths.clone()));
        widths
    }

    fn catalog(&self, cx: &App) -> Option<Rc<Catalog>> {
        self.lune.read(cx).collection().catalog()
    }

    fn view(&self, cx: &App) -> Rc<View> {
        self.lune.read(cx).browser().view()
    }

    /// Follows the view, the playing track, the columns and the covers.
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, Self::changed).detach();
        let state = lune.read(cx);
        let playing = state.player().current_track_id();
        let hidden = state.browser().hidden_columns();
        let mut albums =
            AlbumList::default().reloaded(state.collection().catalog(), state.browser().view());
        let mut open_album = AlbumList::default();
        open_album.set_shown(true, None);
        for list in [&mut albums, &mut open_album] {
            list.set_playing(playing);
            list.set_hidden_columns(hidden);
        }
        let mut grid = AlbumGrid::default();
        grid.set_playing(playing);
        let rows = ListState::new(albums.len(), ListAlignment::Top, px(400.));
        let (album_grid, saved_album) = {
            let saved = state.saved_window();
            (saved.album_grid, saved.open_album)
        };
        Self {
            albums,
            cells_width: Rc::default(),
            fitted: RefCell::default(),
            rows,
            lune,
            track_rows: TrackRows::default(),
            menu: ContextMenu::default(),
            album_grid,
            grid_shown: false,
            estimated: false,
            grid,
            grid_rows: ListState::new(0, ListAlignment::Top, px(400.)),
            grid_width: Rc::default(),
            reveal: Rc::default(),
            open_album,
            saved_album,
        }
    }

    fn changed(&mut self, change: Change, cx: &mut Context<Self>) {
        match change {
            Change::View => {
                self.refresh(true, cx);
                if self.grid_shown {
                    self.reload_grid(true, cx);
                    self.restore_album(cx);
                }
            }
            Change::ViewRefreshed => {
                self.refresh(false, cx);
                if self.grid_shown {
                    self.reload_grid(false, cx);
                }
            }
            Change::NowPlaying => {
                let playing = self.lune.read(cx).player().current_track_id();
                self.albums.set_playing(playing);
                self.open_album.set_playing(playing);
                let rows = self.grid.set_playing(playing);
                self.grid_rows_changed(&rows);
            }
            Change::Columns => {
                let hidden = self.lune.read(cx).browser().hidden_columns();
                self.albums.set_hidden_columns(hidden);
                self.open_album.set_hidden_columns(hidden);
                self.rows.remeasure();
                self.grid_rows.remeasure();
            }
            // The title, the counts with the scan's progress, the sort, and
            // the covers are read as they are drawn.
            Change::Catalog | Change::Library | Change::Browse | Change::Covers => {}
            _ => return,
        }
        cx.notify();
    }

    /// Shows albums as a grid, or as a list.
    pub fn set_album_grid(&mut self, grid: bool, cx: &mut Context<Self>) {
        self.album_grid = grid;
        cx.notify();
    }

    /// `reset` is false when the list should keep its place.
    fn refresh(&mut self, reset: bool, cx: &App) {
        self.albums = self.albums.reloaded(self.catalog(cx), self.view(cx));
        self.track_rows.selection.edit(Rows::clear);
        let top = (!reset).then(|| self.rows.logical_scroll_top());
        replace_rows(&self.rows, self.albums.len(), None, top);
        self.estimated = false;
    }

    /// Selects every track of the view, or in the grid the open album's.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let (first, count) = if self.grid_shown {
            let Some(album) = self.open_album.get(0) else {
                return;
            };
            (album.first_index(), album.album_track_count())
        } else {
            (0, self.view(cx).len())
        };
        self.select_range(first, count, cx);
    }

    fn select_range(&mut self, first: usize, count: usize, cx: &mut Context<Self>) {
        self.track_rows
            .selection
            .edit(|rows| rows.select_range(first, count));
        cx.notify();
    }

    pub fn selected(&self, cx: &gpui::App) -> Selected {
        track_menu::selected(
            TrackSource::View,
            &self.track_rows.selection,
            &self.lune,
            cx,
        )
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let browser = self.lune.read(cx).browser();
        let counts = if browser.flat() {
            plural(browser.track_count(), "track")
        } else {
            format!(
                "{}, {}",
                plural(self.albums.album_count(), "album"),
                plural(browser.track_count(), "track")
            )
        };
        let library = self.lune.read(cx).collection();
        let counts = if library.busy() {
            format!("{counts} · {}", library.status())
        } else {
            counts
        };
        // A sorted or searched playlist can't be dragged.
        let counts =
            if browser.shows_playlists() && !browser.reorderable() && browser.track_count() > 1 {
                format!("{counts} · Clear the sort and search to reorder")
            } else {
                counts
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
                    .when(!browser.loading(), |title| {
                        title.child(
                            div()
                                .pt_1()
                                .text_color(theme.muted())
                                .truncate()
                                .child(counts),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        tool_button("list", "list", theme.text, theme)
                            .tooltip(tooltip::text("Show albums as a list"))
                            .when(!self.album_grid, |b| b.bg(theme.hover()))
                            .on_click(cx.listener(|list, _, _, cx| list.set_album_grid(false, cx))),
                    )
                    .child(
                        tool_button("grid", "grid", theme.text, theme)
                            .tooltip(tooltip::text("Show albums as a grid"))
                            .when(self.album_grid, |b| b.bg(theme.hover()))
                            .on_click(cx.listener(|list, _, _, cx| list.set_album_grid(true, cx))),
                    ),
            )
    }

    fn headings(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let flat = self.lune.read(cx).browser().flat();
        let headings = self.lune.read(cx).browser().shown_sort().headings.clone();
        let widths = self.widths(cx);
        let cells = widths.iter().map(|&(column, width)| {
            let (text, active) = headings
                .iter()
                .find(|heading| heading.column == column)
                .map(|heading| (heading.text.clone(), heading.active))
                .unwrap_or_default();
            let text = if column == SortColumn::TrackNumber && !active {
                "#".to_owned()
            } else {
                text
            };
            cell(column, width)
                .id(column.name())
                .cursor_pointer()
                .text_color(if active { theme.text } else { theme.muted() })
                .child(text)
                .on_click(cx.listener(move |list, _, _, cx| {
                    list.lune.update(cx, |lune| lune.sort_by(column));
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
            .id("headings")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|list, event: &MouseDownEvent, window, cx| {
                    let sort = list.lune.read(cx).browser().shown_sort().menu.clone();
                    list.menu = ContextMenu::open(
                        sort_entries(&sort),
                        event.position,
                        |list: &mut Self| &mut list.menu,
                        window,
                        cx,
                    );
                    cx.notify();
                }),
            )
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
                    .child(record_width(self.cells_width.clone())),
            )
    }

    fn render_row(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.album_row(row, false, &Theme::of(window), cx)
    }

    /// The average height of the rows, as [`Self::album_row`] lays them
    /// out: a header and padding where an album starts, the cover's height at
    /// least, a heading where a disc starts, padding where the album ends.
    fn row_estimate(&self, flat: bool) -> f32 {
        let count = self.albums.len();
        if count == 0 {
            return ROW_HEIGHT;
        }
        let total: f32 = (0..count)
            .filter_map(|row| self.albums.get(row))
            .map(|album| {
                let lines = album.track_count() + album.disc_starts().len();
                let tracks = lines as f32 * ROW_HEIGHT;
                if flat {
                    return tracks;
                }
                let (top, bottom) = (album.is_header(), album.is_footer());
                let mut height = if top {
                    (HEADER_HEIGHT + tracks).max(COVER_SIZE) + ALBUM_PADDING
                } else {
                    tracks
                };
                if bottom {
                    height += ALBUM_PADDING;
                }
                height
            })
            .sum();
        total / count as f32
    }

    fn cover(&self, album: &Album<'_>, theme: &Theme, cx: &App) -> AnyElement {
        let covers = &self.lune.read(cx).services().covers;
        match album.cover().and_then(|id| covers.path(id)) {
            Some(path) => img(path).size(px(COVER_SIZE)).into_any_element(),
            None => div()
                .size(px(COVER_SIZE))
                .bg(theme.tint(0.08))
                .into_any_element(),
        }
    }

    /// Row `row` of the list, or with `panel` of the album open in the
    /// grid, which is never flat and can't be reordered.
    fn album_row(
        &self,
        row: usize,
        panel: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let flat = !panel && self.lune.read(cx).browser().flat();
        let list = if panel {
            &self.open_album
        } else {
            &self.albums
        };
        let Some(album) = list.get(row) else {
            return div().into_any_element();
        };
        let first = album.first_index();
        let playing = album.playing_index();
        let columns = album.track_columns();
        let discs = album.disc_starts();
        let widths = self.widths(cx);
        let count = album.track_count();
        let browser = self.lune.read(cx).browser();
        let reorderable = !panel && browser.reorderable();
        let last_row = browser.track_count().checked_sub(1);
        let tracks = (0..count).flat_map(|i| {
            let disc = discs.iter().find(|(start, _)| *start == i);
            let heading = disc.map(|&(_, disc)| disc_heading(disc, theme).into_any_element());
            let index = first + i;
            let now = playing == Some(i);
            let selected = self.track_rows.is_selected(index);
            let line = self
                .track_rows
                .row(index, i % 2 == 1, reorderable, last_row, theme, cx)
                .h(px(ROW_HEIGHT))
                .gap(px(SPACING as f32))
                .px(px(CELL_INSET))
                .when(now && !selected, |line| line.text_color(theme.accent()));
            let mark = if selected {
                theme.highlighted_text
            } else {
                theme.accent()
            };
            let line = line.children(widths.iter().map(|&(column, width)| {
                let text = columns
                    .iter()
                    .find(|(c, _)| *c == column)
                    .and_then(|(_, texts)| texts.get(i).cloned())
                    .unwrap_or_default();
                let def = COLUMNS.iter().find(|c| c.column == column);
                let cell = cell(column, width);
                if now && def.is_some_and(|d| d.marks_playing) {
                    cell.flex()
                        .justify_end()
                        .items_center()
                        .gap(px(4.))
                        .child(icon("now-playing", px(14.), mark).flex_none())
                        .child(div().min_w_0().truncate().child(text))
                } else if def.is_some_and(|d| d.primary) || now || selected {
                    cell.child(text)
                } else {
                    cell.text_color(theme.muted()).child(text)
                }
            }));
            heading.into_iter().chain([line.into_any_element()])
        });
        let tracks = div().flex().flex_col().children(tracks);
        if flat {
            return div().w_full().child(tracks).into_any_element();
        }
        let header = album.is_header().then(|| album_header(&album, theme));
        let album_tracks = album.album_track_count();
        // The cover and header stand for the whole album. Only an album's
        // first row has them, so its
        // tracks start at `first`.
        let whole_album = |id: &'static str, element: Div| {
            element
                .id((id, row))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |list, event: &MouseDownEvent, window, cx| {
                        list.select_range(first, album_tracks, cx);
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
        let cover = album.is_header().then(|| {
            whole_album("album-cover", div().child(self.cover(&album, theme, cx))).on_click(
                cx.listener(move |list, _, _, cx| {
                    // The pane's own click deselects.
                    cx.stop_propagation();
                    list.select_range(first, album_tracks, cx);
                }),
            )
        });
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

/// The sort menu: album order, the columns, then the
/// directions.
fn sort_entries(sort: &SortMenu) -> Vec<Entry> {
    let item = |item: &SortItem| {
        let action = SetSort {
            column: item.column,
            descending: item.descending,
        };
        Entry::item(item.text, move |window, cx| {
            window.dispatch_action(Box::new(action.clone()), cx);
        })
        .checked(item.checked)
        .disabled(!item.enabled)
    };
    std::iter::once(item(&sort.album_order))
        .chain([Entry::Separator])
        .chain(sort.columns.iter().map(item))
        .chain([Entry::Separator])
        .chain(sort.directions.iter().map(item))
        .collect()
}

/// Why a pane is empty.
pub fn empty_hint(text: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.))
        .text_color(theme.tint(0.6))
        // Full width, so a long hint wraps rather than overflows the pane.
        .child(div().w_full().text_center().child(text))
}

/// Gives `rows` `count` new rows, each `height` until it is measured,
/// scrolled to `top` if given. A splice over every row would scroll to the
/// start.
fn replace_rows(rows: &ListState, count: usize, height: Option<Pixels>, top: Option<ListOffset>) {
    match height {
        Some(height) => rows.reset_with_uniform_height(count, height),
        None => rows.reset(count),
    }
    if let Some(top) = top.filter(|_| count > 0) {
        rows.scroll_to(ListOffset {
            item_ix: top.item_ix.min(count - 1),
            offset_in_item: top.offset_in_item,
        });
    }
}

/// Where the tracks start in a row.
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
        // Not flex: that would clip a long text rather than end it with "…".
        Some(c) if c.align_right => cell.text_right(),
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

fn disc_heading(disc: u32, theme: &Theme) -> impl IntoElement {
    div()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .px(px(CELL_INSET))
        .font_weight(FontWeight::BOLD)
        .text_color(theme.muted())
        .child(format!("Disc {disc}"))
}

impl RowList for TrackList {
    const SOURCE: TrackSource = TrackSource::View;
    const TAKES: &'static [TrackSource] = &[TrackSource::View];

    fn track_rows(&mut self) -> &mut TrackRows {
        &mut self.track_rows
    }

    fn play(&mut self, index: usize, cx: &mut Context<Self>) {
        self.lune
            .update(cx, |lune| lune.play(TrackSource::View, index));
    }

    /// Opens the track menu for the selected rows at `at`, with the
    /// playlist's own items when a playlist shows.
    fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<usize> = self.track_rows.selection.rows().rows().collect();
        let mut entries = track_menu::entries(TrackSource::View, &rows, &self.lune, cx);
        let browser = self.lune.read(cx).browser();
        if browser.shows_playlists() {
            let reorderable = browser.reorderable();
            let last = browser.track_count();
            let (top, bottom) = (rows.clone(), rows.clone());
            entries.extend([
                Entry::Separator,
                Entry::item(
                    "Remove from Playlist",
                    on_lune(&self.lune, move |lune| lune.remove_from_playlist(&rows)),
                ),
                Entry::item(
                    "Move to Top",
                    on_lune(&self.lune, move |lune| lune.move_in_playlist(&top, 0)),
                )
                .disabled(!reorderable),
                Entry::item(
                    "Move to Bottom",
                    on_lune(&self.lune, move |lune| lune.move_in_playlist(&bottom, last)),
                )
                .disabled(!reorderable),
            ]);
        }
        self.menu = ContextMenu::open(entries, at, |list: &mut Self| &mut list.menu, window, cx);
        cx.notify();
    }

    fn drop_rows(&mut self, _: TrackSource, rows: &[usize], to: usize, cx: &mut Context<Self>) {
        self.lune.update(cx, |lune| lune.move_in_playlist(rows, to));
    }
}

impl Render for TrackList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fitted.take();
        let theme = Theme::of(window);
        let browser = self.lune.read(cx).browser();
        let (flat, reorderable) = (browser.flat(), browser.reorderable());
        let track_count = browser.track_count();
        if !self.estimated {
            self.estimated = true;
            // So the scroll bar fits all the rows before they are drawn. A
            // clone shares the list's state.
            let _ = self
                .rows
                .clone()
                .with_uniform_item_height(px(self.row_estimate(flat)));
        }
        let grid_shown = self.album_grid && !flat;
        if grid_shown != self.grid_shown {
            self.grid_shown = grid_shown;
            self.reload_grid(true, cx);
            self.restore_album(cx);
        } else if grid_shown && self.grid.columns() != self.grid_columns() {
            self.reload_grid(false, cx);
        }
        let body = if grid_shown {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    list(
                        self.grid_rows.clone(),
                        cx.processor(|list, row: usize, window, cx| {
                            list.render_grid_row(row, &Theme::of(window), cx)
                        }),
                    )
                    .size_full(),
                )
                // After the list, so the rows are measured by then.
                .child(self.reveal_opened())
                .child(record_width(self.grid_width.clone()))
                .child(scroll_bar("grid-bar", &self.grid_rows, &theme, window, cx))
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    list(
                        self.rows.clone(),
                        cx.processor(|list, row: usize, window, cx| {
                            list.render_row(row, window, cx)
                        }),
                    )
                    .size_full(),
                )
                .child(scroll_bar("rows-bar", &self.rows, &theme, window, cx))
                .when(reorderable, |body| {
                    track_rows::drop_area(body, track_count, cx)
                })
        };
        let empty = self.lune.read(cx).browser().empty_pane();
        let body = match empty {
            EmptyPane::Tracks => body
                .id("tracks")
                .on_click(cx.listener(|list, _, _, cx| {
                    list.track_rows.selection.edit(Rows::clear);
                    cx.notify();
                }))
                .into_any_element(),
            EmptyPane::Hint(hint) => empty_hint(hint, &theme).into_any_element(),
            EmptyPane::Library { has_folders } => {
                let hover = gpui::ColorExt::opacity(&theme.highlight, 0.85);
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(div().text_size(scaled(1.4)).child(empty.library_heading()))
                    .when(!has_folders, |screen| {
                        screen.child(
                            div()
                                .id("add-folder")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(theme.highlight)
                                .text_color(theme.highlighted_text)
                                .hover(move |s| s.bg(hover))
                                .child("Add a Music Folder…")
                                .on_click(cx.listener(|list, _, window, cx| {
                                    library::add_folder(list.lune.clone(), window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }
        };
        let tracks_shown = empty == EmptyPane::Tracks;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(&theme, cx))
            .when(!grid_shown && tracks_shown, |pane| {
                pane.child(self.headings(&theme, cx))
            })
            .child(body)
            .children(self.menu.render())
    }
}

#[cfg(test)]
#[path = "tests/track_list_test.rs"]
mod tests;
