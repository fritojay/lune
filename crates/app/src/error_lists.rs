//! What went wrong with the library, under File > Errors: the
//! tracks whose files are gone, the files the scans didn't add, and this
//! run's log.

use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, IntoElement, Render, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use lune_ui::services::changes::Change;
use lune_ui::state::preferences::{log_file, read_log};
use lune_ui::state::{left_out, missing};

use crate::controls::{explanation, flat_button, heading};
use crate::dates;
use crate::dialog::{self, Dialog, button, frame, overlay};
use crate::lune::LuneEntity;
use crate::scroll_bar::with_bar;
use crate::theme::{Theme, scaled};

/// A dialog's bordered list, `empty` when it has no rows.
fn list(
    id: &'static str,
    rows: Vec<AnyElement>,
    empty: &'static str,
    scroll: &ScrollHandle,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let none = rows.is_empty();
    let list = div()
        .id(id)
        .size_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.base)
        .when(none, |list| {
            list.flex()
                .items_center()
                .justify_center()
                .text_color(theme.tint(0.6))
                .child(empty)
        })
        .children(rows);
    with_bar("list-bar", list, scroll, theme, window, cx)
        .h(px(360.))
        .flex_shrink(1.)
        .min_h(px(120.))
}

/// The dialog's frame with only Close, `width` wide.
fn framed(
    title: &'static str,
    width: f32,
    focus: &FocusHandle,
    body: impl IntoElement,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let close = button("close-list", "Close", true, true, theme)
        .on_click(|_, window, cx| dialog::close(window, cx))
        .into_any_element();
    overlay(focus).child(frame(title.into(), width, theme, body, vec![close]))
}

fn body() -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .px(px(16.))
        .flex()
        .flex_col()
        .gap(px(8.))
}

pub struct Unavailable {
    lune: LuneEntity,
    rows: Vec<missing::MissingRow>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _missing: Subscription,
}

/// Shows the tracks whose files are gone, as the list changes.
pub fn show_unavailable(lune: LuneEntity, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        let missing = lune.on_change(cx, |list: &mut Unavailable, change, cx| {
            if change == Change::Missing {
                list.rows = missing::rows(list.lune.read(cx).collection().missing());
                cx.notify();
            }
        });
        Unavailable {
            rows: missing::rows(lune.read(cx).collection().missing()),
            lune,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _missing: missing,
        }
    });
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

/// Forgets track `id`, asking first if the queue or a playlist holds it.
fn remove_missing(lune: &LuneEntity, id: i64, label: String, window: &mut Window, cx: &mut App) {
    let (state, queue) = (lune.read(cx).collection(), lune.read(cx).player().queue());
    if !state.missing_is_listed(id, &queue) {
        state.forget_missing(id);
        return;
    }
    let text = format!(
        "“{label}” and its play history will be forgotten. {}",
        state.listed_missing(id, &queue)
    );
    let lune = lune.clone();
    Dialog::confirm(
        "Remove Unavailable Track?",
        text,
        "Remove",
        move |_, cx| lune.read(cx).collection().forget_missing(id),
        window,
        cx,
    );
}

fn remove_all_missing(lune: &LuneEntity, window: &mut Window, cx: &mut App) {
    let (state, queue) = (lune.read(cx).collection(), lune.read(cx).player().queue());
    let count = state.missing().len();
    let forgotten = if count == 1 {
        "1 track and its play history will be forgotten.".to_owned()
    } else {
        format!("{count} tracks and their play history will be forgotten.")
    };
    let text = [
        forgotten,
        state.listed_all_missing(&queue),
        "Files that come back later are added as new tracks.".to_owned(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let lune = lune.clone();
    Dialog::confirm(
        "Remove All Unavailable Tracks?",
        text,
        "Remove All",
        move |_, cx| lune.read(cx).collection().forget_all_missing(),
        window,
        cx,
    );
}

impl Render for Unavailable {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let rows = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let (id, label) = (row.track_id, row.label.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(row.label.clone()),
                                    )
                                    .child(div().flex_none().text_color(theme.muted()).child(
                                        format!("Since {}", dates::local_ms(row.missing_since_ms)),
                                    )),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(theme.muted())
                                    .child(row.path.clone()),
                            ),
                    )
                    .child(
                        flat_button(("remove", i), "Remove", &theme).on_click(cx.listener(
                            move |list, _, window, cx| {
                                remove_missing(&list.lune, id, label.clone(), window, cx);
                            },
                        )),
                    )
                    .into_any_element()
            })
            .collect();
        let any = !self.rows.is_empty();
        let body = body()
            .child(explanation(
                "These files were in your library but can no longer be found, for example because a drive is disconnected or the files were moved or deleted. They are hidden from the library and come back if the files reappear. Removing one forgets it and its play history, and takes it out of the queue and your playlists; your files are not touched.",
                &theme,
            ))
            .child(list(
                "unavailable",
                rows,
                "No unavailable tracks",
                &self.scroll,
                &theme,
                window,
                cx,
            ))
            .child(
                div().flex_none().flex().child(
                    button("remove-all", "Remove All…", false, any, &theme).on_click(
                        cx.listener(move |list, _, window, cx| {
                            if any {
                                remove_all_missing(&list.lune, window, cx);
                            }
                        }),
                    ),
                ),
            );
        framed("Unavailable Tracks", 720., &self.focus, body, &theme)
    }
}

pub struct LeftOut {
    lune: LuneEntity,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _left_out: Subscription,
}

/// Shows the files the scans didn't add, as the list changes.
pub fn show_left_out(lune: LuneEntity, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        let left_out = lune.on_change(cx, |_, change, cx| {
            if change == Change::LeftOut {
                cx.notify();
            }
        });
        LeftOut {
            lune,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _left_out: left_out,
        }
    });
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

impl Render for LeftOut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let rows = self
            .lune
            .read(cx)
            .collection()
            .left_out()
            .iter()
            .map(|file| {
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .child(div().truncate().child(file.path.display().to_string()))
                    .child(
                        div()
                            .text_color(theme.muted())
                            .child(left_out::reason(&file.reason)),
                    )
                    .into_any_element()
            })
            .collect();
        let body = body()
            .child(explanation(
                "These are in your library folders but not in your library. Files that couldn't be opened or whose tags couldn't be read are tried again at every scan. Your files are not touched.",
                &theme,
            ))
            .child(list(
                "left-out",
                rows,
                "All files were added",
                &self.scroll,
                &theme,
                window,
                cx,
            ));
        framed("Files Not Added", 720., &self.focus, body, &theme)
    }
}

/// Each platform's own monospace font. gpui takes no
/// generic family on Linux, so there the first common one installed.
fn monospace(window: &Window) -> SharedString {
    if cfg!(target_os = "windows") {
        return "Consolas".into();
    }
    if cfg!(target_os = "macos") {
        return "Menlo".into();
    }
    const LINUX: [&str; 7] = [
        "DejaVu Sans Mono",
        "Noto Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
        "Cascadia Mono",
        "Adwaita Mono",
        "Source Code Pro",
    ];
    let installed = window.text_system().all_font_names();
    LINUX
        .into_iter()
        .find(|family| installed.iter().any(|name| name == family))
        .unwrap_or("monospace")
        .into()
}

pub struct Log {
    text: SharedString,
    path: String,
    /// What was just copied, shown for a moment.
    copied: Option<&'static str>,
    /// Starts at the end, where the latest is.
    scroll: ScrollHandle,
    focus: FocusHandle,
}

/// Shows what this run has logged so far.
pub fn show_log(window: &mut Window, cx: &mut App) {
    let scroll = ScrollHandle::new();
    scroll.scroll_to_bottom();
    let view = cx.new(|cx| Log {
        text: read_log().into(),
        path: log_file(),
        copied: None,
        scroll,
        focus: cx.focus_handle(),
    });
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

impl Log {
    fn copy(&mut self, text: String, what: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(what);
        cx.notify();
        cx.spawn(async move |log, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            log.update(cx, |log, cx| {
                if log.copied == Some(what) {
                    log.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Log {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let has_path = !self.path.is_empty();
        let monospace = monospace(window);
        let body = body()
            .when(has_path, |body| {
                body.child(heading("Log file")).child(
                    div()
                        .px(px(6.))
                        .py(px(4.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.base)
                        .truncate()
                        .child(self.path.clone()),
                )
            })
            .child(
                with_bar(
                    "log-bar",
                    div()
                        .id("log")
                        .size_full()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.base)
                        .p(px(6.))
                        .font_family(monospace)
                        .text_size(scaled(0.85))
                        .child(self.text.clone()),
                    &self.scroll,
                    &theme,
                    window,
                    cx,
                )
                .h(px(360.))
                .flex_shrink(1.)
                .min_h(px(120.)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("copy-log", "Copy Log", false, true, &theme).on_click(
                            cx.listener(|log, _, _, cx| log.copy(read_log(), "Log copied", cx)),
                        ),
                    )
                    .when(has_path, |row| {
                        row.child(
                            button("copy-log-path", "Copy Log Path", false, true, &theme).on_click(
                                cx.listener(|log, _, _, cx| {
                                    let path = log.path.clone();
                                    log.copy(path, "Log path copied", cx);
                                }),
                            ),
                        )
                    })
                    .children(self.copied.map(|copied| {
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .rounded_md()
                            .bg(theme.text)
                            .text_color(theme.window)
                            .child(copied)
                    })),
            );
        framed("Log", 800., &self.focus, body, &theme)
    }
}
