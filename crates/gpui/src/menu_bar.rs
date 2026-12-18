//! The menu bar drawn in the window, where gpui has no native one (Linux
//! and Windows): the menus `cx.set_menus` was given, as Qt Quick's MenuBar.

use std::time::{Duration, Instant};

use gpui::{
    App, Context, DismissEvent, Entity, Focusable, IntoElement, KeyBinding, OwnedMenuItem, Render,
    Subscription, Window, anchored, deferred, div, prelude::*, px,
};

use crate::menu::{Entry, PopupMenu};
use crate::theme::Theme;

#[derive(Default)]
pub struct MenuBar {
    /// The open menu, by position.
    open: Option<(usize, Entity<PopupMenu>, Subscription)>,
    /// When a menu last closed, so the click on its title that closed it
    /// doesn't open it again.
    closed: Option<(usize, Instant)>,
}

impl MenuBar {
    fn open(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = cx.get_menus().and_then(|menus| menus.into_iter().nth(i)) else {
            return;
        };
        let entries = entries(menu.items, window);
        let menu = cx.new(|cx| PopupMenu::new(entries, cx));
        let previous = window.focused(cx);
        let closed = cx.subscribe_in(
            &menu,
            window,
            move |bar, _, _: &DismissEvent, window, cx| {
                if let Some((i, ..)) = bar.open.take() {
                    bar.closed = Some((i, Instant::now()));
                }
                if let Some(previous) = &previous {
                    window.focus(previous, cx);
                }
                cx.notify();
            },
        );
        window.focus(&menu.focus_handle(cx), cx);
        self.open = Some((i, menu, closed));
        cx.notify();
    }
}

/// The menu's items, which dispatch their actions to the focused element.
fn entries(items: Vec<OwnedMenuItem>, window: &Window) -> Vec<Entry> {
    items
        .into_iter()
        .filter_map(|item| match item {
            OwnedMenuItem::Separator => Some(Entry::Separator),
            OwnedMenuItem::Submenu(menu) => {
                Some(Entry::submenu(menu.name, entries(menu.items, window)).disabled(menu.disabled))
            }
            OwnedMenuItem::Action {
                name,
                action,
                checked,
                disabled,
                ..
            } => {
                let shortcut = window
                    .highest_precedence_binding_for_action(action.as_ref())
                    .map(|binding| shortcut_text(&binding));
                Some(
                    Entry::item(name, move |window, cx| {
                        window.dispatch_action(action.boxed_clone(), cx);
                    })
                    .checked(checked)
                    .disabled(disabled)
                    .shortcut(shortcut),
                )
            }
            OwnedMenuItem::SystemMenu(_) => None,
        })
        .collect()
}

/// A binding as menus show it on Linux and Windows, such as "Ctrl+Q".
pub fn shortcut_text(binding: &KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|keystroke| {
            let m = keystroke.modifiers();
            let mut parts = Vec::new();
            for (on, name) in [
                (m.control, "Ctrl"),
                (m.alt, "Alt"),
                (m.shift, "Shift"),
                (m.platform, "Super"),
            ] {
                if on {
                    parts.push(name.to_owned());
                }
            }
            let key = keystroke.key();
            parts.push(key[..1].to_uppercase() + &key[1..]);
            parts.join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Render for MenuBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let names: Vec<_> = cx
            .get_menus()
            .unwrap_or_default()
            .into_iter()
            .map(|menu| menu.name)
            .collect();
        let hover = theme.hover();
        let open = self.open.as_ref().map(|(i, menu, _)| (*i, menu.clone()));
        div()
            .flex()
            .items_center()
            .px(px(2.))
            .bg(theme.window)
            .children(names.into_iter().enumerate().map(|(i, name)| {
                let menu = open
                    .as_ref()
                    .filter(|(open, _)| *open == i)
                    .map(|(_, menu)| menu.clone());
                div()
                    .id(("menu", i))
                    .relative()
                    .px(px(8.))
                    .py(px(4.))
                    .cursor_default()
                    .when(menu.is_some(), |t| t.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .child(name)
                    .on_click(cx.listener(move |bar, _, window, cx| {
                        let just_closed = bar.closed.take().is_some_and(|(closed, at)| {
                            closed == i && at.elapsed() < Duration::from_millis(300)
                        });
                        if !just_closed {
                            bar.open(i, window, cx);
                        }
                    }))
                    // Once one menu is open, pointing at another opens that one.
                    .on_hover(cx.listener(move |bar, hovered, window, cx| {
                        if *hovered && bar.open.as_ref().is_some_and(|(open, ..)| *open != i) {
                            bar.open(i, window, cx);
                        }
                    }))
                    .children(menu.map(|menu| {
                        div()
                            .absolute()
                            .left_0()
                            .top_full()
                            .child(deferred(anchored().child(menu)).priority(2))
                    }))
            }))
    }
}

/// Whether this platform needs the menu bar drawn in the window.
pub fn drawn(_: &App) -> bool {
    !cfg!(target_os = "macos")
}
