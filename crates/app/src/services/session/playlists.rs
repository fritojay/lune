//! The playlists, and taking deleted tracks out of them and the queue. UI
//! thread only; edits are saved on the library writer ([`save`]).

use std::collections::HashSet;
use std::rc::Rc;

use lune_core::{ListId, Playlist, Queue, SlotId};

use super::queue::lock_queue;
use super::saves::{Save, save};
use super::{Change, UI, notify};

pub fn playlists() -> Rc<Vec<Playlist>> {
    UI.with_borrow(|ui| Rc::clone(&ui.playlists))
}

/// The playlists as stored, and an id no stored list has. Until this is
/// called, the playlists can't be edited: a save would replace the stored
/// ones with none.
pub fn load_playlists(playlists: Vec<Playlist>, unused_id: ListId) {
    UI.with_borrow_mut(|ui| ui.unused_playlist_id = Some(unused_id));
    set_playlists(playlists);
}

pub fn playlists_loaded() -> bool {
    UI.with_borrow(|ui| ui.unused_playlist_id.is_some())
}

fn set_playlists(playlists: Vec<Playlist>) {
    UI.with_borrow_mut(|ui| ui.playlists = Rc::new(playlists));
    notify(Change::Playlists);
}

/// Changes the playlists: the change shows now, and the DB is updated in
/// the background. Does nothing before they have loaded.
pub fn edit_playlists(edit: impl FnOnce(&mut Vec<Playlist>)) {
    if !playlists_loaded() {
        tracing::warn!("a playlist edit before the playlists loaded is dropped");
        return;
    }
    let mut playlists = Vec::clone(&playlists());
    edit(&mut playlists);
    save(Save::Playlists(playlists.clone()));
    set_playlists(playlists);
}

/// Makes a playlist and returns its id, or `None` before the playlists have
/// loaded.
pub fn create_playlist(name: String, track_ids: Vec<i64>) -> Option<ListId> {
    let id = UI.with_borrow_mut(|ui| {
        let id = ui.unused_playlist_id?;
        ui.unused_playlist_id = Some(id.next());
        Some(id)
    })?;
    edit_playlists(|playlists| {
        playlists.push(Playlist {
            id,
            name,
            track_ids,
        });
    });
    Some(id)
}

/// Takes tracks deleted from the library out of the playlists and the queue.
/// A playing track that is taken out plays on, and the one that took its
/// place follows, as when the user removes it.
pub fn forget_tracks(track_ids: &[i64]) {
    let deleted: HashSet<i64> = track_ids.iter().copied().collect();
    if playlists()
        .iter()
        .any(|p| p.track_ids.iter().any(|id| deleted.contains(id)))
    {
        edit_playlists(|playlists| {
            for playlist in playlists {
                playlist.track_ids.retain(|id| !deleted.contains(id));
            }
        });
    }
    let forgot = {
        let mut queue = lock_queue();
        let slots: Vec<SlotId> = queue
            .items()
            .iter()
            .filter(|item| deleted.contains(&item.track_id))
            .map(|item| item.slot)
            .collect();
        queue.remove(&slots);
        !slots.is_empty()
    };
    if forgot {
        notify(Change::QueueForgot);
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

/// [`Listed::of`] the playlists and queue as they are now.
pub fn listed(track_ids: &[i64]) -> Listed {
    Listed::of(track_ids, &playlists(), &lock_queue())
}
