//! The now-playing bar: the transport, the volume and the queue button, and
//! the seek bar. The line above it is [`NowPlayingLine`]'s.
//!
//! [`NowPlayingLine`]: crate::now_playing_line::NowPlayingLine

use gpui::{
    Anchor, App, Context, Div, EventEmitter, FocusHandle, IntoElement, KeyDownEvent, MouseButton,
    Render, Rgba, SharedString, Stateful, WeakEntity, Window, anchored, deferred, div, point,
    prelude::*, px,
};

use lune_core::Repeat;
use lune_ui::services::changes::Change;
use lune_ui::state::player::Player;

use crate::icons::icon;
use crate::lune::LuneEntity;
use crate::slider::slider;
use crate::theme::Theme;
use crate::tooltip;

/// The queue button was toggled: see `queue_shown`.
pub struct QueueToggled;

pub struct PlayerBar {
    lune: LuneEntity,
    /// Where the seek bar is being dragged to, in seconds.
    seeking: Option<f64>,
    volume_open: bool,
    /// The volume popup's, which takes Up, Down and Escape while it shows,
    /// and what had the focus before.
    volume_focus: FocusHandle,
    focus_before_volume: Option<FocusHandle>,
    /// Whether the volume slider is being dragged.
    adjusting_volume: bool,
    /// So pressing the speaker while the volume shows doesn't close it
    /// first, only for the press to open it again.
    speaker_hovered: bool,
    pub queue_shown: bool,
}

impl EventEmitter<QueueToggled> for PlayerBar {}

/// The track playing, and its artist and album.
pub fn heading(player: &Player) -> (SharedString, Option<SharedString>) {
    if player.has_track() {
        (
            player.title().to_owned().into(),
            Some(format!("{} — {}", player.artist(), player.album()).into()),
        )
    } else if player.available() {
        ("Nothing playing".into(), None)
    } else {
        ("No audio output".into(), None)
    }
}

impl PlayerBar {
    /// Follows playback, its position too.
    pub fn new(lune: LuneEntity, cx: &mut Context<Self>) -> Self {
        lune.on_change(cx, |_, change, cx| {
            if matches!(change, Change::Playback | Change::Position) {
                cx.notify();
            }
        })
        .detach();
        Self {
            queue_shown: lune.read(cx).saved_window().queue_shown,
            lune,
            seeking: None,
            volume_open: false,
            volume_focus: cx.focus_handle(),
            focus_before_volume: None,
            adjusting_volume: false,
            speaker_hovered: false,
        }
    }

    fn player<'a>(&self, cx: &'a App) -> &'a Player {
        self.lune.read(cx).player()
    }

    fn act(&self, cx: &mut App, act: impl FnOnce(&mut Player)) {
        self.lune.update(cx, |lune| act(lune.player_mut()));
    }

    fn transport(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player(cx);
        let (repeat, shuffle) = (player.repeat(), player.shuffle());
        let (play_enabled, playing) = (player.available(), player.playing());
        let play = div()
            .id("play")
            .size(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(theme.highlighted_text)
            .child(icon(
                if playing { "pause" } else { "play" },
                px(20.),
                theme.highlighted_text,
            ));
        let play = play.tooltip(tooltip::live(cx, |bar: &Self, cx| {
            if bar.player(cx).playing() {
                "Pause"
            } else {
                "Play"
            }
            .into()
        }));
        let play = if play_enabled {
            play.bg(theme.highlight)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.act(cx, Player::toggle_pause);
                }))
        } else {
            play.bg(theme.tint(0.25))
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                tool_button("shuffle", "shuffle", toggled(shuffle, theme), theme)
                    .tooltip(tooltip::live(cx, |bar: &Self, cx| {
                        if bar.player(cx).shuffle() {
                            "Shuffle is on"
                        } else {
                            "Shuffle is off"
                        }
                        .into()
                    }))
                    .on_click(cx.listener(|bar, _, _, cx| {
                        let on = !bar.player(cx).shuffle();
                        bar.act(cx, |player| player.set_shuffle(on));
                    })),
            )
            .child(
                tool_button("previous", "previous", theme.text, theme)
                    .tooltip(tooltip::text("Previous"))
                    .on_click(cx.listener(|bar, _, _, cx| {
                        bar.act(cx, Player::previous);
                    })),
            )
            .child(play)
            .child(
                tool_button("next", "next", theme.text, theme)
                    .tooltip(tooltip::text("Next"))
                    .on_click(cx.listener(|bar, _, _, cx| {
                        bar.act(cx, Player::next);
                    })),
            )
            .child(
                tool_button(
                    "repeat",
                    if repeat == Repeat::One {
                        "repeat-one"
                    } else {
                        "repeat"
                    },
                    toggled(repeat != Repeat::Off, theme),
                    theme,
                )
                .tooltip(tooltip::live(cx, |bar: &Self, cx| {
                    match bar.player(cx).repeat() {
                        Repeat::Off => "Repeat is off",
                        Repeat::All => "Repeating the queue",
                        Repeat::One => "Repeating this track",
                    }
                    .into()
                }))
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.act(cx, Player::cycle_repeat);
                })),
            )
    }

    fn volume(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player(cx);
        let level = player.volume();
        let name = if player.muted() {
            "volume-muted"
        } else if level < 0.5 {
            "volume-low"
        } else {
            "volume-high"
        };
        let this = cx.entity().downgrade();
        let set_volume = move |this: &WeakEntity<Self>, value: f32, cx: &mut App| {
            this.update(cx, |bar, cx| {
                bar.act(cx, |player| player.set_volume(f64::from(value)));
            })
            .ok();
        };
        let popup = self.volume_open.then(|| {
            let (press, drag, release) = (this.clone(), this.clone(), this.clone());
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .offset(point(px(-6.), px(-4.)))
                    .child(
                        div()
                            .id("volume-popup")
                            .track_focus(&self.volume_focus)
                            .key_context("VolumePopup")
                            // A tenth a press.
                            .on_key_down(cx.listener(|bar, event: &KeyDownEvent, window, cx| {
                                let volume = bar.player(cx).volume();
                                match event.keystroke.key.as_str() {
                                    "up" => bar.act(cx, |p| p.set_volume((volume + 0.1).min(1.))),
                                    "down" => bar.act(cx, |p| p.set_volume((volume - 0.1).max(0.))),
                                    "escape" => {
                                        bar.volume_open = false;
                                        if let Some(before) = bar.focus_before_volume.take() {
                                            window.focus(&before, cx);
                                        }
                                    }
                                    _ => return,
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .p_2()
                            .h(px(136.))
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.window)
                            .shadow_md()
                            .on_mouse_down_out(cx.listener(|bar, _, _, cx| {
                                if !bar.speaker_hovered && !bar.adjusting_volume {
                                    bar.volume_open = false;
                                    cx.notify();
                                }
                            }))
                            .child(
                                slider(level as f32)
                                    .vertical()
                                    .dragging(self.adjusting_volume)
                                    .on_press(move |value, _, cx| {
                                        press.update(cx, |bar, _| bar.adjusting_volume = true).ok();
                                        set_volume(&press, value, cx);
                                    })
                                    .on_drag(move |value, _, cx| set_volume(&drag, value, cx))
                                    .on_release(move |_, _, cx| {
                                        release
                                            .update(cx, |bar, cx| {
                                                bar.adjusting_volume = false;
                                                cx.notify();
                                            })
                                            .ok();
                                    })
                                    .render(theme),
                            ),
                    ),
            )
            .priority(1)
        });
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .relative()
                    .child(
                        tool_button("speaker", name, theme.text, theme)
                            .on_hover(cx.listener(|bar, hovered: &bool, _, _| {
                                bar.speaker_hovered = *hovered;
                            }))
                            .on_click(cx.listener(|bar, _, window, cx| {
                                if bar.volume_open {
                                    bar.act(cx, Player::toggle_mute);
                                } else {
                                    bar.volume_open = true;
                                    bar.focus_before_volume = window.focused(cx);
                                    window.focus(&bar.volume_focus, cx);
                                }
                                cx.notify();
                            })),
                    )
                    // Anchored at the button's top edge, so it opens above it.
                    .children(popup.map(|popup| div().absolute().top_0().left_0().child(popup))),
            )
            .child(
                div()
                    .w(px(36.))
                    .text_color(theme.muted())
                    .child(format!("{}%", (level * 100.).round())),
            )
    }

    fn seek_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player(cx);
        let has_track = player.has_track();
        let duration = player.duration().max(0.);
        let position = self.seeking.unwrap_or(player.position());
        let (position_text, duration_text) = (player.clock(position), player.clock(duration));
        let fraction = if duration > 0. {
            position / duration
        } else {
            0.
        };
        let this = cx.entity().downgrade();
        let (press, drag, release) = (this.clone(), this.clone(), this);
        let clock = |text: String| {
            div()
                .w(px(44.))
                .flex_none()
                .text_color(theme.muted())
                .child(text)
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(clock(position_text).text_right())
            .child(
                div().flex_1().child(
                    slider(fraction as f32)
                        .enabled(has_track)
                        .dragging(self.seeking.is_some())
                        .on_press(move |value, _, cx| {
                            press
                                .update(cx, |bar, cx| {
                                    bar.seeking =
                                        Some(f64::from(value) * bar.player(cx).duration());
                                    cx.notify();
                                })
                                .ok();
                        })
                        .on_drag(move |value, _, cx| {
                            drag.update(cx, |bar, cx| {
                                bar.seeking = Some(f64::from(value) * bar.player(cx).duration());
                                cx.notify();
                            })
                            .ok();
                        })
                        .on_release(move |value, _, cx| {
                            release
                                .update(cx, |bar, cx| {
                                    bar.seeking = None;
                                    let to = f64::from(value) * bar.player(cx).duration();
                                    bar.act(cx, |player| player.seek(to));
                                    cx.notify();
                                })
                                .ok();
                        })
                        .render(theme),
                ),
            )
            .child(clock(duration_text))
    }
}

/// A toggle's icon color: the highlight while it is on.
fn toggled(on: bool, theme: &Theme) -> Rgba {
    if on { theme.accent() } else { theme.text }
}

/// A flat button with a 20 px icon.
pub fn tool_button(id: &'static str, name: &str, color: Rgba, theme: &Theme) -> Stateful<Div> {
    let hover = theme.hover();
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, px(20.), color))
}

impl Render for PlayerBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let queue_shown = self.queue_shown;
        let queue = tool_button("queue", "queue", theme.text, &theme)
            .when(queue_shown, |b| b.bg(theme.hover()))
            .tooltip(tooltip::live(cx, |bar: &Self, _| {
                if bar.queue_shown {
                    "Hide Queue"
                } else {
                    "Show Queue"
                }
                .into()
            }))
            .on_click(cx.listener(|bar, _, _, cx| {
                bar.queue_shown = !bar.queue_shown;
                cx.emit(QueueToggled);
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px(px(10.))
            .pt_1()
            .pb(px(10.))
            .bg(theme.window)
            // Stops a click in the bar from reaching the list behind.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .relative()
                    .flex()
                    .justify_center()
                    .child(self.transport(&theme, cx))
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(self.volume(&theme, cx))
                            .child(queue),
                    ),
            )
            .child(self.seek_bar(&theme, cx))
    }
}
