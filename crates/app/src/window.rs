//! The main window: the error banner and the grouping bar
//! over the filter pane, the track pane with the now-playing bar, and the
//! queue.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, Div, Entity, FocusHandle, Focusable,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    SharedString, Window, WindowBounds, canvas, div, prelude::*, px,
};

use lune_core::WindowState;
use lune_ui::services::session::{self, Change, QueueManager};
use lune_ui::state::player::Player;
use lune_ui::state::window_layout;

use crate::about;
use crate::dialog;
use crate::error_lists;
use crate::filter_pane::FilterPane;
use crate::grouping_bar::GroupingBar;
use crate::layout::record_bounds;
use crate::library::LibraryState;
use crate::menu_bar::{self, MenuBar};
use crate::menus::{
    self, AlbumsAsGrid, AlbumsAsList, ImportPlaylist, SetSort, ShowAbout, ShowColumn, ShowLeftOut,
    ShowLog, ShowPreferences, ShowUnavailable,
};
use crate::now_playing_cover::NowPlayingCover;
use crate::now_playing_line::NowPlayingLine;
use crate::player_bar::{PlayerBar, QueueToggled};
use crate::playlists;
use crate::preferences::{self, PreferencesState};
use crate::properties;
use crate::queue_pane::QueuePane;
use crate::search_field::SearchField;
use crate::shortcuts::{
    self, NextTrack, PlayPause, PreviousTrack, SeekBack, SeekForward, ShowProperties, ShowShortcuts,
};
use crate::theme::{TEXT_SIZE, Theme};
use crate::track_list::TrackList;
use crate::ui_thread::on_change;

gpui::actions!(lune, [FocusSearch]);

/// The least widths of the panes.
const MIN_FILTER_WIDTH: f32 = 160.;
pub const MIN_MAIN_WIDTH: f32 = 400.;
const MIN_QUEUE_WIDTH: f32 = 200.;

/// A line between panes, which dragging moves.
#[derive(Clone, Copy, PartialEq)]
enum Divider {
    /// Between the filter pane and the track pane.
    Filter,
    /// Between the track pane and the queue.
    Queue,
}

/// The width of the pane `divider` sizes, dragged to `x` in `panes`: at
/// least its minimum, and leaving the track pane at least its own.
fn pane_width(
    divider: Divider,
    x: Pixels,
    panes: Bounds<Pixels>,
    filter_width: f32,
    queue_width: Option<f32>,
) -> f32 {
    let room = f32::from(panes.size.width) - MIN_MAIN_WIDTH;
    match divider {
        Divider::Filter => {
            let max = (room - queue_width.unwrap_or(0.)).max(MIN_FILTER_WIDTH);
            f32::from(x - panes.left()).clamp(MIN_FILTER_WIDTH, max)
        }
        Divider::Queue => {
            let max = (room - filter_width).max(MIN_QUEUE_WIDTH);
            f32::from(panes.right() - x).clamp(MIN_QUEUE_WIDTH, max)
        }
    }
}

/// Calls `quit` on `entity` as the app quits, and keeps it until then:
/// closing the last window quits the app only after dropping the window,
/// which would take its view along (as `Context::on_app_quit` allows).
pub fn at_quit<T: 'static>(entity: Entity<T>, cx: &App, quit: fn(&T, &App)) {
    cx.on_app_quit(move |cx| {
        quit(entity.read(cx), cx);
        async {}
    })
    .detach();
}

pub struct MainWindow {
    /// Focused when nothing else is, so the window's shortcuts work.
    focus: FocusHandle,
    search: Entity<SearchField>,
    library: Entity<LibraryState>,
    preferences: Entity<PreferencesState>,
    grouping: Entity<GroupingBar>,
    filters: Entity<FilterPane>,
    cover: Entity<NowPlayingCover>,
    tracks: Entity<TrackList>,
    line: Entity<NowPlayingLine>,
    player: Entity<PlayerBar>,
    queue: Entity<QueuePane>,
    /// The side panes' widths: the track
    /// pane takes the rest.
    filter_width: f32,
    queue_width: f32,
    /// The divider being dragged, and the one under the pointer.
    resizing: Option<Divider>,
    hovered_divider: Option<Divider>,
    /// Where the panes were drawn, to size them from the pointer.
    panes: Rc<Cell<Bounds<Pixels>>>,
    /// The window's bounds as they last changed, saved at quit.
    window_bounds: Option<WindowBounds>,
    /// Where gpui has no native menu bar.
    menu_bar: Option<Entity<MenuBar>>,
    /// What the menus were last built from, to build them only on a change.
    menus_built: Option<menus::Shown>,
}

impl MainWindow {
    /// Loads the library, opens the audio output, and follows changes.
    pub fn new(layout: &WindowState, cx: &mut Context<Self>) -> Self {
        let play_queue: Rc<QueueManager> = Rc::default();
        let library = cx.new(|cx| LibraryState::new(Rc::clone(&play_queue), cx));
        let preferences = cx.new(PreferencesState::new);
        cx.observe(&preferences, |_, _, cx| cx.notify()).detach();
        cx.observe(&library, |window, _, cx| {
            window.update_menus(cx);
            cx.notify();
        })
        .detach();
        let player = cx.new(|cx| PlayerBar::new(play_queue, cx));
        let filters = cx.new(FilterPane::new);
        let grouping = cx.new(|cx| GroupingBar::new(filters.clone(), cx));
        let search = cx.new(|cx| SearchField::new(filters.clone(), cx));
        let cover = cx.new(|cx| NowPlayingCover::new(player.clone(), filters.clone(), cx));
        let tracks =
            cx.new(|cx| TrackList::new(filters.clone(), player.clone(), library.clone(), cx));
        let line = cx.new(|cx| NowPlayingLine::new(&player, cx));
        let queue = cx.new(|cx| QueuePane::new(player.clone(), filters.clone(), cx));
        cx.observe(&filters, |window, _, cx| window.update_menus(cx))
            .detach();
        cx.observe(&tracks, |window, _, cx| window.update_menus(cx))
            .detach();
        for change in [Change::Playlists, Change::Columns] {
            on_change(change, cx, |window: &mut Self, cx| window.update_menus(cx)).detach();
        }
        cx.subscribe(&player, |_, _, _: &QueueToggled, cx| cx.notify())
            .detach();
        Self {
            focus: cx.focus_handle(),
            search,
            library,
            preferences,
            grouping,
            filters,
            cover,
            tracks,
            line,
            player,
            queue,
            filter_width: layout.filter_pane_width as f32,
            queue_width: layout.queue_pane_width as f32,
            resizing: None,
            hovered_divider: None,
            panes: Rc::default(),
            window_bounds: None,
            menu_bar: menu_bar::drawn(cx).then(|| cx.new(|_| MenuBar::default())),
            menus_built: None,
        }
    }

    /// Keeps the window's bounds, to save them at quit.
    pub fn follow_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_bounds = Some(window.window_bounds());
        cx.observe_window_bounds(window, |this, window, _| {
            this.window_bounds = Some(window.window_bounds());
        })
        .detach();
    }

    /// Saves the layout and the queue's position, and waits for all saves.
    pub fn save_on_quit(&self, cx: &App) {
        self.save_layout(cx);
        // Before the library loads, the queue in memory is empty, not the saved one.
        if session::catalog().is_some() {
            self.player.read(cx).player.save_position();
        }
        session::finish_saving();
    }

    /// Saves the layout for the next launch.
    fn save_layout(&self, cx: &App) {
        let (bounds, maximized) = match self.window_bounds {
            Some(WindowBounds::Maximized(bounds)) => (bounds, true),
            Some(WindowBounds::Windowed(bounds) | WindowBounds::Fullscreen(bounds)) => {
                (bounds, false)
            }
            None => return,
        };
        let layout = window_layout::Window {
            width: f64::from(f32::from(bounds.size.width)),
            height: f64::from(f32::from(bounds.size.height)),
            maximized,
            filter_pane_width: f64::from(self.filter_width),
            queue_pane_width: f64::from(self.queue_width),
            queue_shown: self.queue_shown(cx),
            album_grid: self.tracks.read(cx).album_grid,
            open_album: self.tracks.read(cx).album_to_save(),
            search: self.filters.read(cx).browser.search_text().to_owned(),
        };
        window_layout::save(layout);
    }

    fn queue_shown(&self, cx: &App) -> bool {
        self.player.read(cx).queue_shown
    }

    /// Sizes the pane `divider` drags to the pointer at `x`, keeping each
    /// pane at its least width.
    fn drag_divider(&mut self, divider: Divider, x: Pixels, cx: &App) {
        let queue = self.queue_shown(cx).then_some(self.queue_width);
        let width = pane_width(divider, x, self.panes.get(), self.filter_width, queue);
        match divider {
            Divider::Filter => self.filter_width = width,
            Divider::Queue => self.queue_width = width,
        }
    }

    /// A thin line between panes, with a wider area to grab.
    fn divider(&self, divider: Divider, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.resizing == Some(divider) || self.hovered_divider == Some(divider);
        div()
            .relative()
            .w(px(1.))
            .h_full()
            .flex_none()
            .bg(if active {
                theme.highlight
            } else {
                theme.border
            })
            .child(
                div()
                    .id(match divider {
                        Divider::Filter => "filter-divider",
                        Divider::Queue => "queue-divider",
                    })
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-4.))
                    .w(px(9.))
                    .occlude()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        let now = hovered.then_some(divider);
                        if this.hovered_divider != now {
                            this.hovered_divider = now;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.resizing = Some(divider);
                            window.prevent_default();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
    }

    /// While a divider is dragged, follows the pointer anywhere in the window.
    fn follow_drag(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let divider = self.resizing?;
        let this = cx.entity().downgrade();
        Some(
            canvas(
                move |bounds, _, _| bounds,
                move |_, _, window, _| {
                    let (moved, released) = (this.clone(), this);
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            moved
                                .update(cx, |this, cx| {
                                    this.drag_divider(divider, event.position.x, cx);
                                    cx.notify();
                                })
                                .ok();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            released
                                .update(cx, |this, cx| {
                                    this.resizing = None;
                                    cx.notify();
                                })
                                .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_full()
            .into_any_element(),
        )
    }

    fn on_player(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Player)) {
        self.player.update(cx, |bar, cx| {
            act(&mut bar.player);
            cx.notify();
        });
    }

    /// Sets the menus again when the sort or the hidden columns changed, so
    /// their checks follow.
    pub fn update_menus(&mut self, cx: &mut Context<Self>) {
        let shown = menus::Shown {
            sort: self.filters.read(cx).browser.shown_sort().menu.clone(),
            hidden: session::hidden_columns(),
            playlists_loaded: session::playlists_loaded(),
            album_grid: self.tracks.read(cx).album_grid,
            missing_count: self.library.read(cx).library.missing_count(),
            left_out_count: self.library.read(cx).library.left_out_count(),
        };
        if self.menus_built.as_ref() == Some(&shown) {
            return;
        }
        cx.set_menus(menus::menus(&shown));
        self.menus_built = Some(shown);
        if let Some(bar) = &self.menu_bar {
            bar.update(cx, |_, cx| cx.notify());
        }
    }

    /// What the menus and shortcuts do. Not while a dialog shows: it is
    /// modal, and they would act behind it.
    fn on_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        if !dialog::shown(cx).is_empty() {
            return root;
        }
        root.on_action(cx.listener(|this, sort: &SetSort, _, cx| {
            this.filters.update(cx, |filters, cx| {
                filters.set_sort(sort.column, sort.descending, cx)
            });
        }))
        .on_action(cx.listener(|this, column: &ShowColumn, _, cx| {
            if window_layout::set_column_shown(column.column, column.shown) {
                this.tracks.update(cx, |_, cx| cx.notify());
                this.update_menus(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &AlbumsAsList, _, cx| {
            this.tracks
                .update(cx, |list, cx| list.set_album_grid(false, cx));
        }))
        .on_action(cx.listener(|this, _: &AlbumsAsGrid, _, cx| {
            this.tracks
                .update(cx, |list, cx| list.set_album_grid(true, cx));
        }))
        .on_action(cx.listener(|this, _: &PlayPause, _, cx| {
            this.on_player(cx, |player| player.toggle_pause());
        }))
        .on_action(cx.listener(|this, _: &SeekBack, _, cx| {
            this.on_player(cx, |player| player.seek_by(-5.));
        }))
        .on_action(cx.listener(|this, _: &SeekForward, _, cx| {
            this.on_player(cx, |player| player.seek_by(5.));
        }))
        .on_action(cx.listener(|this, _: &PreviousTrack, _, cx| {
            this.on_player(cx, |player| player.previous());
        }))
        .on_action(cx.listener(|this, _: &NextTrack, _, cx| {
            this.on_player(cx, |player| player.next());
        }))
        .on_action(|_: &ShowShortcuts, window, cx| shortcuts::show(window, cx))
        .on_action(cx.listener(|this, _: &ShowUnavailable, window, cx| {
            error_lists::show_unavailable(this.library.clone(), window, cx);
        }))
        .on_action(|_: &ShowLeftOut, window, cx| error_lists::show_left_out(window, cx))
        .on_action(|_: &ShowLog, window, cx| error_lists::show_log(window, cx))
        .on_action(|_: &ShowAbout, window, cx| about::show(window, cx))
        .on_action(cx.listener(|this, _: &ShowProperties, window, cx| {
            let view = this.tracks.read(cx).selected(cx);
            let queue = this
                .queue_shown(cx)
                .then(|| this.queue.read(cx).selected(cx));
            properties::show_selected(std::iter::once(view).chain(queue), window, cx);
        }))
        .on_action(cx.listener(|this, _: &ShowPreferences, window, cx| {
            preferences::open(this.preferences.clone(), this.library.clone(), window, cx);
        }))
        .on_action(cx.listener(|this, _: &ImportPlaylist, window, cx| {
            playlists::import(this.filters.clone(), window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
            this.search.focus_handle(cx).focus(window, cx);
        }))
    }

    /// An error; Dismiss calls `dismiss`.
    fn error_banner(
        id: &'static str,
        error: Option<SharedString>,
        dismiss: fn(&mut Self, &mut Context<Self>),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let error = error?;
        let hover = theme.hover();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.))
                .py(px(8.))
                .bg(theme.warning_tint())
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme.warning)
                        .text_color(gpui::white())
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("!"),
                )
                .child(div().flex_1().child(error))
                .child(
                    div()
                        .id(id)
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child("Dismiss")
                        .on_click(cx.listener(move |window, _, _, cx| dismiss(window, cx))),
                ),
        )
    }
}

impl Focusable for MainWindow {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let left = div()
            .w(px(self.filter_width))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .child(self.search.clone())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .pt(px(6.))
                    .child(self.filters.clone()),
            )
            .child(self.cover.clone());
        let center = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.tracks.clone()))
            .child(self.line.clone())
            .child(self.player.clone());
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus);
        self.on_actions(root, cx)
            .bg(theme.window)
            .text_color(theme.text)
            .text_size(px(TEXT_SIZE))
            .children(self.menu_bar.clone())
            // Errors from the library thread (settings file, database), then
            // from saving a preference.
            .children(Self::error_banner(
                "dismiss-library-error",
                self.library
                    .read(cx)
                    .library
                    .error()
                    .map(|e| e.to_owned().into()),
                |window, cx| {
                    window.library.update(cx, |state, cx| {
                        state.library.clear_error();
                        cx.notify();
                    })
                },
                &theme,
                cx,
            ))
            .children(Self::error_banner(
                "dismiss-preferences-error",
                self.preferences
                    .read(cx)
                    .preferences
                    .error()
                    .map(|e| e.to_owned().into()),
                |window, cx| {
                    window.preferences.update(cx, |state, cx| {
                        state.preferences.clear_error();
                        cx.notify();
                    })
                },
                &theme,
                cx,
            ))
            .child(self.grouping.clone())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(record_bounds(self.panes.clone()))
                    .child(left)
                    .child(self.divider(Divider::Filter, &theme, cx))
                    .child(center)
                    .when(self.queue_shown(cx), |row| {
                        row.child(self.divider(Divider::Queue, &theme, cx)).child(
                            div()
                                .w(px(self.queue_width))
                                .flex_none()
                                .h_full()
                                .child(self.queue.clone()),
                        )
                    }),
            )
            .children(self.follow_drag(cx))
            .children(dialog::shown(cx))
    }
}

#[cfg(test)]
#[path = "tests/window_test.rs"]
mod tests;
