//! A popup menu: the menu bar's menus and the right-click
//! menus. Items run a closure; one submenu can be open at a time.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DismissEvent, DispatchPhase, Div, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseDownEvent, Pixels, Point, Render, SharedString,
    Stateful, Subscription, Window, anchored, canvas, deferred, div, prelude::*, px,
};

use crate::layout::on_layout;
use crate::theme::Theme;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

pub enum Entry {
    Item {
        name: SharedString,
        checked: bool,
        disabled: bool,
        shortcut: Option<String>,
        run: Run,
    },
    Separator,
    Submenu {
        name: SharedString,
        disabled: bool,
        entries: Vec<Entry>,
    },
}

impl Entry {
    pub fn item(
        name: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self::Item {
            name: name.into(),
            checked: false,
            disabled: false,
            shortcut: None,
            run: Rc::new(run),
        }
    }

    pub fn submenu(name: impl Into<SharedString>, entries: Vec<Entry>) -> Self {
        Self::Submenu {
            name: name.into(),
            disabled: false,
            entries,
        }
    }

    pub fn disabled(mut self, off: bool) -> Self {
        match &mut self {
            Self::Item { disabled, .. } | Self::Submenu { disabled, .. } => *disabled = off,
            Self::Separator => {}
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub fn shortcut(mut self, text: Option<String>) -> Self {
        if let Self::Item { shortcut, .. } = &mut self {
            *shortcut = text;
        }
        self
    }
}

pub struct PopupMenu {
    entries: Vec<Entry>,
    /// Where its panels were drawn, the open submenu's too, so a press
    /// outside them all closes it.
    drawn: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    /// The open submenu, by position.
    submenu: Option<usize>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for PopupMenu {}

impl Focusable for PopupMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PopupMenu {
    pub fn new(entries: Vec<Entry>, cx: &mut Context<Self>) -> Self {
        Self {
            entries,
            drawn: Rc::default(),
            submenu: None,
            focus: cx.focus_handle(),
        }
    }

    fn panel(
        &self,
        entries: &[Entry],
        top_level: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let shortcuts: Vec<String> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item { shortcut, .. } => shortcut.clone(),
                _ => None,
            })
            .collect();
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
            .relative()
            .flex()
            .flex_col()
            .child({
                let drawn = self.drawn.clone();
                on_layout(move |bounds, _| drawn.borrow_mut().push(bounds))
            });
        for (i, entry) in entries.iter().enumerate() {
            panel = match entry {
                Entry::Separator => panel.child(div().my(px(4.)).h(px(1.)).bg(theme.border)),
                Entry::Item {
                    name,
                    checked,
                    disabled,
                    shortcut,
                    run,
                } => {
                    let row = row(
                        i,
                        name.clone(),
                        *checked,
                        shortcut.clone(),
                        &shortcuts,
                        *disabled,
                        theme,
                    );
                    let row = if *disabled {
                        row
                    } else {
                        let run = run.clone();
                        row.on_click(cx.listener(move |_, _, window, cx| {
                            cx.emit(DismissEvent);
                            run(window, cx);
                        }))
                    };
                    panel.child(row.when(top_level, |row| {
                        row.on_hover(cx.listener(|menu, hovered, _, cx| {
                            if *hovered && menu.submenu.is_some() {
                                menu.submenu = None;
                                cx.notify();
                            }
                        }))
                    }))
                }
                Entry::Submenu {
                    name,
                    disabled,
                    entries,
                } => {
                    let open = top_level && !disabled && self.submenu == Some(i);
                    let row = row(i, name.clone(), false, None, &[], *disabled, theme)
                        .relative()
                        .when(open, |row| row.bg(theme.hover()))
                        .child(div().absolute().right(px(8.)).child("›"))
                        .when(top_level, |row| {
                            row.on_hover(cx.listener(move |menu, hovered, _, cx| {
                                if *hovered && menu.submenu != Some(i) {
                                    menu.submenu = Some(i);
                                    cx.notify();
                                }
                            }))
                        })
                        .when(open, |row| {
                            row.child(
                                div()
                                    .absolute()
                                    .left_full()
                                    .top(px(-5.))
                                    .child(self.panel(entries, false, theme, cx)),
                            )
                        });
                    panel.child(row)
                }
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
    shortcuts: &[String],
    disabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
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
        .children(shortcut.map(|text| {
            div()
                .debug_selector(|| format!("shortcut {text}"))
                .pl(px(24.))
                .opacity(0.7)
                .child(text)
                // Takes the width of the menu's widest shortcut, so they all
                // start at the same place.
                .children(
                    shortcuts
                        .iter()
                        .map(|text| div().h_0().invisible().child(text.clone())),
                )
        }))
}

impl Render for PopupMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let entries = std::mem::take(&mut self.entries);
        self.drawn.borrow_mut().clear();
        let panel = self.panel(&entries, true, &theme, cx);
        self.entries = entries;
        let (drawn, menu) = (self.drawn.clone(), cx.entity().downgrade());
        // A submenu lies outside its parent panel, so "outside" is outside
        // every panel, not the element's own `on_mouse_down_out`.
        let outside = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let (drawn, menu) = (drawn.clone(), menu.clone());
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    let inside = drawn.borrow().iter().any(|b| b.contains(&event.position));
                    if phase == DispatchPhase::Capture && !inside {
                        menu.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                    }
                });
            },
        )
        .absolute()
        .size_0();
        panel
            .child(outside)
            .track_focus(&self.focus)
            .key_context("PopupMenu")
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(DismissEvent);
                }
            }))
    }
}

/// A right-click menu while it is open: where it opened, and what gets
/// the focus back when it closes.
#[derive(Default)]
pub struct ContextMenu(Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>);

impl ContextMenu {
    /// Opens `entries` at `at`, in the window's coordinates; `slot` finds
    /// this menu in `owner`, to close it.
    pub fn open<T: 'static>(
        entries: Vec<Entry>,
        at: Point<Pixels>,
        slot: fn(&mut T) -> &mut ContextMenu,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let menu = cx.new(|cx| PopupMenu::new(entries, cx));
        let previous = window.focused(cx);
        let closed = cx.subscribe_in(
            &menu,
            window,
            move |owner, menu, _: &DismissEvent, window, cx| {
                *slot(owner) = ContextMenu::default();
                restore_focus(menu, previous.as_ref(), window, cx);
                cx.notify();
            },
        );
        window.focus(&menu.focus_handle(cx), cx);
        // A right-click opens it on mouse down, after which the window would
        // take the focus back, as a click on it does.
        window.prevent_default();
        Self(Some((menu, at, closed)))
    }

    pub fn render(&self) -> Option<impl IntoElement + use<>> {
        self.0.as_ref().map(|(menu, at, _)| {
            deferred(
                anchored()
                    .position(*at)
                    .snap_to_window()
                    .child(menu.clone()),
            )
            .priority(3)
        })
    }
}

/// Gives the focus back to `previous` as `menu` closes, unless what the menu
/// ran took it, such as a dialog the item opened.
pub fn restore_focus(
    menu: &Entity<PopupMenu>,
    previous: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(previous) = previous
        && menu.focus_handle(cx).is_focused(window)
    {
        window.focus(previous, cx);
    }
}

#[cfg(test)]
#[path = "tests/menu_test.rs"]
mod tests;
