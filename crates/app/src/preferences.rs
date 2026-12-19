//! Preferences: the library folders, how they
//! are scanned at launch, the audio output, ReplayGain, the color scheme,
//! and the sort order. Each change is saved as it is made.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, Entity, FocusHandle, IntoElement, Pixels, Render, ScrollHandle,
    SharedString, WeakEntity, Window, div, point, prelude::*, px,
};
use lune_core::{ColorScheme, PREAMP_DB, ReplayGainMode, SortOrder, UNTAGGED_DB};
use lune_ui::state::library::{scan_times, shown_path};
use lune_ui::state::preferences::{Preferences, mode_label};

use crate::controls::{checkbox, divider, dropdown, explanation, flat_button, heading, radio};
use crate::dates;
use crate::dialog::{self, Dialog, button, frame, overlay};
use crate::error_lists;
use crate::layout::record_bounds;
use crate::library::{self, LibraryState};
use crate::menu::{ContextMenu, Entry};
use crate::scroll_bar::with_bar;
use crate::slider::slider;
use crate::theme::{self, Theme, scaled};
use crate::tooltip;
use crate::ui_thread::GpuiThread;

/// The preferences, and the audio outputs listed for them.
pub struct PreferencesState {
    pub preferences: Preferences,
}

impl PreferencesState {
    /// Lists the outputs now, so they are there when Preferences opens.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let preferences = Preferences::default();
        theme::set_scheme(preferences.color_scheme());
        let mut state = Self { preferences };
        state.refresh_outputs(cx);
        state
    }

    fn refresh_outputs(&mut self, cx: &mut Context<Self>) {
        self.preferences.refresh_output_devices(
            GpuiThread::new(cx),
            |state: &mut Self, devices| {
                state.preferences.show_output_devices(devices.as_deref());
            },
        );
    }
}

/// The two ReplayGain sliders.
#[derive(Clone, Copy, PartialEq)]
enum Gain {
    Preamp,
    Untagged,
}

impl Gain {
    fn range(self) -> RangeInclusive<f32> {
        match self {
            Self::Preamp => PREAMP_DB,
            Self::Untagged => UNTAGGED_DB,
        }
    }

    fn saved(self, preferences: &Preferences) -> f32 {
        match self {
            Self::Preamp => preferences.replaygain_preamp(),
            Self::Untagged => preferences.replaygain_untagged(),
        }
    }

    /// The dB at `fraction` of the slider, in steps of 0.5.
    fn db(self, fraction: f32) -> f32 {
        let range = self.range();
        let db = range.start() + fraction * (range.end() - range.start());
        (db * 2.).round() / 2.
    }
}

pub struct PreferencesDialog {
    state: Entity<PreferencesState>,
    library: Entity<LibraryState>,
    focus: FocusHandle,
    menu: ContextMenu,
    /// Where each drop-down was drawn, to open its choices under it.
    output_bounds: Rc<Cell<Bounds<Pixels>>>,
    gain_mode_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The gain slider being dragged and its value: saved once, on release,
    /// as each change decodes the playing track again.
    dragging: Option<(Gain, f32)>,
    body_scroll: ScrollHandle,
    folders_scroll: ScrollHandle,
}

/// Shows Preferences, with the audio outputs listed again.
pub fn open(
    state: Entity<PreferencesState>,
    library: Entity<LibraryState>,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |state, cx| state.refresh_outputs(cx));
    let view = cx.new(|cx| {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        PreferencesDialog {
            state,
            library,
            focus: cx.focus_handle(),
            menu: ContextMenu::default(),
            output_bounds: Rc::default(),
            gain_mode_bounds: Rc::default(),
            dragging: None,
            body_scroll: ScrollHandle::new(),
            folders_scroll: ScrollHandle::new(),
        }
    });
    let focus = view.read(cx).focus.clone();
    dialog::show(view.into(), &focus, window, cx);
}

impl PreferencesDialog {
    fn change(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        self.state.update(cx, |state, cx| {
            change(&mut state.preferences);
            cx.notify();
        });
    }

    /// Opens `entries` under the drop-down drawn at `bounds`.
    fn open_choices(
        &mut self,
        entries: Vec<Entry>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = point(bounds.left(), bounds.bottom() + px(2.));
        self.menu = ContextMenu::open(
            entries,
            at,
            |dialog: &mut Self| &mut dialog.menu,
            window,
            cx,
        );
    }

    fn folders(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let library = &self.library.read(cx).library;
        let rows: Vec<_> = library
            .folders()
            .iter()
            .enumerate()
            .map(|(i, folder)| {
                let path = shown_path(&folder.path);
                let scanned = match &folder.scan {
                    Some(scan) => format!("Scanned {}", dates::local(scan.scanned_ns)),
                    None => "Not scanned yet".to_owned(),
                };
                let times = folder.scan.as_ref().and_then(scan_times);
                let folder_path = folder.path.clone();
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
                            .child(div().truncate().child(path))
                            .children(times.map(|times| {
                                div()
                                    .truncate()
                                    .text_size(scaled(0.85))
                                    .text_color(theme.muted())
                                    .child(times)
                            })),
                    )
                    .child(div().flex_none().text_color(theme.muted()).child(scanned))
                    .child(flat_button(("remove-folder", i), "Remove", theme).on_click(
                        cx.listener(move |dialog, _, window, cx| {
                            confirm_remove(&dialog.library, folder_path.clone(), window, cx);
                        }),
                    ))
            })
            .collect();
        let empty = rows.is_empty();
        let list = div()
            .id("folders")
            .max_h(px(200.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.base)
            .when(empty, |list| {
                list.h(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.tint(0.6))
                    .child("No folders yet")
            })
            .children(rows);
        with_bar("folders-bar", list, &self.folders_scroll, theme, window, cx)
    }

    fn library_section(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let library = &self.library.read(cx).library;
        let left_out = library.left_out().to_owned();
        let has_folders = !library.folders().is_empty();
        let status = library.busy().then(|| library.status().to_owned());
        vec![
            heading("Library Folders").into_any_element(),
            explanation(
                "Music in these folders is in your library. Changes on disk are picked up automatically. Files are never modified.",
                theme,
            )
            .into_any_element(),
            self.folders(theme, window, cx).into_any_element(),
            div()
                .when(!left_out.is_empty(), |row| {
                    row.flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().text_color(theme.muted()).child(left_out))
                        .child(
                            flat_button("show-left-out", "Show Files…", theme)
                                .on_click(|_, window, cx| error_lists::show_left_out(window, cx)),
                        )
                })
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("add-folder", "Add Folder…", false, true, theme).on_click(cx.listener(
                        |dialog, _, window, cx| {
                            library::add_folder(dialog.library.clone(), window, cx);
                        },
                    )),
                )
                .child(
                    button("rescan", "Rescan Now", false, has_folders, theme).on_click(
                        cx.listener(move |dialog, _, _, cx| {
                            if has_folders {
                                dialog.library.read(cx).library.rescan();
                            }
                        }),
                    ),
                )
                .children(status.map(|status| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted())
                        .child(status)
                }))
                .into_any_element(),
        ]
    }

    fn scan_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let preferences = &self.state.read(cx).preferences;
        let thorough = preferences.thorough_startup_scan();
        let daily = preferences.daily_thorough_scan();
        vec![
            heading("Scan at Launch").into_any_element(),
            explanation(
                "How the library folders are checked for changes made while Lune was closed. Takes effect the next time Lune starts.",
                theme,
            )
            .into_any_element(),
            div()
                .flex()
                .gap(px(16.))
                .child(
                    radio("quick-scan", "Quick scan", !thorough, theme)
                        .tooltip(tooltip::text(
                            "Looks only in folders whose files were added, removed, or renamed. Fast, but misses tags edited in files that were already there.",
                        ))
                        .on_click(cx.listener(|dialog, _, _, cx| {
                            dialog.change(cx, |p| p.set_thorough_startup_scan(false));
                        })),
                )
                .child(
                    radio("thorough-scan", "Thorough scan", thorough, theme)
                        .tooltip(tooltip::text(
                            "Checks every file, so tags edited in place are picked up too. Slower on large libraries, network shares, and spinning disks.",
                        ))
                        .on_click(cx.listener(|dialog, _, _, cx| {
                            dialog.change(cx, |p| p.set_thorough_startup_scan(true));
                        })),
                )
                .into_any_element(),
            checkbox(
                "daily-thorough",
                "Scan thoroughly if there hasn't been a thorough scan in 24 hours",
                daily,
                !thorough,
                theme,
            )
            .tooltip(tooltip::text(
                "Makes a quick scan at launch thorough for each folder that hasn't had a thorough scan in the last 24 hours. Rescan Now always scans thoroughly.",
            ))
            .on_click(cx.listener(move |dialog, _, _, cx| {
                if !thorough {
                    dialog.change(cx, |p| p.set_daily_thorough_scan(!daily));
                }
            }))
            .into_any_element(),
        ]
    }

    fn output_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let preferences = &self.state.read(cx).preferences;
        let chosen = preferences.output_device();
        let devices = preferences.output_devices().to_vec();
        let gapless = preferences.gapless();
        let shown = devices
            .get(chosen)
            .cloned()
            .unwrap_or_else(|| "System Default".to_owned());
        let bounds = self.output_bounds.clone();
        vec![
            heading("Audio Output").into_any_element(),
            dropdown("output-device", shown, theme)
                .child(record_bounds(self.output_bounds.clone()))
                .on_click(cx.listener(move |dialog, _, window, cx| {
                    let state = dialog.state.clone();
                    let entries = devices
                        .iter()
                        .enumerate()
                        .map(|(i, name)| {
                            let state = state.clone();
                            Entry::item(name.clone(), move |_, cx| {
                                state.update(cx, |state, cx| {
                                    state.preferences.set_output_device(i);
                                    cx.notify();
                                });
                            })
                            .checked(i == chosen)
                        })
                        .collect();
                    dialog.open_choices(entries, bounds.get(), window, cx);
                }))
                .into_any_element(),
            checkbox("gapless", "Gapless playback", gapless, true, theme)
                .on_click(cx.listener(move |dialog, _, _, cx| {
                    dialog.change(cx, |p| p.set_gapless(!gapless));
                }))
                .into_any_element(),
        ]
    }

    fn gain_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let preferences = &self.state.read(cx).preferences;
        let mode = preferences.replaygain_mode();
        let on = mode != ReplayGainMode::Off;
        let bounds = self.gain_mode_bounds.clone();
        vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("replaygain")
                        .tooltip(tooltip::text(
                            "Some tracks are much louder than others, so you keep turning the volume up and down. ReplayGain does that for you. It only works on tracks that have loudness info saved in them, which a tagging program can add. Lune reads that info, but can't add it.",
                        ))
                        .child(heading("ReplayGain")),
                )
                .child(
                    dropdown("replaygain-mode", mode_label(mode), theme)
                        .flex_1()
                        .child(record_bounds(self.gain_mode_bounds.clone()))
                        .tooltip(tooltip::text(
                            "Track gain: every track plays about as loud as every other track. Good for shuffle.\n\nAlbum gain: every album plays about as loud as every other album. Inside an album, a soft track stays soft and a loud one stays loud, the way the artist made it. Good for whole albums.\n\nAlbum gain, track gain on shuffle: album gain when the queue plays in order, track gain when it's shuffled.\n\nIf a track only has one of the two, that one is used. Tracks are never made so loud that they crackle.",
                        ))
                        .on_click(cx.listener(move |dialog, _, window, cx| {
                            let state = dialog.state.clone();
                            let entries = ReplayGainMode::ALL
                                .into_iter()
                                .map(|choice| {
                                    let state = state.clone();
                                    Entry::item(mode_label(choice), move |_, cx| {
                                        state.update(cx, |state, cx| {
                                            state.preferences.set_replaygain_mode(choice);
                                            cx.notify();
                                        });
                                    })
                                    .checked(choice == mode)
                                })
                                .collect();
                            dialog.open_choices(entries, bounds.get(), window, cx);
                        })),
                )
                .into_any_element(),
            self.gain_row(
                Gain::Preamp,
                "Gain for tracks with loudness info",
                "Evening tracks out usually makes them a bit quieter. Slide right to make them louder, or left to make them quieter. Tracks never get so loud that they crackle, so some may not get any louder.",
                on,
                theme,
                cx,
            )
            .into_any_element(),
            self.gain_row(
                Gain::Untagged,
                "Gain for tracks without loudness info",
                "Tracks without loudness info can't be evened out, so they may sound too loud next to the others. Slide left to make them quieter. They can't be made louder: without the info, Lune can't tell how loud they can go before they crackle.",
                on,
                theme,
                cx,
            )
            .into_any_element(),
        ]
    }

    fn gain_row(
        &self,
        gain: Gain,
        label: &'static str,
        tip: &'static str,
        enabled: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let db = match self.dragging {
            Some((dragged, db)) if dragged == gain => db,
            _ => gain.saved(&self.state.read(cx).preferences),
        };
        let range = gain.range();
        let fraction = (db - range.start()) / (range.end() - range.start());
        let this = cx.entity().downgrade();
        let (press, drag, release) = (this.clone(), this.clone(), this);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .when(!enabled, |row| row.opacity(0.4))
            .child(label)
            .child(
                div().id(label).flex_1().tooltip(tooltip::text(tip)).child(
                    slider(fraction)
                        .enabled(enabled)
                        .dragging(self.dragging.is_some_and(|(dragged, _)| dragged == gain))
                        .on_press(move |value, _, cx| drag_gain(&press, gain, value, cx))
                        .on_drag(move |value, _, cx| drag_gain(&drag, gain, value, cx))
                        .on_release(move |_, _, cx| {
                            release.update(cx, |dialog, cx| dialog.save_gain(cx)).ok();
                        })
                        .render(theme),
                ),
            )
            .child(
                div()
                    .w(px(64.))
                    .text_right()
                    .child(format!("{}{db:.1} dB", if db > 0. { "+" } else { "" })),
            )
    }

    fn save_gain(&mut self, cx: &mut Context<Self>) {
        let Some((gain, db)) = self.dragging.take() else {
            return;
        };
        self.change(cx, |p| match gain {
            Gain::Preamp => p.set_replaygain_preamp(db),
            Gain::Untagged => p.set_replaygain_untagged(db),
        });
        cx.notify();
    }

    fn look_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let preferences = &self.state.read(cx).preferences;
        let scheme = preferences.color_scheme();
        let sort = preferences.sort_order();
        let schemes = [
            (ColorScheme::System, "System"),
            (ColorScheme::Light, "Light"),
            (ColorScheme::Dark, "Dark"),
        ];
        let sorts = [
            (
                SortOrder::Lexicographical,
                "Lexicographical",
                "Sorts using leading articles (A, An, The)",
            ),
            (
                SortOrder::Natural,
                "Natural",
                "Ignore leading articles (A, An, The)",
            ),
        ];
        vec![
            heading("Appearance").into_any_element(),
            div()
                .flex()
                .gap(px(16.))
                .children(schemes.into_iter().map(|(choice, label)| {
                    radio(label, label, choice == scheme, theme).on_click(cx.listener(
                        move |dialog, _, window, cx| {
                            let mut changed = false;
                            dialog.change(cx, |p| changed = p.set_color_scheme(choice));
                            if changed {
                                theme::set_scheme(choice);
                                window.refresh();
                            }
                        },
                    ))
                }))
                .into_any_element(),
            divider(theme).into_any_element(),
            heading("Sort Order").into_any_element(),
            div()
                .flex()
                .gap(px(16.))
                .children(sorts.into_iter().map(|(choice, label, tip)| {
                    radio(label, label, choice == sort, theme)
                        .tooltip(tooltip::text(tip))
                        .on_click(cx.listener(move |dialog, _, _, cx| {
                            if choice != sort {
                                dialog.change(cx, |p| p.set_sort_order(choice));
                                dialog.library.read(cx).library.resort();
                            }
                        }))
                }))
                .into_any_element(),
        ]
    }
}

fn drag_gain(this: &WeakEntity<PreferencesDialog>, gain: Gain, fraction: f32, cx: &mut App) {
    this.update(cx, |dialog, cx| {
        dialog.dragging = Some((gain, gain.db(fraction)));
        cx.notify();
    })
    .ok();
}

/// Removing a folder deletes its tracks from the library, and adding it back
/// gives them new ids, so this asks first, saying what else they leave.
fn confirm_remove(
    library: &Entity<LibraryState>,
    folder: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let listed = library.read(cx).library.listed_in_folder(&folder);
    let path = shown_path(&folder);
    let text = [
        format!(
            "Remove “{path}” from the library? Its tracks are also taken out of the queue, your playlists, and Recently Played, even if you add the folder again."
        ),
        listed,
        "The files themselves are not touched.".to_owned(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let library = library.clone();
    Dialog::confirm(
        "Remove Folder",
        text,
        "Remove",
        move |_, cx| library.read(cx).library.remove_folder(&folder),
        window,
        cx,
    );
}

fn confirm_restore_defaults(
    state: &Entity<PreferencesState>,
    library: &Entity<LibraryState>,
    window: &mut Window,
    cx: &mut App,
) {
    let (state, library) = (state.clone(), library.clone());
    Dialog::confirm(
        "Restore Defaults",
        "Set all preferences back to their defaults? Your library folders are kept.",
        "Restore",
        move |window, cx| {
            let sort = state.read(cx).preferences.sort_order();
            state.update(cx, |state, cx| {
                state.preferences.restore_defaults();
                cx.notify();
            });
            let preferences = &state.read(cx).preferences;
            theme::set_scheme(preferences.color_scheme());
            if preferences.sort_order() != sort {
                library.read(cx).library.resort();
            }
            window.refresh();
        },
        window,
        cx,
    );
}

impl Render for PreferencesDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let sections = [
            self.library_section(&theme, window, cx),
            self.scan_section(&theme, cx),
            self.output_section(&theme, cx),
            self.gain_section(&theme, cx),
            self.look_section(&theme, cx),
        ];
        let mut content = Vec::new();
        for (i, section) in sections.into_iter().enumerate() {
            if i > 0 {
                content.push(divider(&theme).into_any_element());
            }
            content.extend(section);
        }
        let body = div()
            .id("preferences-body")
            .flex_1()
            .min_h_0()
            .px(px(16.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            // At their own heights: the body scrolls rather than squeezes them.
            .children(
                content
                    .into_iter()
                    .map(|item| div().flex_none().child(item)),
            );
        // A column, so the body can take the height the frame leaves it.
        let body = with_bar("body-bar", body, &self.body_scroll, &theme, window, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col();
        let defaults = button("restore-defaults", "Restore Defaults…", false, true, &theme)
            .on_click(cx.listener(|dialog, _, window, cx| {
                confirm_restore_defaults(&dialog.state, &dialog.library, window, cx);
            }))
            .into_any_element();
        let close = button("close-preferences", "Close", true, true, &theme)
            .on_click(|_, window, cx| dialog::close(window, cx))
            .into_any_element();
        overlay(&self.focus)
            .child(frame(
                SharedString::from("Preferences"),
                560.,
                &theme,
                body,
                vec![defaults, close],
            ))
            .children(self.menu.render())
    }
}

#[cfg(test)]
#[path = "tests/preferences_test.rs"]
mod tests;
