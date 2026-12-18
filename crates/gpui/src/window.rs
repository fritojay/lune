//! The main window, as `main.qml`: the error banner and the grouping bar
//! over the filter pane, the track pane with the now-playing bar, and the
//! queue.

use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, Render, SharedString, Window, div,
    prelude::*, px,
};

use lune_ui::services::session::{self, Change};
use lune_ui::state::player::Player;
use lune_ui::state::window_layout;

use crate::about;
use crate::dialog;
use crate::error_lists;
use crate::filter_pane::FilterPane;
use crate::grouping_bar::GroupingBar;
use crate::library::LibraryState;
use crate::menu_bar::{self, MenuBar};
use crate::menus::{
    self, AlbumsAsGrid, AlbumsAsList, ImportPlaylist, SetSort, ShowAbout, ShowColumn, ShowLeftOut,
    ShowLog, ShowPreferences, ShowUnavailable,
};
use crate::now_playing_cover::NowPlayingCover;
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
use crate::ui_thread::GpuiThread;

gpui::actions!(lune, [FocusSearch]);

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
    player: Entity<PlayerBar>,
    queue: Entity<QueuePane>,
    queue_shown: bool,
    /// Where gpui has no native menu bar.
    menu_bar: Option<Entity<MenuBar>>,
    /// What the menus were last built from, to build them only on a change.
    menus_built: Option<menus::Shown>,
}

impl MainWindow {
    /// Loads the library, opens the audio output, and follows changes, in
    /// the order the Qt window starts them.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let library = cx.new(LibraryState::new);
        let preferences = cx.new(PreferencesState::new);
        cx.observe(&preferences, |_, _, cx| cx.notify()).detach();
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        let player = cx.new(PlayerBar::new);
        let filters = cx.new(FilterPane::new);
        let grouping = cx.new(|cx| GroupingBar::new(filters.clone(), cx));
        let search = cx.new(|cx| SearchField::new(filters.clone(), cx));
        let cover = cx.new(|cx| NowPlayingCover::new(player.clone(), filters.clone(), cx));
        let tracks =
            cx.new(|cx| TrackList::new(filters.clone(), player.clone(), library.clone(), cx));
        let queue = cx.new(|cx| QueuePane::new(player.clone(), filters.clone(), cx));
        cx.observe(&filters, |window, _, cx| window.update_menus(cx))
            .detach();
        cx.observe(&tracks, |window, _, cx| window.update_menus(cx))
            .detach();
        // Import Playlist waits for them; the menus are checked as it redraws.
        session::on_change(GpuiThread::new(cx), Change::Playlists, |_: &mut Self| {});
        cx.subscribe(&player, |window, _, QueueToggled(shown), cx| {
            window.queue_shown = *shown;
            cx.notify();
        })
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
            player,
            queue,
            queue_shown: true,
            menu_bar: menu_bar::drawn(cx).then(|| cx.new(|_| MenuBar::default())),
            menus_built: None,
        }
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
            sort: self.filters.read(cx).browser.shown_sort().0.clone(),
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

    /// An error, as `ErrorBanner.qml`; Dismiss calls `dismiss`.
    fn error_banner(
        id: &'static str,
        error: String,
        dismiss: fn(&mut Self, &mut Context<Self>),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if error.is_empty() {
            return None;
        }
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
                .child(div().flex_1().child(SharedString::from(error.to_owned())))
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
        self.update_menus(cx);
        let theme = Theme::of(window);
        let left = div()
            .w(px(250.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.border)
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
            .child(self.player.clone());
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, sort: &SetSort, _, cx| {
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
                let view = this.tracks.read(cx).selected_track(cx);
                let queue = if this.queue_shown {
                    this.queue.read(cx).selected_track(cx)
                } else {
                    (-1, 0)
                };
                properties::show_selected(view, queue, window, cx);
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
            .bg(theme.window)
            .text_color(theme.text)
            .text_size(px(TEXT_SIZE))
            .children(self.menu_bar.clone())
            // Errors from the library thread (settings file, database), then
            // from saving a preference.
            .children(Self::error_banner(
                "dismiss-library-error",
                self.library.read(cx).library.error().to_owned(),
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
                self.preferences.read(cx).preferences.error().to_owned(),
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
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(left)
                    .child(center)
                    .when(self.queue_shown, |row| row.child(self.queue.clone())),
            )
            .children(dialog::shown(cx))
    }
}
