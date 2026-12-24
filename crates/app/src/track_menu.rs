//! What can be done with some rows of a track list:
//! Play, Play Next, Add to Queue, Add to Playlist, Go to Album, and
//! Properties. Play, Go to Album, and Properties use the first row.

use gpui::{App, Window};

use lune_ui::lune::Lune;
use lune_ui::services::selection::TrackSource;
use lune_ui::state::properties::Selected;
use lune_ui::state::track_selection::TrackSelection;

use crate::lune::LuneEntity;
use crate::menu::Entry;
use crate::playlists;
use crate::properties;

/// The menu for `rows` (ascending) of `source`.
pub fn entries(source: TrackSource, rows: &[usize], entity: &LuneEntity, cx: &App) -> Vec<Entry> {
    let Some(&first) = rows.first() else {
        return Vec::new();
    };
    let rows = rows.to_vec();
    let lune = entity.read(cx);
    let track_id = lune.track_id(source, first);
    let playlists: Vec<Entry> = lune
        .browser()
        .playlists()
        .iter()
        .map(|playlist| {
            let (rows, id) = (rows.clone(), playlist.id);
            Entry::item(
                playlist.name.clone(),
                on_lune(entity, move |lune| {
                    lune.add_to_playlist(source, &rows, id);
                }),
            )
        })
        .collect();
    let track_ids = lune.track_ids(source, &rows);
    let create_in = entity.clone();
    let mut add_to_playlist = vec![
        Entry::item("New Playlist…", move |window, cx| {
            // The tracks the menu was for, as they were when it opened.
            playlists::create(&create_in, track_ids.clone(), false, window, cx);
        })
        .disabled(!lune.collection().playlists_loaded()),
    ];
    if !playlists.is_empty() {
        add_to_playlist.push(Entry::Separator);
        add_to_playlist.extend(playlists);
    }
    let (album_in, properties_in) = (entity.clone(), entity.clone());
    let (next, queued) = (rows.clone(), rows);
    vec![
        Entry::item(
            "Play",
            on_lune(entity, move |lune| lune.play(source, first)),
        ),
        Entry::item(
            "Play Next",
            on_lune(entity, move |lune| {
                lune.play_next(source, &next);
            }),
        ),
        Entry::item(
            "Add to Queue",
            on_lune(entity, move |lune| {
                lune.add_to_queue(source, &queued);
            }),
        ),
        Entry::submenu("Add to Playlist", add_to_playlist),
        Entry::Separator,
        Entry::item("Go to Album", move |_, cx| {
            if let Some(id) = track_id {
                album_in.update(cx, |lune| lune.show_album(id));
            }
        })
        .disabled(track_id.is_none()),
        Entry::item("Properties…", move |window, cx| {
            if let Some(id) = track_id {
                properties::show(&properties_in, id, window, cx);
            }
        })
        .disabled(track_id.is_none()),
    ]
}

/// `selection`'s first track in `source`, for Ctrl+I.
pub fn selected(
    source: TrackSource,
    selection: &TrackSelection,
    lune: &LuneEntity,
    cx: &App,
) -> Selected {
    Selected {
        track_id: selection
            .rows()
            .rows()
            .next()
            .and_then(|row| lune.read(cx).track_id(source, row)),
        selected_at: selection.selected_at(),
    }
}

/// A menu action on `lune`.
pub fn on_lune(
    lune: &LuneEntity,
    act: impl Fn(&mut Lune) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let lune = lune.clone();
    move |_, cx| lune.update(cx, &act)
}
