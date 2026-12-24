//! The playlists by name, for the Playlists pane and the menus that add
//! tracks to one, and the edits made to them in the collection.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lune_core::{Catalog, ListId, MissingTrack, Playlist, Queue, Source, View, m3u};

use crate::services::changes::Change;
use crate::services::saves::Save;
use crate::state::collection::Collection;

#[derive(Default)]
pub struct Playlists {
    /// By name.
    playlists: Vec<Playlist>,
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

    pub fn iter(&self) -> impl Iterator<Item = &Playlist> {
        self.playlists.iter()
    }

    pub fn current_row(&self) -> Option<usize> {
        self.current_row
    }

    /// Lists `playlists`, while the main pane shows `source`.
    pub fn set(&mut self, playlists: &[Playlist], source: Source) {
        self.playlists = Playlist::by_name(playlists).into_iter().cloned().collect();
        self.show_current(source);
    }

    /// Follows the playlist the main pane shows.
    pub fn show_current(&mut self, source: Source) {
        self.current_row = match source {
            Source::Playlist { id: Some(id) } => self.playlists.iter().position(|p| p.id == id),
            _ => None,
        };
    }
}

/// What importing a playlist file did.
#[derive(Debug, PartialEq, Eq)]
pub struct Import {
    pub message: String,
    /// The playlist it made, if any.
    pub made: Option<ListId>,
}

/// The playlists, whose edits show at once and are saved in the background.
/// `Lune` makes the edits, as the browser follows them.
impl Collection {
    /// Does nothing before the playlists have loaded: a save would replace
    /// the stored ones with none.
    pub(crate) fn edit_playlists(&mut self, edit: impl FnOnce(&mut Vec<Playlist>)) {
        if !self.playlists_loaded() {
            tracing::warn!("a playlist edit before the playlists loaded is dropped");
            return;
        }
        edit(&mut self.playlists);
        self.services
            .saves
            .save(Save::Playlists(self.playlists.clone()));
        self.services.changes.add(Change::Playlists);
    }

    pub(crate) fn edit_playlist(&mut self, id: ListId, edit: impl FnOnce(&mut Playlist)) {
        self.edit_playlists(|playlists| {
            if let Some(playlist) = playlists.iter_mut().find(|p| p.id == id) {
                edit(playlist);
            }
        });
    }

    /// The new playlist's id; `None` when the name is blank or the playlists
    /// haven't loaded.
    pub(crate) fn create_playlist(&mut self, name: &str, track_ids: Vec<i64>) -> Option<ListId> {
        let name = playlist_name(name)?;
        let id = self.unused_playlist_id?;
        self.unused_playlist_id = Some(id.next());
        self.edit_playlists(|playlists| {
            playlists.push(Playlist {
                id,
                name,
                track_ids,
            });
        });
        Some(id)
    }

    pub(crate) fn rename_playlist(&mut self, id: ListId, name: &str) {
        if let Some(name) = playlist_name(name) {
            self.edit_playlist(id, |playlist| playlist.name = name);
        }
    }

    pub(crate) fn remove_playlist(&mut self, id: ListId) {
        self.edit_playlists(|playlists| playlists.retain(|p| p.id != id));
    }

    /// Takes `rows` of `view`, which shows playlist `id`, out of it.
    pub(crate) fn remove_from_playlist(&mut self, id: ListId, view: &View, rows: &[usize]) {
        self.edit_shown(id, view, |playlist, positions| {
            remove_rows(playlist, positions, rows);
        });
    }

    /// Moves `rows` of `view`, which shows playlist `id`, to before its row
    /// `to`.
    pub(crate) fn move_in_playlist(&mut self, id: ListId, view: &View, rows: &[usize], to: usize) {
        self.edit_shown(id, view, |playlist, positions| {
            move_rows(playlist, positions, rows, to);
        });
    }

    /// Edits playlist `id`, given the position in it of each row of `view`.
    fn edit_shown(
        &mut self,
        id: ListId,
        view: &View,
        edit: impl FnOnce(&mut Playlist, &[Option<usize>]),
    ) {
        let Some(catalog) = self.catalog() else {
            return;
        };
        self.edit_playlist(id, |playlist| {
            let positions = catalog.playlist_positions(view, &playlist.track_ids);
            edit(playlist, &positions);
        });
    }

    /// Takes tracks deleted from the library out of the playlists.
    pub(crate) fn forget_tracks(&mut self, deleted: &HashSet<i64>) {
        let listed = |playlist: &Playlist| playlist.track_ids.iter().any(|id| deleted.contains(id));
        if self.playlists.iter().any(listed) {
            self.edit_playlists(|playlists| {
                for playlist in playlists {
                    playlist.track_ids.retain(|id| !deleted.contains(id));
                }
            });
        }
    }

    /// Writes playlist `id` to `target`, and says how that went; `None` for
    /// an unknown playlist.
    pub fn export_playlist(&self, id: ListId, target: &Path) -> Option<String> {
        let playlist = self.playlist(id)?;
        let catalog = self.catalog();
        let (entries, gone) = export_entries(playlist, catalog.as_deref(), self.missing());
        Some(match lune_core::m3u::export(target, entries) {
            Ok(unwritable) => export_message(target, playlist.track_ids.len(), gone + unwritable),
            Err(err) => format!("Could not export “{}”: {err}", playlist.name),
        })
    }

    /// Makes a playlist of the library's tracks that the playlist file at
    /// `path` lists.
    pub(crate) fn import_playlist(&mut self, path: &Path) -> Import {
        let shown = path.display();
        let not_made = |message| Import {
            message,
            made: None,
        };
        let listed = match lune_core::m3u::read(path) {
            Ok(listed) => listed,
            Err(err) => return not_made(format!("Could not read “{shown}”: {err}")),
        };
        let found = import_ids(&listed, self.catalog().as_deref(), self.missing());
        let name = self.suggested_name(&imported_name(path));
        match import_outcome(&shown.to_string(), &name, listed.len(), found.len()) {
            Imported::Nothing(message) => not_made(message),
            Imported::Playlist(message) => match self.create_playlist(&name, found) {
                Some(id) => Import {
                    message,
                    made: Some(id),
                },
                None => not_made("The playlists haven't loaded yet.".to_owned()),
            },
        }
    }

    /// `base`, or else `base` numbered from 2, whichever no playlist has.
    pub fn suggested_name(&self, base: &str) -> String {
        numbered_name(base, self.playlists())
    }
}

/// Where some tracks are listed, to say what deleting them takes out.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listed {
    /// How many of the tracks are in a playlist, and in how many playlists.
    pub in_playlists: usize,
    pub playlists: usize,
    pub queued: usize,
}

impl Listed {
    pub fn of(track_ids: &[i64], playlists: &[Playlist], queue: &Queue) -> Self {
        let tracks: HashSet<i64> = track_ids.iter().copied().collect();
        let mut in_playlists = HashSet::new();
        let mut holding = 0;
        for playlist in playlists {
            let mut held = false;
            for &id in playlist.track_ids.iter().filter(|id| tracks.contains(id)) {
                in_playlists.insert(id);
                held = true;
            }
            holding += usize::from(held);
        }
        let queued: HashSet<i64> = queue
            .items()
            .iter()
            .map(|item| item.track_id)
            .filter(|id| tracks.contains(id))
            .collect();
        Self {
            in_playlists: in_playlists.len(),
            playlists: holding,
            queued: queued.len(),
        }
    }

    /// Whether deleting the tracks takes anything out of the queue or a playlist.
    pub fn any(&self) -> bool {
        self.in_playlists > 0 || self.queued > 0
    }

    /// What deleting the tracks takes them out of, if anything.
    pub fn summary(&self) -> Option<String> {
        let from_playlists = format!(
            "{} track(s) will be taken out of {} playlist(s)",
            self.in_playlists, self.playlists
        );
        match (self.in_playlists > 0, self.queued > 0) {
            (true, true) => Some(format!(
                "{from_playlists}, and {} out of the queue.",
                self.queued
            )),
            (true, false) => Some(format!("{from_playlists}.")),
            (false, true) => Some(format!(
                "{} track(s) will be taken out of the queue.",
                self.queued
            )),
            (false, false) => None,
        }
    }
}

/// Removes the tracks a view of `playlist` shows at `rows`, given each of
/// its rows' position (`Catalog::playlist_positions`).
fn remove_rows(playlist: &mut Playlist, positions: &[Option<usize>], rows: &[usize]) {
    playlist.remove(&picked(positions, rows));
}

/// Moves the tracks a view of `playlist` shows at `rows` to before its row
/// `to`, or to the end when `to` is past the last.
fn move_rows(playlist: &mut Playlist, positions: &[Option<usize>], rows: &[usize], to: usize) {
    let moving = picked(positions, rows);
    let to = positions
        .get(to)
        .copied()
        .flatten()
        .unwrap_or(playlist.track_ids.len());
    playlist.move_to(&moving, to);
}

fn picked(positions: &[Option<usize>], rows: &[usize]) -> Vec<usize> {
    rows.iter()
        .filter_map(|&row| positions.get(row).copied().flatten())
        .collect()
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

fn numbered_name(base: &str, playlists: &[Playlist]) -> String {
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
