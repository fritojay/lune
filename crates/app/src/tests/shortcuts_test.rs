use super::*;
use crate::menus::AlbumsAsGrid;

fn both(keys: &str) -> (String, String) {
    let binding = KeyBinding::new(keys, AlbumsAsGrid, None);
    (written(&binding, true), written(&binding, false))
}

#[test]
fn a_binding_is_written_as_each_platform_writes_it() {
    assert_eq!(both("ctrl-shift-f"), ("⌃⇧F".into(), "Ctrl+Shift+F".into()));
    assert_eq!(both("cmd-left"), ("⌘←".into(), "Super+Left".into()));
    assert_eq!(both("alt-down"), ("⌥↓".into(), "Alt+Down".into()));
    assert_eq!(both("escape"), ("Esc".into(), "Esc".into()));
    assert_eq!(both("enter"), ("Return".into(), "Return".into()));
}

#[test]
fn a_sequence_of_keystrokes_is_written_apart() {
    assert_eq!(
        both("ctrl-k ctrl-s"),
        ("⌃K ⌃S".into(), "Ctrl+K Ctrl+S".into())
    );
}
