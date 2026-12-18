//! The menu bar's menus, as `main.qml`'s: native on macOS, drawn by
//! `MenuBar` elsewhere. On macOS, About, Preferences, and Quit are in the
//! app's menu, where Qt moves them.

use std::collections::BTreeSet;

use gpui::{Action, App, KeyBinding, Menu, MenuItem};
use lune_core::SortColumn;
use lune_ui::services::sort_menu::{SortItem, SortMenu};
use lune_ui::state::columns::COLUMNS;

gpui::actions!(
    lune,
    [
        Quit,
        ImportPlaylist,
        AlbumsAsList,
        AlbumsAsGrid,
        ShowPreferences,
        ShowUnavailable,
        ShowLeftOut,
        ShowLog,
        ShowAbout
    ]
);

use crate::shortcuts::ShowShortcuts;

/// A pick in the sort menu, as `Filters.setSort`.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = lune, no_json)]
pub struct SetSort {
    /// A `SortColumn::name`, or "" for album order.
    pub column: &'static str,
    pub descending: bool,
}

/// A pick in the columns menu, as `WindowLayout.setColumnShown`.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = lune, no_json)]
pub struct ShowColumn {
    pub column: &'static str,
    pub shown: bool,
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-1", AlbumsAsList, None),
        KeyBinding::new("secondary-2", AlbumsAsGrid, None),
    ]);
    // As Qt's `StandardKey.Preferences`, which only macOS binds.
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-,", ShowPreferences, None)]);
    }
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// What the menus show that changes.
#[derive(Clone, PartialEq)]
pub struct Shown {
    pub sort: SortMenu,
    pub hidden: BTreeSet<SortColumn>,
    pub playlists_loaded: bool,
    pub album_grid: bool,
    /// For the Errors menu.
    pub missing_count: usize,
    pub left_out_count: usize,
}

pub fn menus(shown: &Shown) -> Vec<Menu> {
    let Shown {
        sort,
        hidden,
        playlists_loaded,
        album_grid,
        missing_count,
        left_out_count,
    } = shown;
    let errors = MenuItem::submenu(Menu::new("Errors").items([
        MenuItem::action(
            format!("Unavailable Tracks ({missing_count})…"),
            ShowUnavailable,
        ),
        MenuItem::action(format!("Files Not Added ({left_out_count})…"), ShowLeftOut),
        MenuItem::action("Log…", ShowLog),
    ]));
    let import = MenuItem::action("Import Playlist…", ImportPlaylist).disabled(!playlists_loaded);
    let quit = MenuItem::action("Quit", Quit);
    let preferences = MenuItem::action("Preferences…", ShowPreferences);
    let about = || MenuItem::action("About Lune…", ShowAbout);
    let file = if cfg!(target_os = "macos") {
        // macOS keeps Preferences and Quit in the app's menu, named after
        // the app.
        vec![
            Menu::new("Lune").items([
                about(),
                MenuItem::separator(),
                preferences,
                MenuItem::separator(),
                quit,
            ]),
            Menu::new("File").items([import, MenuItem::separator(), errors]),
        ]
    } else {
        vec![Menu::new("File").items([
            import,
            MenuItem::separator(),
            preferences,
            errors,
            MenuItem::separator(),
            quit,
        ])]
    };
    let sort_item = |item: &SortItem| {
        MenuItem::action(
            item.text,
            SetSort {
                column: item.column,
                descending: item.descending,
            },
        )
        .checked(item.checked)
        .disabled(!item.enabled)
    };
    let sort_menu = Menu::new("Sort").items(
        std::iter::once(sort_item(&sort.album_order))
            .chain([MenuItem::separator()])
            .chain(sort.columns.iter().map(sort_item))
            .chain([MenuItem::separator()])
            .chain(sort.directions.iter().map(sort_item)),
    );
    let columns_menu = Menu::new("Columns").items(COLUMNS.iter().filter(|c| c.hideable).map(|c| {
        let shown = !hidden.contains(&c.column);
        MenuItem::action(
            c.menu_title(),
            ShowColumn {
                column: c.column.name(),
                shown: !shown,
            },
        )
        .checked(shown)
    }));
    let view = Menu::new("View").items([
        MenuItem::action("Albums as List", AlbumsAsList).checked(!album_grid),
        MenuItem::action("Albums as Grid", AlbumsAsGrid).checked(*album_grid),
        MenuItem::separator(),
        MenuItem::submenu(sort_menu),
        MenuItem::submenu(columns_menu),
    ]);
    let shortcuts = MenuItem::action("Keyboard Shortcuts", ShowShortcuts);
    let help = if cfg!(target_os = "macos") {
        Menu::new("Help").items([shortcuts])
    } else {
        Menu::new("Help").items([shortcuts, MenuItem::separator(), about()])
    };
    file.into_iter().chain([view, help]).collect()
}
