//! The window's keyboard shortcuts, and
//! the list Help > Keyboard Shortcuts shows.

use gpui::{Action, App, KeyBinding, SharedString, Window};

use crate::dialog::Dialog;
use crate::menus::{AlbumsAsGrid, AlbumsAsList, ShowPreferences};
use crate::window::FocusSearch;

gpui::actions!(
    lune,
    [
        PlayPause,
        SeekBack,
        SeekForward,
        PreviousTrack,
        NextTrack,
        SelectAllTracks,
        ShowProperties,
        ShowShortcuts
    ]
);

/// Not while typing, where the keys edit the text, nor over a dialog or
/// a menu, which take them.
const OUTSIDE_TEXT: &str = "!EditableText && !Dialog && !PopupMenu";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("space", PlayPause, Some(OUTSIDE_TEXT)),
        KeyBinding::new("left", SeekBack, Some(OUTSIDE_TEXT)),
        KeyBinding::new("right", SeekForward, Some(OUTSIDE_TEXT)),
        KeyBinding::new("secondary-left", PreviousTrack, Some(OUTSIDE_TEXT)),
        KeyBinding::new("secondary-right", NextTrack, Some(OUTSIDE_TEXT)),
        KeyBinding::new("secondary-a", SelectAllTracks, Some(OUTSIDE_TEXT)),
        // Cmd+I on macOS, Get Info there.
        KeyBinding::new("secondary-i", ShowProperties, None),
    ]);
}

/// Shows the shortcuts, each with the keys this platform binds.
pub fn show(window: &mut Window, cx: &mut App) {
    // From the keymap, not the focus: whatever had it then, all show.
    let keymap = cx.key_bindings();
    let keys = |action: &dyn Action| {
        keymap
            .borrow()
            .bindings_for_action(action)
            .next_back()
            .map(key_text)
            .unwrap_or_default()
    };
    let rows: Vec<(String, &str)> = vec![
        (keys(&PlayPause), "Play or pause"),
        (keys(&SeekBack), "Back 5 seconds"),
        (keys(&SeekForward), "Forward 5 seconds"),
        (keys(&PreviousTrack), "Previous track"),
        (keys(&NextTrack), "Next track"),
        (keys(&FocusSearch), "Search"),
        (
            keys(&SelectAllTracks),
            "Select all tracks (the open album's in the grid)",
        ),
        (keys(&ShowProperties), "Properties of the selected track"),
        ("Esc".into(), "Clear the search (while typing in it)"),
        (
            "Up / Down".into(),
            "Previous or next entry in the filter list",
        ),
        (
            "Up / Down".into(),
            "Change the volume (while its slider is open)",
        ),
        ("Esc".into(), "Close the volume slider"),
        (keys(&AlbumsAsList), "Show albums as a list"),
        (keys(&AlbumsAsGrid), "Show albums as a grid"),
        (keys(&ShowPreferences), "Preferences"),
    ];
    let rows = rows
        .into_iter()
        .filter(|(keys, _)| !keys.is_empty())
        .map(|(keys, what)| (SharedString::from(keys), SharedString::from(what)))
        .collect();
    Dialog::table("Keyboard Shortcuts", rows, window, cx);
}

/// A binding as this platform writes it: "⌘←" on macOS, "Ctrl+Left"
/// elsewhere.
pub fn key_text(binding: &KeyBinding) -> String {
    written(binding, cfg!(target_os = "macos"))
}

fn written(binding: &KeyBinding, mac: bool) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|keystroke| {
            let m = keystroke.modifiers();
            let names: [(bool, &str, &str); 4] = [
                (m.control, "⌃", "Ctrl"),
                (m.alt, "⌥", "Alt"),
                (m.shift, "⇧", "Shift"),
                (m.platform, "⌘", "Super"),
            ];
            let mut parts: Vec<String> = names
                .iter()
                .filter(|(on, ..)| *on)
                .map(|(_, symbol, name)| if mac { symbol } else { name }.to_string())
                .collect();
            parts.push(key_name(keystroke.key(), mac));
            parts.join(if mac { "" } else { "+" })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_name(key: &str, mac: bool) -> String {
    let symbol = match key {
        "left" => Some("←"),
        "right" => Some("→"),
        "up" => Some("↑"),
        "down" => Some("↓"),
        _ => None,
    };
    match (symbol, key) {
        (Some(symbol), _) if mac => symbol.to_owned(),
        (_, "escape") => "Esc".to_owned(),
        (_, "enter") => "Return".to_owned(),
        _ => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

#[cfg(test)]
#[path = "tests/shortcuts_test.rs"]
mod tests;
