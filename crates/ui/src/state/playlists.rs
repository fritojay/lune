//! The playlists by name, for the Playlists pane and the menus that add
//! tracks to one, and the edits made to them there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lune_core::{Catalog, ListId, MissingTrack, Playlist, Source, m3u};

use crate::services::session;

// Playlists go by their `ListId` as text.
#[derive(Default)]
pub struct Playlists {
    /// By name.
    playlists: Vec<Playlist>,
    loaded: bool,
    /// The row of the playlist the main pane shows.
    current_row: Option<usize>,
}

impl Playlists {
    pub fn len(&self) -> usize {
        self.playlists.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, row: usize) -> Option<&Playlist> {
        self.playlists.get(row)
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn current_row(&self) -> Option<usize> {
        self.current_row
    }

    /// The session's playlists as they are now. Shown with [`Self::set`].
    pub fn current() -> Vec<Playlist> {
        Playlist::by_name(&session::playlists())
            .into_iter()
            .cloned()
            .collect()
    }

    pub fn set(&mut self, playlists: Vec<Playlist>) {
        self.playlists = playlists;
        self.loaded = session::playlists_loaded();
        self.show_current();
    }

    /// Follows the playlist the main pane shows.
    pub fn show_current(&mut self) {
        self.current_row = match session::browse().source {
            Source::Playlist { id: Some(id) } => self.playlists.iter().position(|p| p.id == id),
            _ => None,
        };
    }

    /// The id of the playlist at `row` to show, unless it is shown already.
    pub fn select(&self, row: usize) -> Option<String> {
        if Some(row) == self.current_row {
            return None;
        }
        self.id_at(row)
    }

    pub fn id_at(&self, row: usize) -> Option<String> {
        self.get(row).map(|p| p.id.to_string())
    }

    pub fn name_at(&self, row: usize) -> Option<&str> {
        self.get(row).map(|p| p.name.as_str())
    }

    /// The new playlist's id; `None` when the name is blank or the
    /// playlists haven't loaded.
    pub fn create(&self, name: &str, track_ids: Vec<i64>) -> Option<String> {
        let name = playlist_name(name)?;
        session::create_playlist(name, track_ids).map(|id| id.to_string())
    }

    pub fn rename(&self, id: &str, name: &str) {
        let (Some(id), Some(name)) = (list_id(id), playlist_name(name)) else {
            return;
        };
        session::edit_playlists(|playlists| {
            if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
                playlist.name = name;
            }
        });
    }

    pub fn remove(&self, id: &str) {
        let Some(id) = list_id(id) else {
            return;
        };
        session::edit_playlists(|playlists| playlists.retain(|p| p.id != id));
    }

    /// Takes the main pane's `rows` out of the playlist it shows.
    pub fn remove_tracks(&self, rows: Vec<i32>) {
        edit_shown(|playlist, positions| remove_rows(playlist, positions, rows));
    }

    /// Moves the main pane's `rows` to before its row `to` in the playlist
    /// it shows.
    pub fn move_tracks(&self, rows: Vec<i32>, to: i32) {
        edit_shown(|playlist, positions| move_rows(playlist, positions, rows, to));
    }

    /// Writes playlist `id` to `target`, and says how that went; empty for
    /// an unknown playlist.
    pub fn export(&self, id: &str, target: &Path) -> String {
        let Some(id) = list_id(id) else {
            return String::new();
        };
        let playlists = session::playlists();
        let Some(playlist) = playlists.iter().find(|p| p.id == id) else {
            return String::new();
        };
        let catalog = session::catalog();
        let missing = session::missing();
        let (entries, gone) = export_entries(playlist, catalog.as_deref(), &missing);
        match lune_core::m3u::export(target, entries) {
            Ok(unwritable) => export_message(target, playlist.track_ids.len(), gone + unwritable),
            Err(err) => format!("Could not export “{}”: {err}", playlist.name),
        }
    }

    /// Makes a playlist of the library's tracks that the playlist file at
    /// `path` lists. Says how that went, and gives the new playlist's id.
    pub fn import(&self, path: &Path) -> (String, Option<String>) {
        let shown = path.display();
        let listed = match lune_core::m3u::read(path) {
            Ok(listed) => listed,
            Err(err) => return (format!("Could not read “{shown}”: {err}"), None),
        };
        let catalog = session::catalog();
        let found = import_ids(&listed, catalog.as_deref(), &session::missing());
        let name = suggested_name(&imported_name(path), &session::playlists());
        match import_outcome(&shown.to_string(), &name, listed.len(), found.len()) {
            Imported::Nothing(message) => (message, None),
            Imported::Playlist(message) => match session::create_playlist(name, found) {
                Some(id) => (message, Some(id.to_string())),
                None => ("The playlists haven't loaded yet.".to_owned(), None),
            },
        }
    }

    /// `base`, or else `base` numbered from 2, whichever no playlist has.
    pub fn suggested_name(&self, base: &str) -> String {
        suggested_name(base, &self.playlists)
    }
}

/// Edits the playlist the main pane shows, given each of its rows' position
/// in the playlist.
fn edit_shown(edit: impl FnOnce(&mut Playlist, &[Option<usize>])) {
    let (Source::Playlist { id: Some(id) }, Some(catalog)) =
        (session::browse().source, session::catalog())
    else {
        return;
    };
    let view = session::view();
    session::edit_playlists(|playlists| {
        if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
            let positions = catalog.playlist_positions(&view, &playlist.track_ids);
            edit(playlist, &positions);
        }
    });
}

/// Removes the tracks a view of `playlist` shows at `rows`, given each of
/// its rows' position (`Catalog::playlist_positions`).
fn remove_rows(
    playlist: &mut Playlist,
    positions: &[Option<usize>],
    rows: impl IntoIterator<Item = i32>,
) {
    playlist.remove(&picked(positions, rows));
}

/// Moves the tracks a view of `playlist` shows at `rows` to before its row
/// `to`, or to the end when `to` is past the last.
fn move_rows(
    playlist: &mut Playlist,
    positions: &[Option<usize>],
    rows: impl IntoIterator<Item = i32>,
    to: i32,
) {
    let moving = picked(positions, rows);
    let to = usize::try_from(to)
        .ok()
        .and_then(|row| positions.get(row).copied().flatten())
        .unwrap_or(playlist.track_ids.len());
    playlist.move_to(&moving, to);
}

fn picked(positions: &[Option<usize>], rows: impl IntoIterator<Item = i32>) -> Vec<usize> {
    rows.into_iter()
        .filter_map(|row| usize::try_from(row).ok())
        .filter_map(|row| positions.get(row).copied().flatten())
        .collect()
}

fn list_id(id: &str) -> Option<ListId> {
    id.parse().ok()
}

/// Trimmed; `None` when that leaves nothing.
fn playlist_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// What exporting `playlist` writes, in order: each track's file, length
/// and label, missing ones included. Also how many were left out because
/// the library no longer has them.
fn export_entries<'a>(
    playlist: &Playlist,
    catalog: Option<&'a Catalog>,
    missing: &'a [MissingTrack],
) -> (Vec<m3u::Entry<'a>>, usize) {
    let missing: HashMap<i64, &MissingTrack> = missing.iter().map(|t| (t.id, t)).collect();
    let mut entries = Vec::with_capacity(playlist.track_ids.len());
    let mut gone = 0;
    for id in &playlist.track_ids {
        if let Some(track) = catalog.and_then(|c| c.by_id(*id)) {
            entries.push(m3u::Entry {
                path: &track.path,
                duration_ms: Some(track.duration_ms),
                artist: track.artist.as_deref(),
                title: &track.title,
            });
        } else if let Some(track) = missing.get(id) {
            entries.push(m3u::Entry {
                path: &track.path,
                duration_ms: None,
                artist: track.artist.as_deref(),
                title: &track.title,
            });
        } else {
            gone += 1;
        }
    }
    (entries, gone)
}

fn export_message(target: &Path, tracks: usize, left_out: usize) -> String {
    let target = target.display();
    if left_out == 0 {
        return format!("Exported {tracks} track(s) to “{target}”.");
    }
    format!(
        "Exported {} of {tracks} track(s) to “{target}”. {left_out} weren't: they have left \
         the library, or their file name can't be saved in a playlist file.",
        tracks - left_out.min(tracks)
    )
}

#[derive(Debug, PartialEq, Eq)]
enum Imported {
    Nothing(String),
    Playlist(String),
}

/// What importing playlist file `file`, which lists `listed` tracks of
/// which `found` are in the library, does as playlist `name`. Nothing is made
/// when no track was found.
fn import_outcome(file: &str, name: &str, listed: usize, found: usize) -> Imported {
    if listed == 0 {
        Imported::Nothing(format!("“{file}” lists no tracks."))
    } else if found == 0 {
        Imported::Nothing(format!(
            "None of the {listed} track(s) “{file}” lists are in your library."
        ))
    } else {
        Imported::Playlist(format!(
            "Imported “{name}”: {found} of {listed} track(s) found."
        ))
    }
}

/// The library tracks, present or missing, at `paths`, in order: by the
/// path as stored, or else with links resolved, as scans store paths.
/// Paths no track has are left out.
fn import_ids(paths: &[PathBuf], catalog: Option<&Catalog>, missing: &[MissingTrack]) -> Vec<i64> {
    let present = catalog
        .into_iter()
        .flat_map(|c| (0..c.len()).filter_map(|i| c.track(i)))
        .map(|t| (t.path.as_path(), t.id));
    let by_path: HashMap<&Path, i64> = present
        .chain(missing.iter().map(|t| (t.path.as_path(), t.id)))
        .collect();
    paths
        .iter()
        .filter_map(|path| {
            by_path.get(path.as_path()).copied().or_else(|| {
                if names_another_machine(path) {
                    return None;
                }
                let resolved = std::fs::canonicalize(path).ok()?;
                by_path.get(resolved.as_path()).copied()
            })
        })
        .collect()
}

/// Whether `path` starts with two separators, as Windows network and device
/// paths do (`\\host\share`, `//host/share`, `\\?\…`, `\\.\…`). Resolving one
/// connects to that host and signs in as the user, so a playlist file from
/// anywhere could make the app send the user's credentials to a server it
/// names. Checked as text: Windows reads `//host` as a network path where
/// `Path`'s prefix parsing may not.
fn names_another_machine(path: &Path) -> bool {
    let text = path.as_os_str().to_string_lossy();
    let separator = |c: char| c == '\\' || c == '/';
    // The first character is ASCII when it is a separator, so slicing after it is safe.
    cfg!(windows) && text.starts_with(separator) && text[1..].starts_with(separator)
}

fn imported_name(file: &Path) -> String {
    file.file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Imported Playlist".to_owned())
}

fn suggested_name(base: &str, playlists: &[Playlist]) -> String {
    let taken = |name: &str| playlists.iter().any(|p| p.name == name);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "../tests/state/playlists_test.rs"]
mod tests;
