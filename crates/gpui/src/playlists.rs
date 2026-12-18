//! Making and changing playlists, as `NewPlaylistDialog.qml`,
//! `PlaylistMenu.qml`, and Import Playlist in `main.qml`.

use std::path::PathBuf;

use gpui::{App, Entity, PathPromptOptions, Window};

use lune_ui::state::playlists::Playlists;

use crate::dialog::Dialog;
use crate::filter_pane::FilterPane;
use crate::menu::Entry;

/// The playlists as they are now.
pub fn current() -> Playlists {
    let mut playlists = Playlists::default();
    playlists.set(Playlists::current());
    playlists
}

/// Asks for a name, then makes a playlist of `track_ids`; `show` shows it.
pub fn create(
    track_ids: Vec<i64>,
    show: Option<Entity<FilterPane>>,
    window: &mut Window,
    cx: &mut App,
) {
    let name = current().suggested_name("New Playlist");
    Dialog::name(
        "New Playlist",
        &name,
        move |name, _, cx| {
            let made = current().create(&name, track_ids.clone());
            if let (Some(id), Some(filters)) = (made, &show) {
                filters.update(cx, |filters, cx| filters.show_playlist(&id, cx));
            }
        },
        window,
        cx,
    );
}

/// What can be done with the playlist at `row`: Rename, Export, Delete.
pub fn menu(row: usize, playlists: &Playlists) -> Vec<Entry> {
    let (Some(id), Some(name)) = (playlists.id_at(row), playlists.name_at(row)) else {
        return Vec::new();
    };
    let name = name.to_owned();
    let (rename_id, rename_name) = (id.clone(), name.clone());
    let (export_id, export_name) = (id.clone(), name.clone());
    vec![
        Entry::item("Rename…", move |window, cx| {
            let id = rename_id.clone();
            Dialog::name(
                "Rename Playlist",
                &rename_name,
                move |name, _, _| current().rename(&id, &name),
                window,
                cx,
            );
        }),
        Entry::item("Export…", move |window, cx| {
            export(export_id.clone(), &export_name, window, cx);
        }),
        Entry::item("Delete…", move |window, cx| {
            let id = id.clone();
            Dialog::confirm(
                "Delete Playlist",
                format!("Delete “{name}”? Its tracks stay in your library."),
                "Delete",
                move |_, _| current().remove(&id),
                window,
                cx,
            );
        }),
    ]
}

/// Asks where, then writes playlist `id` there, saying how that went
/// unless it all went well.
fn export(id: String, name: &str, window: &mut Window, cx: &mut App) {
    let file = format!("{}.m3u8", name.replace(['/', '\\'], "-"));
    let chosen = cx.prompt_for_new_path(&music_folder(), Some(&file));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            // The dialog may leave off the type, which the file needs.
            let path = if path.extension().is_none() {
                path.with_extension("m3u8")
            } else {
                path
            };
            let message = current().export(&id, &path);
            if !message.is_empty() {
                cx.update(|window, cx| Dialog::notice("Export Playlist", message, window, cx))
                    .ok();
            }
        })
        .detach();
}

/// Asks for a playlist file, then makes a playlist of the library's tracks
/// it lists, shows it, and says how that went.
pub fn import(filters: Entity<FilterPane>, window: &mut Window, cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Import".into()),
    });
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let (message, made) = current().import(&path);
            cx.update(|window, cx| {
                if let Some(id) = made {
                    filters.update(cx, |filters, cx| filters.show_playlist(&id, cx));
                }
                Dialog::notice("Import Playlist", message, window, cx);
            })
            .ok();
        })
        .detach();
}

/// Where Export starts, as Qt's `StandardPaths.MusicLocation`.
fn music_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let music = home.join("Music");
    if music.is_dir() { music } else { home }
}
