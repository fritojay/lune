//! Ordered lists of track ids, stored by list id. The same track can appear
//! more than once. Items aren't tied to `tracks`, so rescans never change
//! them; deleting a track takes it out of the playlists ([`forget_tracks`]).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use rusqlite::{Connection, Transaction, named_params};
use serde::{Deserialize, Serialize};

use crate::{Gains, Result, TrackRef, normalize};

/// Shown and parsed as its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ListId(i64);

impl fmt::Display for ListId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ListId {
    type Err = std::num::ParseIntError;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: ListId,
    pub name: String,
    /// In order. A track that goes missing stays; one that is deleted leaves.
    pub track_ids: Vec<i64>,
}

impl Playlist {
    /// `playlists` ordered by name, ignoring case, then by id.
    pub fn by_name(playlists: &[Self]) -> Vec<&Self> {
        let mut sorted: Vec<(String, &Self)> = playlists
            .iter()
            .map(|p| (normalize::key(&p.name), p))
            .collect();
        sorted.sort_by(|(a, p), (b, q)| a.cmp(b).then(p.id.0.cmp(&q.id.0)));
        sorted.into_iter().map(|(_, p)| p).collect()
    }

    pub fn remove(&mut self, positions: &[usize]) {
        let remove: HashSet<usize> = positions.iter().copied().collect();
        self.track_ids = std::mem::take(&mut self.track_ids)
            .into_iter()
            .enumerate()
            .filter(|(position, _)| !remove.contains(position))
            .map(|(_, id)| id)
            .collect();
    }

    /// Moves the tracks at `positions`, keeping their order, so they sit
    /// before the track that was at `to`, or at the end when `to` is past it.
    pub fn move_to(&mut self, positions: &[usize], to: usize) {
        let moving: HashSet<usize> = positions.iter().copied().collect();
        move_picked(
            &mut self.track_ids,
            |position, _| moving.contains(&position),
            to,
        );
    }

    /// `id` while it is one of `playlists`, else the first of them by name.
    pub fn existing_or_first(id: Option<ListId>, playlists: &[Self]) -> Option<ListId> {
        match id {
            Some(id) if playlists.iter().any(|p| p.id == id) => Some(id),
            _ => Self::by_name(playlists).first().map(|p| p.id),
        }
    }
}

impl ListId {
    /// Created by migration v12.
    pub(crate) const QUEUE: Self = Self(1);

    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// [`Playlist::move_to`] for any list, picking the items by index and value.
pub(crate) fn move_picked<T>(items: &mut Vec<T>, picked: impl Fn(usize, &T) -> bool, to: usize) {
    let to = to.min(items.len());
    let (moved, mut rest): (Vec<_>, Vec<_>) = std::mem::take(items)
        .into_iter()
        .enumerate()
        .partition(|(i, item)| picked(*i, item));
    let at = to - moved.iter().filter(|(i, _)| *i < to).count();
    rest.splice(at..at, moved);
    *items = rest.into_iter().map(|(_, item)| item).collect();
}

/// Each item's track id, in order, with its track while the library still
/// holds it (`None` once it has been deleted).
pub(crate) fn load_items(conn: &Connection, id: ListId) -> Result<Vec<(i64, Option<TrackRef>)>> {
    let mut stmt = conn.prepare(
        "SELECT i.track_id, t.path,
                t.rg_track_gain, t.rg_track_peak, t.rg_album_gain, t.rg_album_peak
         FROM list_items i LEFT JOIN tracks t ON t.id = i.track_id
         WHERE i.list_id = :list_id
         ORDER BY i.position",
    )?;
    let rows = stmt.query_map(named_params! { ":list_id": id.0 }, |row| {
        let id = row.get::<_, i64>("track_id")?;
        let Some(path) = row.get::<_, Option<String>>("path")? else {
            return Ok((id, None));
        };
        let replaygain = Gains {
            track_gain: row.get("rg_track_gain")?,
            track_peak: row.get("rg_track_peak")?,
            album_gain: row.get("rg_album_gain")?,
            album_peak: row.get("rg_album_peak")?,
        };
        Ok((
            id,
            Some(TrackRef {
                id,
                path: PathBuf::from(path),
                replaygain,
            }),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every playlist, oldest first.
pub(crate) fn load_playlists(conn: &Connection) -> Result<Vec<Playlist>> {
    let mut stmt = conn.prepare(
        "SELECT l.id, l.name, i.track_id
         FROM lists l LEFT JOIN list_items i ON i.list_id = l.id
         WHERE l.kind = 'playlist'
         ORDER BY l.created_ns, l.id, i.position",
    )?;
    let mut rows = stmt.query([])?;
    let mut playlists: Vec<Playlist> = Vec::new();
    while let Some(row) = rows.next()? {
        let id = ListId(row.get("id")?);
        if playlists.last().is_none_or(|last| last.id != id) {
            playlists.push(Playlist {
                id,
                name: row.get::<_, Option<String>>("name")?.unwrap_or_default(),
                track_ids: Vec::new(),
            });
        }
        if let (Some(playlist), Some(track_id)) =
            (playlists.last_mut(), row.get::<_, Option<i64>>("track_id")?)
        {
            playlist.track_ids.push(track_id);
        }
    }
    Ok(playlists)
}

/// Space left between the positions of neighboring items, so an item can be
/// saved between two others without moving either. Only the order of
/// positions means anything.
const GAP: i64 = 1 << 32;

/// Saves `track_ids` as the items of list `id`, in order. Only the items
/// that differ from what is stored are written: the stored items before the
/// first difference and after the last one keep their rows.
pub(crate) fn save_items(tx: &Transaction, id: ListId, track_ids: &[i64]) -> Result<()> {
    let stored = stored_items(tx, id)?;
    let same_start = stored
        .iter()
        .zip(track_ids)
        .take_while(|((_, stored), new)| stored == *new)
        .count();
    let same_end = stored[same_start..]
        .iter()
        .rev()
        .zip(track_ids[same_start..].iter().rev())
        .take_while(|((_, stored), new)| stored == *new)
        .count();
    let gone = &stored[same_start..stored.len() - same_end];
    let added = &track_ids[same_start..track_ids.len() - same_end];
    let before = same_start.checked_sub(1).map(|i| stored[i].0);
    let after = stored
        .get(stored.len() - same_end)
        .map(|(position, _)| *position);
    match positions_between(before, after, added.len()) {
        Some(positions) => {
            if let (Some((first, _)), Some((last, _))) = (gone.first(), gone.last()) {
                tx.prepare_cached(
                    "DELETE FROM list_items
                     WHERE list_id = :list_id AND position BETWEEN :first AND :last",
                )?
                .execute(named_params! { ":list_id": id.0, ":first": first, ":last": last })?;
            }
            insert_items(tx, id, positions.into_iter().zip(added.iter().copied()))
        }
        // No room left between the neighbors: every item gets a new position.
        None => {
            tx.prepare_cached("DELETE FROM list_items WHERE list_id = :list_id")?
                .execute(named_params! { ":list_id": id.0 })?;
            let positions = (0..).map(|i: i64| i.saturating_mul(GAP));
            insert_items(tx, id, positions.zip(track_ids.iter().copied()))
        }
    }
}

fn stored_items(tx: &Transaction, id: ListId) -> Result<Vec<(i64, i64)>> {
    let mut stmt = tx.prepare_cached(
        "SELECT position, track_id FROM list_items WHERE list_id = :list_id ORDER BY position",
    )?;
    let rows = stmt.query_map(named_params! { ":list_id": id.0 }, |row| {
        Ok((row.get("position")?, row.get("track_id")?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// `count` increasing positions strictly between `before` and `after` (no
/// bound when `None`), spread out so later saves can fit more between them.
/// `None` when they don't fit.
fn positions_between(before: Option<i64>, after: Option<i64>, count: usize) -> Option<Vec<i64>> {
    let count = i64::try_from(count).ok()?;
    let (start, step) = match (before, after) {
        (None, None) => (0, GAP),
        (Some(before), None) => (before.checked_add(GAP)?, GAP),
        (None, Some(after)) => (after.checked_sub(count.checked_mul(GAP)?)?, GAP),
        (Some(before), Some(after)) => {
            let step = after.checked_sub(before)? / count.checked_add(1)?;
            (before.checked_add(step)?, step)
        }
    };
    if step < 1 {
        return None;
    }
    (0..count)
        .map(|i| {
            i.checked_mul(step)
                .and_then(|offset| start.checked_add(offset))
        })
        .collect()
}

fn insert_items(
    tx: &Transaction,
    id: ListId,
    items: impl Iterator<Item = (i64, i64)>,
) -> Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO list_items (list_id, position, track_id)
         VALUES (:list_id, :position, :track_id)",
    )?;
    for (position, track_id) in items {
        insert.execute(named_params! {
            ":list_id": id.0,
            ":position": position,
            ":track_id": track_id,
        })?;
    }
    Ok(())
}

/// Takes `track_ids` out of every playlist. The queue is left alone: the app
/// saves its own copy of it, and [`crate::queue`] drops deleted tracks on load.
pub(crate) fn forget_tracks(tx: &Transaction, track_ids: &[i64]) -> Result<()> {
    if track_ids.is_empty() {
        return Ok(());
    }
    let forgotten: HashSet<i64> = track_ids.iter().copied().collect();
    // One pass, then deletes by key: list_items has no index on track_id.
    let items: Vec<(i64, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT i.list_id, i.position, i.track_id
             FROM list_items i JOIN lists l ON l.id = i.list_id
             WHERE l.kind = 'playlist'",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>("list_id")?,
                row.get::<_, i64>("position")?,
                row.get::<_, i64>("track_id")?,
            ))
        })?;
        let mut items = Vec::new();
        for row in rows {
            let (list_id, position, track_id) = row?;
            if forgotten.contains(&track_id) {
                items.push((list_id, position));
            }
        }
        items
    };
    let mut delete = tx.prepare_cached(
        "DELETE FROM list_items WHERE list_id = :list_id AND position = :position",
    )?;
    for (list_id, position) in items {
        delete.execute(named_params! { ":list_id": list_id, ":position": position })?;
    }
    Ok(())
}

/// An id no stored list has, of any kind.
pub(crate) fn unused_id(conn: &Connection) -> Result<ListId> {
    let largest: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM lists", [], |row| {
        row.get(0)
    })?;
    Ok(ListId(largest).next())
}

pub(crate) fn save_playlists(
    tx: &Transaction,
    saved: &[Playlist],
    playlists: &[Playlist],
) -> Result<()> {
    let kept: HashSet<ListId> = playlists.iter().map(|p| p.id).collect();
    let stored: Vec<i64> = tx
        .prepare("SELECT id FROM lists WHERE kind = 'playlist'")?
        .query_map([], |row| row.get("id"))?
        .collect::<rusqlite::Result<_>>()?;
    for id in stored.into_iter().map(ListId) {
        if !kept.contains(&id) {
            tx.execute(
                "DELETE FROM lists WHERE id = :id",
                named_params! { ":id": id.0 },
            )?;
        }
    }
    let mut upsert = tx.prepare(
        "INSERT INTO lists (id, kind, name, created_ns)
         VALUES (:id, 'playlist', :name, CAST(unixepoch('subsec') * 1000 AS INTEGER) * 1000000)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name WHERE kind = 'playlist'",
    )?;
    let saved: HashMap<ListId, &Playlist> = saved.iter().map(|p| (p.id, p)).collect();
    for playlist in playlists {
        let before = saved.get(&playlist.id).copied();
        if before == Some(playlist) {
            continue;
        }
        let written = upsert.execute(named_params! {
            ":id": playlist.id.0,
            ":name": playlist.name,
        })?;
        if written == 0 {
            tracing::error!(id = %playlist.id, "a playlist's id is another list's; it is not saved");
            continue;
        }
        if before.map(|p| &p.track_ids) != Some(&playlist.track_ids) {
            save_items(tx, playlist.id, &playlist.track_ids)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/lists_test.rs"]
mod tests;
