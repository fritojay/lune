//! Form controls like Qt's Fusion ones, for the dialogs: radio buttons,
//! check boxes, a drop-down's button, and section headings and dividers.

use gpui::{Div, ElementId, FontWeight, SharedString, Stateful, div, prelude::*, px};

use crate::icons::icon;
use crate::theme::Theme;

/// A radio button and its label; the caller handles the click.
pub fn radio(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let mark = div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if checked {
            theme.highlight
        } else {
            theme.tint(0.45)
        })
        .bg(theme.base)
        .when(checked, |mark| {
            mark.child(div().size(px(7.)).rounded_full().bg(theme.highlight))
        });
    choice(id, mark, label.into(), true, theme)
}

/// A check box and its label; the caller handles the click.
pub fn checkbox(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let mark = div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .when(checked, |mark| {
            mark.border_color(theme.highlight)
                .bg(theme.highlight)
                .child(icon("check", px(12.), theme.highlighted_text))
        })
        .when(!checked, |mark| {
            mark.border_color(theme.tint(0.45)).bg(theme.base)
        });
    choice(id, mark, label.into(), enabled, theme)
}

fn choice(
    id: impl Into<ElementId>,
    mark: Div,
    label: SharedString,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(2.))
        .when(enabled, |c| c.cursor_pointer())
        .when(!enabled, |c| c.opacity(0.4))
        .child(mark)
        .child(div().text_color(theme.text).child(label))
}

/// A drop-down's button, showing the chosen `text`; the caller opens the
/// choices on a click, as a menu below it.
pub fn dropdown(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.hover();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
        .rounded_sm()
        .border_1()
        .border_color(theme.border)
        .bg(theme.base)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(div().flex_1().truncate().child(text.into()))
        .child(icon("chevron-down", px(14.), theme.text))
}

/// A section's bold heading.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::BOLD).child(text.into())
}

/// A section's explanation, in muted text that wraps.
pub fn explanation(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div().text_color(theme.muted()).child(text.into())
}

/// The line between sections, as `SectionDivider` in
/// `PreferencesDialog.qml`: a tint of the text, which shows on every system.
pub fn divider(theme: &Theme) -> Div {
    div().h(px(1.)).my(px(8.)).bg(theme.tint(0.45))
}

/// A borderless button, as Qt's `flat` ones.
pub fn flat_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.hover();
    div()
        .id(id)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded_sm()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(text.into())
}
