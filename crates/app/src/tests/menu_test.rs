use gpui::TestAppContext;

use super::*;

#[gpui::test]
fn shortcuts_of_any_width_start_at_the_same_place(cx: &mut TestAppContext) {
    let item = |name: &'static str, shortcut: Option<&str>| {
        Entry::item(name, |_, _| {}).shortcut(shortcut.map(str::to_owned))
    };
    let (_, cx) = cx.add_window_view(|_, cx| {
        let entries = vec![
            item("List", Some("Ctrl+1")),
            item("A longer name", Some("Ctrl+Right")),
            item("None", None),
        ];
        PopupMenu::new(entries, cx)
    });
    let narrow = cx.debug_bounds("shortcut Ctrl+1").unwrap();
    let wide = cx.debug_bounds("shortcut Ctrl+Right").unwrap();
    assert!(wide.size.width > gpui::px(24.), "the text has no width");
    assert_eq!(narrow.left(), wide.left());
    assert_eq!(narrow.right(), wide.right());
}
