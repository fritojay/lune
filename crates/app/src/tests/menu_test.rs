use std::cell::Cell;

use gpui::{Modifiers, TestAppContext, point};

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

/// Leaves the menu its own size, which a window's root view doesn't have.
struct Host(Entity<PopupMenu>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().flex().items_start().child(self.0.clone())
    }
}

#[gpui::test]
fn many_choices_stay_in_a_short_menu_scrolled_to_the_checked_one(cx: &mut TestAppContext) {
    thread_local!(static PICKED: Cell<Option<usize>> = const { Cell::new(None) });
    for (count, checked) in [(1, 0), (5, 4), (500, 0), (500, 250), (500, 499)] {
        let (host, cx) = cx.add_window_view(|_, cx| {
            let entries = (0..count)
                .map(|i| {
                    Entry::item(format!("Choice {i}"), move |_, _| PICKED.set(Some(i)))
                        .checked(i == checked)
                })
                .collect();
            Host(cx.new(|cx| PopupMenu::choices(entries, px(300.), cx)))
        });
        cx.run_until_parked();
        let menu = host.read_with(cx, |host, _| host.0.clone());
        let (panel, top) = menu.read_with(cx, |menu, _| {
            let scroll = &menu.choices.as_ref().unwrap().scroll;
            let top = -scroll.0.borrow().base_handle.offset().y;
            (menu.drawn.borrow()[0], top)
        });
        let shown = count.min(MAX_CHOICES) as f32 * ROW_HEIGHT;
        // Recorded inside the panel's border.
        assert!(panel.size.width >= px(298.), "{count}: {panel:?}");
        assert!(panel.size.height >= px(shown), "{count}: {panel:?}");
        assert!(panel.size.height <= px(shown + 10.), "{count}: {panel:?}");
        let row = px(checked as f32 * ROW_HEIGHT);
        assert!(top <= row, "{checked} of {count} is above: {top:?}");
        assert!(
            row + px(ROW_HEIGHT) <= top + px(shown),
            "{checked} of {count} is below: {top:?}"
        );
        // Beside the text, clear of the scroll bar.
        let beside = point(
            panel.right() - px(30.),
            panel.top() + px(4.) + row - top + px(ROW_HEIGHT / 2.),
        );
        cx.simulate_click(beside, Modifiers::default());
        assert_eq!(PICKED.take(), Some(checked), "{checked} of {count}");
    }
}

#[gpui::test]
fn choices_widen_to_the_longest_name_wherever_it_is(cx: &mut TestAppContext) {
    let long = "A long name ".repeat(10);
    let width = |names: Vec<String>, cx: &mut TestAppContext| {
        let (host, cx) = cx.add_window_view(|_, cx| {
            let entries = names
                .into_iter()
                .map(|name| Entry::item(name, |_, _| {}))
                .collect();
            Host(cx.new(|cx| PopupMenu::choices(entries, px(300.), cx)))
        });
        cx.run_until_parked();
        let menu = host.read_with(cx, |host, _| host.0.clone());
        menu.read_with(cx, |menu, _| menu.drawn.borrow()[0].size.width)
    };
    let alone = width(vec![long.clone()], cx);
    assert!(alone > px(600.), "{alone:?}");
    for at in [0, 25, 49] {
        let mut names = vec!["Short".to_owned(); 50];
        names[at] = long.clone();
        assert_eq!(width(names, cx), alone, "at {at}");
    }
}
