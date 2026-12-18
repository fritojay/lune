//! What can be done with some rows of a track list, as `TrackMenu.qml`:
//! Play, Play Next, Add to Queue, Add to Playlist, and Go to Album. Play
//! and Go to Album use the first row.

use gpui::{App, Entity, Window};

use lune_ui::state::player::Player;
use lune_ui::state::playlists::Playlists;

use crate::filter_pane::FilterPane;
use crate::menu::Entry;
use crate::player_bar::PlayerBar;

/// The menu for `rows` (ascending) of list `source`, "view" or "queue".
pub fn entries(
    source: &'static str,
    rows: &[usize],
    player: &Entity<PlayerBar>,
    filters: &Entity<FilterPane>,
    cx: &App,
) -> Vec<Entry> {
    let rows: Vec<i32> = rows
        .iter()
        .map(|&row| i32::try_from(row).unwrap_or(i32::MAX))
        .collect();
    let Some(&first) = rows.first() else {
        return Vec::new();
    };
    let track_id = player.read(cx).player.track_id(source.to_owned(), first);
    let playlists: Vec<Entry> = Playlists::current()
        .into_iter()
        .map(|playlist| {
            let (rows, id) = (rows.clone(), playlist.id.to_string());
            Entry::item(
                playlist.name,
                on_player(player, move |player| {
                    player.add_to_playlist(source.to_owned(), rows.clone(), id.clone());
                }),
            )
        })
        .collect();
    let no_playlists = playlists.is_empty();
    let filters = filters.clone();
    let (next, queued) = (rows.clone(), rows);
    vec![
        Entry::item(
            "Play",
            on_player(player, move |player| player.play(source.to_owned(), first)),
        ),
        Entry::item(
            "Play Next",
            on_player(player, move |player| {
                player.play_next(source.to_owned(), next.clone());
            }),
        ),
        Entry::item(
            "Add to Queue",
            on_player(player, move |player| {
                player.add_to_queue(source.to_owned(), queued.clone());
            }),
        ),
        Entry::submenu("Add to Playlist", playlists).disabled(no_playlists),
        Entry::Separator,
        Entry::item("Go to Album", move |_, cx| {
            if let Some(id) = track_id {
                filters.update(cx, |filters, cx| filters.show_album(id, cx));
            }
        })
        .disabled(track_id.is_none()),
    ]
}

/// A menu action on the player, which then redraws its bar.
pub fn on_player(
    player: &Entity<PlayerBar>,
    act: impl Fn(&mut Player) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let player = player.clone();
    move |_, cx| {
        player.update(cx, |bar, cx| {
            act(&mut bar.player);
            cx.notify();
        });
    }
}
