//! A popup menu: the menu bar's menus and the right-click
//! menus. Items run a closure; one submenu can be open at a time.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DismissEvent, DispatchPhase, Div, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, ListSizingBehavior, MouseDownEvent, Pixels, Point,
    Render, ScrollStrategy, SharedString, Stateful, Subscription, UniformListScrollHandle, Window,
    anchored, canvas, deferred, div, prelude::*, px, uniform_list,
};

use crate::layout::on_layout;
use crate::scroll_bar::scroll_bar;
use crate::theme::Theme;

const ROW_HEIGHT: f32 = 26.;
/// The most choices a drop-down shows without scrolling.
const MAX_CHOICES: usize = 12;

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
    /// For a drop-down's choices, which scroll.
    choices: Option<Choices>,
}

struct Choices {
    scroll: UniformListScrollHandle,
    min_width: Pixels,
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
            choices: None,
        }
    }

    /// A drop-down's choices, all items, at least `min_width` wide and
    /// scrolled to the checked one.
    pub fn choices(entries: Vec<Entry>, min_width: Pixels, cx: &mut Context<Self>) -> Self {
        let scroll = UniformListScrollHandle::new();
        let checked = |entry: &Entry| matches!(entry, Entry::Item { checked: true, .. });
        if let Some(i) = entries.iter().position(checked) {
            scroll.scroll_to_item(i, ScrollStrategy::Center);
        }
        Self {
            choices: Some(Choices { scroll, min_width }),
            ..Self::new(entries, cx)
        }
    }

    /// An empty panel, which records where it is drawn.
    fn frame(&self, theme: &Theme) -> Div {
        div()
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
            })
    }

    fn choices_panel(
        &self,
        choices: &Choices,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self.entries.len();
        let theme = *theme;
        let widest = (0..count).max_by_key(|i| match &self.entries[*i] {
            Entry::Item { name, .. } => name.chars().count(),
            _ => 0,
        });
        self.frame(&theme).min_w(choices.min_width).child(
            div()
                .relative()
                .h(px(ROW_HEIGHT * count.min(MAX_CHOICES) as f32))
                .child(
                    uniform_list(
                        "choices",
                        count,
                        cx.processor(move |menu, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| menu.item(i, menu.entries.get(i)?, &[], &theme, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .with_width_from_item(widest)
                    // Otherwise the list ignores the widest item's width.
                    .with_sizing_behavior(ListSizingBehavior::Infer)
                    .track_scroll(&choices.scroll)
                    .size_full(),
                )
                .child(scroll_bar(
                    "choices-bar",
                    &choices.scroll,
                    &theme,
                    window,
                    cx,
                )),
        )
    }

    /// The row of an [`Entry::Item`], which runs it.
    fn item(
        &self,
        i: usize,
        entry: &Entry,
        shortcuts: &[String],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let Entry::Item {
            name,
            checked,
            disabled,
            shortcut,
            run,
        } = entry
        else {
            return None;
        };
        let row = row(
            i,
            name.clone(),
            *checked,
            shortcut.clone(),
            shortcuts,
            *disabled,
            theme,
        );
        if *disabled {
            return Some(row);
        }
        let run = run.clone();
        Some(row.on_click(cx.listener(move |_, _, window, cx| {
            cx.emit(DismissEvent);
            run(window, cx);
        })))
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
        let mut panel = self.frame(theme).min_w(px(180.));
        for (i, entry) in entries.iter().enumerate() {
            panel = match entry {
                Entry::Separator => panel.child(div().my(px(4.)).h(px(1.)).bg(theme.border)),
                Entry::Item { .. } => {
                    let row = self.item(i, entry, &shortcuts, theme, cx);
                    panel.children(row.map(|row| {
                        row.when(top_level, |row| {
                            row.on_hover(cx.listener(|menu, hovered, _, cx| {
                                if *hovered && menu.submenu.is_some() {
                                    menu.submenu = None;
                                    cx.notify();
                                }
                            }))
                        })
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
        .h(px(ROW_HEIGHT))
        .w_full()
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
        self.drawn.borrow_mut().clear();
        let panel = match &self.choices {
            Some(choices) => self.choices_panel(choices, &theme, window, cx),
            None => self.panel(&self.entries, true, &theme, cx),
        };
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
        Self::show(menu, at, slot, window, cx)
    }

    /// As [`Self::open`], for the choices of a drop-down `min_width` wide.
    pub fn open_choices<T: 'static>(
        entries: Vec<Entry>,
        at: Point<Pixels>,
        min_width: Pixels,
        slot: fn(&mut T) -> &mut ContextMenu,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let menu = cx.new(|cx| PopupMenu::choices(entries, min_width, cx));
        Self::show(menu, at, slot, window, cx)
    }

    fn show<T: 'static>(
        menu: Entity<PopupMenu>,
        at: Point<Pixels>,
        slot: fn(&mut T) -> &mut ContextMenu,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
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
