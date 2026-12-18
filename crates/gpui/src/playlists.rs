//! Making and changing playlists, as `NewPlaylistDialog.qml`,
//! `PlaylistMenu.qml`, and Import Playlist in `main.qml`.

use std::path::{Path, PathBuf};

use gpui::{App, Entity, PathPromptOptions, Window};

use lune_core::ListId;
use lune_ui::state::playlists::{self, Playlists};

use crate::dialog::Dialog;
use crate::filter_pane::FilterPane;
use crate::menu::Entry;

/// Asks for a name, then makes a playlist of `track_ids`; `show` shows it.
pub fn create(
    track_ids: Vec<i64>,
    show: Option<Entity<FilterPane>>,
    window: &mut Window,
    cx: &mut App,
) {
    let name = playlists::suggested_name("New Playlist");
    Dialog::name(
        "New Playlist",
        &name,
        move |name, _, cx| {
            let made = playlists::create(&name, track_ids.clone());
            if let (Some(id), Some(filters)) = (made, &show) {
                filters.update(cx, |filters, cx| filters.show_playlist(id, cx));
            }
        },
        window,
        cx,
    );
}

/// What can be done with the playlist at `row`: Rename, Export, Delete.
pub fn menu(row: usize, shown: &Playlists) -> Vec<Entry> {
    let Some(playlist) = shown.get(row) else {
        return Vec::new();
    };
    let (id, name) = (playlist.id, playlist.name.clone());
    let (rename_name, export_name) = (name.clone(), name.clone());
    vec![
        Entry::item("Rename…", move |window, cx| {
            Dialog::name(
                "Rename Playlist",
                &rename_name,
                move |name, _, _| playlists::rename(id, &name),
                window,
                cx,
            );
        }),
        Entry::item("Export…", move |window, cx| {
            export(id, &export_name, window, cx);
        }),
        Entry::item("Delete…", move |window, cx| {
            Dialog::confirm(
                "Delete Playlist",
                format!("Delete “{name}”? Its tracks stay in your library."),
                "Delete",
                move |_, _| playlists::remove(id),
                window,
                cx,
            );
        }),
    ]
}

/// Asks where, then writes playlist `id` there, saying how that went
/// unless it all went well.
fn export(id: ListId, name: &str, window: &mut Window, cx: &mut App) {
    let file = format!("{}.m3u8", name.replace(['/', '\\'], "-"));
    let chosen = cx.prompt_for_new_path(&music_folder(), Some(&file));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            cx.update(|window, cx| export_to(id, path, window, cx)).ok();
        })
        .detach();
}

/// Writes playlist `id` to `chosen`, or with the type added if the dialog
/// left it off. The dialog only asked about replacing a file under the
/// name without the type, so a file under the name with it is replaced
/// only once confirmed, as Qt's dialog does with `defaultSuffix`.
fn export_to(id: ListId, chosen: PathBuf, window: &mut Window, cx: &mut App) {
    let Some(typed) = with_type(&chosen) else {
        return write(id, &chosen, window, cx);
    };
    if !typed.exists() {
        return write(id, &typed, window, cx);
    }
    let name = typed
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Dialog::confirm(
        "Replace File?",
        format!("“{name}” already exists. Replace it?"),
        "Replace",
        move |window, cx| write(id, &typed, window, cx),
        window,
        cx,
    );
}

/// `path` with the type a playlist file needs, if it has none.
fn with_type(path: &Path) -> Option<PathBuf> {
    path.extension()
        .is_none()
        .then(|| path.with_extension("m3u8"))
}

/// Writes playlist `id` to `path`, saying how that went unless it all
/// went well.
fn write(id: ListId, path: &Path, window: &mut Window, cx: &mut App) {
    if let Some(message) = playlists::export(id, path) {
        Dialog::notice("Export Playlist", message, window, cx);
    }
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
            let import = playlists::import(&path);
            cx.update(|window, cx| {
                if let Some(id) = import.made {
                    filters.update(cx, |filters, cx| filters.show_playlist(id, cx));
                }
                Dialog::notice("Import Playlist", import.message, window, cx);
            })
            .ok();
        })
        .detach();
}

/// Where Export starts, as Qt's `StandardPaths.MusicLocation`.
fn music_folder() -> PathBuf {
    let dirs = directories::UserDirs::new();
    dirs.as_ref()
        .and_then(|dirs| dirs.audio_dir())
        .or(dirs.as_ref().map(|dirs| dirs.home_dir()))
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tests/playlists_test.rs"]
mod tests;
