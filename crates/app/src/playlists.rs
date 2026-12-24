//! Making, changing, exporting, and importing playlists.

use std::path::{Path, PathBuf};

use gpui::{App, PathPromptOptions, Window};

use lune_core::ListId;

use crate::dialog::Dialog;
use crate::lune::LuneEntity;
use crate::menu::Entry;

/// Asks for a name, then makes a playlist of `track_ids`; `show` shows it.
pub fn create(
    lune: &LuneEntity,
    track_ids: Vec<i64>,
    show: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let collection = lune.read(cx).collection();
    let name = collection.suggested_name("New Playlist");
    let lune = lune.clone();
    Dialog::name(
        "New Playlist",
        &name,
        move |name, _, cx| {
            lune.update(cx, |lune| {
                let made = lune.create_playlist(&name, track_ids.clone());
                if let Some(id) = made.filter(|_| show) {
                    lune.show_playlist(id);
                }
            });
        },
        window,
        cx,
    );
}

/// What can be done with the playlist at `row`: Rename, Export, Delete.
pub fn menu(row: usize, lune: &LuneEntity, cx: &App) -> Vec<Entry> {
    let Some(playlist) = lune.read(cx).browser().playlists().get(row) else {
        return Vec::new();
    };
    let (id, name) = (playlist.id, playlist.name.clone());
    let (rename_name, export_name) = (name.clone(), name.clone());
    let (rename_in, export_from, remove_from) = (lune.clone(), lune.clone(), lune.clone());
    vec![
        Entry::item("Rename…", move |window, cx| {
            let lune = rename_in.clone();
            Dialog::name(
                "Rename Playlist",
                &rename_name,
                move |name, _, cx| lune.update(cx, |lune| lune.rename_playlist(id, &name)),
                window,
                cx,
            );
        }),
        Entry::item("Export…", move |window, cx| {
            export(export_from.clone(), id, &export_name, window, cx);
        }),
        Entry::item("Delete…", move |window, cx| {
            let lune = remove_from.clone();
            Dialog::confirm(
                "Delete Playlist",
                format!("Delete “{name}”? Its tracks stay in your library."),
                "Delete",
                move |_, cx| lune.update(cx, |lune| lune.remove_playlist(id)),
                window,
                cx,
            );
        }),
    ]
}

/// Asks where, then writes playlist `id` there, saying how that went
/// unless it all went well.
fn export(lune: LuneEntity, id: ListId, name: &str, window: &mut Window, cx: &mut App) {
    let file = format!("{}.m3u8", name.replace(['/', '\\'], "-"));
    let chosen = cx.prompt_for_new_path(&music_folder(), Some(&file));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            cx.update(|window, cx| export_to(&lune, id, path, window, cx))
                .ok();
        })
        .detach();
}

/// Writes playlist `id` to `chosen`, or with the type added if the dialog
/// left it off. The dialog only asked about replacing a file under the
/// name without the type, so a file under the name with it is replaced
/// only once confirmed.
fn export_to(lune: &LuneEntity, id: ListId, chosen: PathBuf, window: &mut Window, cx: &mut App) {
    let Some(typed) = with_type(&chosen) else {
        return write(lune, id, &chosen, window, cx);
    };
    if !typed.exists() {
        return write(lune, id, &typed, window, cx);
    }
    let name = typed
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lune = lune.clone();
    Dialog::confirm(
        "Replace File?",
        format!("“{name}” already exists. Replace it?"),
        "Replace",
        move |window, cx| write(&lune, id, &typed, window, cx),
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
fn write(lune: &LuneEntity, id: ListId, path: &Path, window: &mut Window, cx: &mut App) {
    if let Some(message) = lune.read(cx).collection().export_playlist(id, path) {
        Dialog::notice("Export Playlist", message, window, cx);
    }
}

/// Asks for a playlist file, then makes a playlist of the library's tracks
/// it lists, shows it, and says how that went.
pub fn import(lune: LuneEntity, window: &mut Window, cx: &mut App) {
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
            cx.update(|window, cx| {
                let import = lune.update(cx, |lune| lune.import_playlist(&path));
                Dialog::notice("Import Playlist", import.message, window, cx);
            })
            .ok();
        })
        .detach();
}

/// Where Export starts: the platform's music folder, or else home.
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
