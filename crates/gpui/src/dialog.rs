//! Dialogs over the main window, as `AppDialog.qml` and the dialogs made
//! from it: one asking for a name (`PlaylistNameDialog.qml`), one asking to
//! go ahead (`ConfirmDialog.qml`), and one saying how something went
//! (`NoticeDialog.qml`). One shows at a time; Escape or ✕ cancels.

use std::rc::Rc;

use gpui::{
    AnyView, App, ColorExt, Context, Entity, FocusHandle, Focusable, FontWeight, Global,
    IntoElement, KeyDownEvent, Render, SharedString, Window, div, prelude::*, px, rgb_to_hsla,
};
use gpui_elements::editable_text::actions::{Enter, Escape};
use gpui_elements::editable_text::{EditableTextState, StringStorage, TextChanged, text_input};

use crate::icons::icon;
use crate::theme::Theme;
use crate::tooltip;

type Accept = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The dialog showing, which the main window draws over itself, and what
/// had the focus before it.
#[derive(Default)]
pub struct Shown(Option<(AnyView, Option<FocusHandle>)>);

impl Global for Shown {}

/// What the main window draws over its content, if a dialog shows.
pub fn shown(cx: &App) -> Option<AnyView> {
    cx.try_global::<Shown>()
        .and_then(|shown| shown.0.as_ref())
        .map(|(view, _)| view.clone())
}

pub struct Dialog {
    title: SharedString,
    text: Option<SharedString>,
    /// Pairs shown as a table, keys in bold, as `ShortcutsDialog.qml`.
    rows: Vec<(SharedString, SharedString)>,
    field: Option<Entity<EditableTextState>>,
    /// The accept button's text and what it does, given the field's text;
    /// `None` for a notice, which only has OK.
    accept: Option<(SharedString, Accept)>,
    width: f32,
    focus: FocusHandle,
}

impl Dialog {
    /// Asks for a name, starting from `name`, all selected.
    pub fn name(
        title: impl Into<SharedString>,
        name: &str,
        chosen: impl Fn(String, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let name = name.to_owned();
        open(
            move |cx| {
                let field = cx.new(|cx| {
                    let mut state = EditableTextState::new(StringStorage::default(), cx);
                    state.emplace(&name, cx);
                    state.select_document(cx);
                    state
                });
                cx.subscribe(&field, |_, _, _: &TextChanged, cx| cx.notify())
                    .detach();
                Self::new(
                    title.into(),
                    None,
                    Some(field),
                    Some(("OK".into(), Rc::new(chosen))),
                    360.,
                )
            },
            window,
            cx,
        );
    }

    /// Asks to go ahead with `text`; the accept button says `accept`.
    pub fn confirm(
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        accept: impl Into<SharedString>,
        accepted: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (title, text, accept) = (title.into(), text.into(), accept.into());
        let accepted: Accept = Rc::new(move |_, window, cx| accepted(window, cx));
        open(
            move |_| Self::new(title, Some(text), None, Some((accept, accepted)), 440.),
            window,
            cx,
        );
    }

    pub fn notice(
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (title, text) = (title.into(), text.into());
        open(
            move |_| Self::new(title, Some(text), None, None, 440.),
            window,
            cx,
        );
    }

    /// Shows `rows` as a table, with only Close.
    pub fn table(
        title: impl Into<SharedString>,
        rows: Vec<(SharedString, SharedString)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = title.into();
        open(
            move |_| {
                let make = Self::new(title, None, None, None, 480.);
                move |focus| Self {
                    rows,
                    ..make(focus)
                }
            },
            window,
            cx,
        );
    }

    fn new(
        title: SharedString,
        text: Option<SharedString>,
        field: Option<Entity<EditableTextState>>,
        accept: Option<(SharedString, Accept)>,
        width: f32,
    ) -> impl FnOnce(FocusHandle) -> Self {
        move |focus| Self {
            title,
            text,
            rows: Vec::new(),
            field,
            accept,
            width,
            focus,
        }
    }

    fn input(&self, cx: &App) -> String {
        self.field
            .as_ref()
            .map(|field| field.read(cx).as_str().to_owned())
            .unwrap_or_default()
    }

    /// A name dialog takes no blank name.
    fn can_accept(&self, cx: &App) -> bool {
        self.field.is_none() || !self.input(cx).trim().is_empty()
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_accept(cx) {
            return;
        }
        let input = self.input(cx);
        close(window, cx);
        if let Some((_, accepted)) = &self.accept {
            accepted(input, window, cx);
        }
    }
}

/// Shows the dialog `make` builds, focused, in place of any other.
fn open<F>(make: impl FnOnce(&mut Context<Dialog>) -> F, window: &mut Window, cx: &mut App)
where
    F: FnOnce(FocusHandle) -> Dialog,
{
    let dialog = cx.new(|cx| make(cx)(cx.focus_handle()));
    let focus = match &dialog.read(cx).field {
        Some(field) => field.focus_handle(cx),
        None => dialog.focus_handle(cx),
    };
    let previous = window.focused(cx);
    window.focus(&focus, cx);
    cx.set_global(Shown(Some((dialog.into(), previous))));
    window.refresh();
}

fn close(window: &mut Window, cx: &mut App) {
    let previous = cx
        .default_global::<Shown>()
        .0
        .take()
        .and_then(|(_, focus)| focus);
    if let Some(previous) = previous {
        window.focus(&previous, cx);
    }
    window.refresh();
}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let hover = theme.hover();
        let button = |id: &'static str, text: SharedString, default: bool, enabled: bool| {
            div()
                .id(id)
                .min_w(px(80.))
                .px(px(12.))
                .py(px(5.))
                .flex()
                .justify_center()
                .rounded_sm()
                .border_1()
                .border_color(if default {
                    theme.highlight
                } else {
                    theme.border
                })
                .bg(theme.base)
                .when(enabled, |b| b.cursor_pointer().hover(move |s| s.bg(hover)))
                .when(!enabled, |b| b.text_color(theme.tint(0.4)))
                .child(text)
        };
        let enabled = self.can_accept(cx);
        let buttons = match &self.accept {
            Some((text, _)) => vec![
                button("cancel", "Cancel".into(), false, true)
                    .on_click(cx.listener(|_, _, window, cx| close(window, cx)))
                    .into_any_element(),
                button("accept", text.clone(), true, enabled)
                    .on_click(cx.listener(|dialog, _, window, cx| dialog.accept(window, cx)))
                    .into_any_element(),
            ],
            None => vec![
                button(
                    "accept",
                    if self.rows.is_empty() { "OK" } else { "Close" }.into(),
                    true,
                    true,
                )
                .on_click(cx.listener(|_, _, window, cx| close(window, cx)))
                .into_any_element(),
            ],
        };
        let field = self.field.as_ref().map(|field| {
            div()
                .rounded_sm()
                .border_1()
                .border_color(theme.highlight)
                .bg(theme.base)
                .child(
                    text_input("dialog-field")
                        .state(field.downgrade())
                        .caret_color(rgb_to_hsla(theme.text))
                        .selection_color(rgb_to_hsla(theme.highlight).opacity(0.35))
                        .caret_blink_interval_500ms()
                        .w_full()
                        .whitespace_nowrap()
                        .px(px(6.))
                        .py(px(4.)),
                )
        });
        let panel = div()
            .w(px(self.width))
            .max_w_full()
            .bg(theme.window)
            .text_color(theme.text)
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .shadow_lg()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .pl(px(16.))
                    .pr(px(8.))
                    .py(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("close")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .tooltip(tooltip::text("Close"))
                            .child(icon("clear", px(14.), theme.text))
                            .on_click(cx.listener(|_, _, window, cx| close(window, cx))),
                    ),
            )
            .child(
                div()
                    .px(px(16.))
                    .pb(px(16.))
                    .children(self.text.clone())
                    .when(!self.rows.is_empty(), |body| {
                        body.child(div().flex().flex_col().gap(px(6.)).children(
                            self.rows.iter().map(|(keys, what)| {
                                div()
                                    .flex()
                                    .gap(px(24.))
                                    .child(
                                        div()
                                            .w(px(120.))
                                            .flex_none()
                                            .font_weight(FontWeight::BOLD)
                                            .child(keys.clone()),
                                    )
                                    .child(div().flex_1().child(what.clone()))
                            }),
                        ))
                    })
                    .children(field),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .px(px(16.))
                    .pb(px(16.))
                    .children(buttons),
            );
        // The window behind it takes no input while it shows, as a modal
        // dialog's.
        div()
            .id("dialog-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.25))
            .occlude()
            .track_focus(&self.focus)
            .key_context("Dialog")
            .on_action(cx.listener(|dialog, _: &Enter, window, cx| dialog.accept(window, cx)))
            .capture_action(cx.listener(|_, _: &Escape, window, cx| {
                close(window, cx);
                cx.stop_propagation();
            }))
            // A field sends Enter and Escape as actions, above.
            .on_key_down(cx.listener(|dialog, event: &KeyDownEvent, window, cx| {
                if dialog.field.is_some() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => close(window, cx),
                    "enter" => dialog.accept(window, cx),
                    _ => {}
                }
            }))
            .child(panel)
    }
}
