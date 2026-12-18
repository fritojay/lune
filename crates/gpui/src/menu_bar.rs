//! The menu bar drawn in the window, where gpui has no native one (Linux
//! and Windows): the menus `cx.set_menus` was given, as Qt Quick's MenuBar.

use gpui::{
    App, Context, IntoElement, KeyBinding, OwnedMenu, OwnedMenuItem, Render, SharedString, Window,
    anchored, deferred, div, point, prelude::*, px,
};

use crate::theme::Theme;

#[derive(Default)]
pub struct MenuBar {
    /// The open menu, by position.
    open: Option<usize>,
    /// Its open submenu, by item position.
    submenu: Option<usize>,
}

impl MenuBar {
    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        self.submenu = None;
        cx.notify();
    }

    fn panel(
        &self,
        items: &[OwnedMenuItem],
        top_level: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut panel = div()
            .min_w(px(180.))
            .py(px(4.))
            .bg(theme.base)
            // Not the highlighted text of the item a submenu opens from.
            .text_color(theme.text)
            .border_1()
            .border_color(theme.border)
            .rounded_sm()
            .shadow_md()
            // Nothing under a menu takes the pointer.
            .occlude()
            .flex()
            .flex_col();
        for (i, item) in items.iter().enumerate() {
            panel = match item {
                OwnedMenuItem::Separator => {
                    panel.child(div().my(px(4.)).h(px(1.)).bg(theme.border))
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
                    let row = row(i, name.clone().into(), *checked, shortcut, *disabled, theme);
                    let row = if *disabled {
                        row
                    } else {
                        let action = action.boxed_clone();
                        row.on_click(cx.listener(move |bar, _, window, cx| {
                            bar.close(cx);
                            window.dispatch_action(action.boxed_clone(), cx);
                        }))
                    };
                    panel.child(row.when(top_level, |row| {
                        row.on_hover(cx.listener(|bar, hovered, _, cx| {
                            if *hovered {
                                bar.submenu = None;
                                cx.notify();
                            }
                        }))
                    }))
                }
                OwnedMenuItem::Submenu(menu) => {
                    let open = top_level && self.submenu == Some(i);
                    let row = row(i, menu.name.clone(), false, None, menu.disabled, theme)
                        .relative()
                        .when(open, |row| row.bg(theme.hover()))
                        .child(div().absolute().right(px(8.)).child("›"))
                        .on_hover(cx.listener(move |bar, hovered, _, cx| {
                            if *hovered {
                                bar.submenu = Some(i);
                                cx.notify();
                            }
                        }))
                        .when(open, |row| {
                            row.child(div().absolute().left_full().top(px(-5.)).child(self.panel(
                                &menu.items,
                                false,
                                theme,
                                window,
                                cx,
                            )))
                        });
                    panel.child(row)
                }
                OwnedMenuItem::SystemMenu(_) => panel,
            };
        }
        panel
    }
}

/// A menu item: a check column, its name, and its shortcut.
fn row(
    i: usize,
    name: SharedString,
    checked: bool,
    shortcut: Option<String>,
    disabled: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let hover = theme.highlight;
    let hover_text = theme.highlighted_text;
    div()
        .id(("menu-item", i))
        .h(px(26.))
        .pl(px(6.))
        .pr(px(24.))
        .flex()
        .items_center()
        .gap(px(4.))
        .whitespace_nowrap()
        .when(disabled, |row| row.text_color(theme.tint(0.4)))
        .when(!disabled, |row| {
            row.hover(move |s| s.bg(hover).text_color(hover_text))
        })
        .child(div().w(px(18.)).child(if checked { "✓" } else { "" }))
        .child(div().flex_1().child(name))
        .children(shortcut.map(|text| div().pl(px(24.)).text_color(theme.muted()).child(text)))
}

/// A binding as menus show it on Linux and Windows, such as "Ctrl+Q".
fn shortcut_text(binding: &KeyBinding) -> String {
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
        let menus: Vec<OwnedMenu> = cx.get_menus().unwrap_or_default();
        let hover = theme.hover();
        let mut bar = div().flex().items_center().px(px(2.)).bg(theme.window);
        for (i, menu) in menus.iter().enumerate() {
            let open = self.open == Some(i);
            let title = div()
                .id(("menu", i))
                .relative()
                .px(px(8.))
                .py(px(4.))
                .cursor_default()
                .when(open, |t| t.bg(hover))
                .hover(move |s| s.bg(hover))
                .child(menu.name.clone())
                .on_click(cx.listener(move |bar, _, _, cx| {
                    bar.open = if bar.open == Some(i) { None } else { Some(i) };
                    bar.submenu = None;
                    cx.notify();
                }))
                // Once one menu is open, pointing at another opens that one.
                .on_hover(cx.listener(move |bar, hovered, _, cx| {
                    if *hovered && bar.open.is_some_and(|open| open != i) {
                        bar.open = Some(i);
                        bar.submenu = None;
                        cx.notify();
                    }
                }));
            let title = if open {
                let panel = self
                    .panel(&menu.items, true, &theme, window, cx)
                    .on_mouse_down_out(cx.listener(|bar, _, _, cx| bar.close(cx)));
                title.child(div().absolute().left_0().top_full().child(
                    deferred(anchored().offset(point(px(0.), px(0.))).child(panel)).priority(2),
                ))
            } else {
                title
            };
            bar = bar.child(title);
        }
        bar
    }
}

/// Whether this platform needs the menu bar drawn in the window.
pub fn drawn(_: &App) -> bool {
    !cfg!(target_os = "macos")
}
