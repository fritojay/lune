//! Properties: everything the library knows
//! about one track, read on a thread of its own, in sections.

use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, FontWeight, Global, IntoElement,
    Render, ScrollHandle, Window, div, prelude::*, px, relative,
};
use lune_ui::state::properties::{GONE, Reader, Selected, Shown, UNREADABLE, selected_last};

use crate::dates;
use crate::dialog::{self, button, frame, overlay};
use crate::lune::LuneEntity;
use crate::scroll_bar::with_bar;
use crate::theme::Theme;
use crate::ui_thread::GpuiThread;

/// The one Properties dialog, kept so its reader thread is too.
struct Open(Entity<Properties>);

impl Global for Open {}

pub struct Properties {
    reader: Reader,
    shown: Shown,
    loading: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

/// Shows track `track_id`'s properties, reading them in the background.
pub fn show(lune: &LuneEntity, track_id: i64, window: &mut Window, cx: &mut App) {
    let view = dialog_view(lune, cx);
    view.update(cx, |properties, cx| {
        let generation = properties.open(Shown::default(), true);
        let read =
            properties
                .reader
                .request(generation, track_id, GpuiThread::new(cx), Properties::read);
        if !read {
            properties.read(generation, Shown::message(UNREADABLE));
        }
        cx.notify();
    });
    raise(view, window, cx);
}

/// As Ctrl+I: the properties of the first selected track of the list
/// selected last.
pub fn show_selected(
    lune: &LuneEntity,
    lists: impl IntoIterator<Item = Selected>,
    window: &mut Window,
    cx: &mut App,
) {
    match selected_last(lists) {
        Some(Selected {
            track_id: Some(track_id),
            ..
        }) => show(lune, track_id, window, cx),
        Some(_) => {
            let dialog = dialog_view(lune, cx);
            dialog.update(cx, |properties, cx| {
                properties.open(Shown::message(GONE), false);
                cx.notify();
            });
            raise(dialog, window, cx);
        }
        None => {}
    }
}

fn dialog_view(lune: &LuneEntity, cx: &mut App) -> Entity<Properties> {
    if let Some(open) = cx.try_global::<Open>() {
        return open.0.clone();
    }
    let reader = Reader::new(lune.read(cx).services());
    let view = cx.new(|cx| Properties {
        reader,
        shown: Shown::default(),
        loading: false,
        scroll: ScrollHandle::new(),
        focus: cx.focus_handle(),
    });
    cx.set_global(Open(view.clone()));
    view
}

/// Shows the dialog unless it already shows.
fn raise(view: Entity<Properties>, window: &mut Window, cx: &mut App) {
    let id = view.entity_id();
    if dialog::shown(cx)
        .iter()
        .any(|shown| shown.entity_id() == id)
    {
        return;
    }
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

impl Properties {
    /// Shows `shown`, and returns a new generation, so reads asked for
    /// before it are dropped.
    fn open(&mut self, shown: Shown, loading: bool) -> u64 {
        let generation = self.reader.next_generation();
        self.scroll.set_offset(gpui::Point::default());
        self.shown = shown;
        self.loading = loading;
        generation
    }

    fn read(&mut self, generation: u64, shown: Shown) {
        if self.reader.is_current(generation) {
            self.shown = shown;
            self.loading = false;
        }
    }

    fn rows(&self, theme: &Theme) -> Vec<gpui::AnyElement> {
        let mut section = None;
        let mut rows = Vec::new();
        for row in &self.shown.rows {
            if section != Some(&row.section) {
                section = Some(&row.section);
                rows.push(
                    div()
                        .pt(px(10.))
                        .pb(px(4.))
                        .px(px(8.))
                        .font_weight(FontWeight::BOLD)
                        .child(row.section.clone())
                        .into_any_element(),
                );
            }
            let value = match row.date_ms {
                Some(ms) => dates::local_ms(ms),
                None => row.value.clone(),
            };
            rows.push(
                div()
                    .flex()
                    .gap(px(12.))
                    .pr(px(8.))
                    .py(px(1.))
                    .child(
                        div()
                            .w(relative(0.32))
                            .flex_none()
                            .pl(px(16.))
                            .truncate()
                            .text_color(theme.muted())
                            .child(row.name.clone()),
                    )
                    .child(div().flex_1().min_w_0().child(value))
                    .into_any_element(),
            );
        }
        rows
    }
}

impl Render for Properties {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let heading = if self.shown.message.is_empty() {
            self.shown.title.clone()
        } else {
            self.shown.message.clone()
        };
        let found = self.shown.found() && !self.loading;
        let revealable = self.shown.file.is_some();
        let rows = if self.loading {
            vec![
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.tint(0.6))
                    .child("Loading…")
                    .into_any_element(),
            ]
        } else {
            self.rows(&theme)
        };
        let reveal = if cfg!(target_os = "macos") {
            "Show in Finder"
        } else {
            "Show in Folder"
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .px(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .child(heading),
            )
            .child(
                with_bar(
                    "rows-bar",
                    div()
                        .id("properties-rows")
                        .size_full()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.base)
                        .pb(px(8.))
                        .children(rows),
                    &self.scroll,
                    &theme,
                    window,
                    cx,
                )
                .h(px(420.))
                .flex_shrink(1.)
                .min_h(px(120.)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button("copy-json", "Copy as JSON", false, found, &theme).on_click(
                            cx.listener(move |properties, _, _, cx| {
                                if found && !properties.shown.json.is_empty() {
                                    let json = properties.shown.json.clone();
                                    cx.write_to_clipboard(ClipboardItem::new_string(json));
                                }
                            }),
                        ),
                    )
                    .child(
                        button("reveal", reveal, false, revealable, &theme).on_click(cx.listener(
                            |properties, _, _, _| {
                                properties.shown.show_in_folder(properties.reader.errors());
                            },
                        )),
                    ),
            );
        let close = button("close-properties", "Close", true, true, &theme)
            .on_click(|_, window, cx| dialog::close(window, cx))
            .into_any_element();
        overlay(&self.focus).child(frame("Properties".into(), 720., &theme, body, vec![close]))
    }
}
