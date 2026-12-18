//! A slider like Qt's Fusion one: a groove, the part up to the value in
//! the highlight, and a round handle. While it is dragged it follows the
//! pointer anywhere in the window, as gpui's scrollbars do.

use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Window, canvas, div, prelude::*, px, relative,
};

use crate::theme::Theme;

const HANDLE: f32 = 14.;
const GROOVE: f32 = 4.;

/// Gets the value, from 0 to 1, where the pointer is.
type Listener = Rc<dyn Fn(f32, &mut Window, &mut App)>;

pub struct Slider {
    value: f32,
    vertical: bool,
    enabled: bool,
    /// Whether a drag started here is under way: only then does it follow
    /// the pointer outside.
    dragging: bool,
    on_press: Option<Listener>,
    on_drag: Option<Listener>,
    on_release: Option<Listener>,
}

/// A slider at `value`, from 0 to 1.
pub fn slider(value: f32) -> Slider {
    Slider {
        value: value.clamp(0., 1.),
        vertical: false,
        enabled: true,
        dragging: false,
        on_press: None,
        on_drag: None,
        on_release: None,
    }
}

impl Slider {
    pub fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn dragging(mut self, dragging: bool) -> Self {
        self.dragging = dragging;
        self
    }

    pub fn on_press(mut self, f: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_press = Some(Rc::new(f));
        self
    }

    pub fn on_drag(mut self, f: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_drag = Some(Rc::new(f));
        self
    }

    pub fn on_release(mut self, f: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_release = Some(Rc::new(f));
        self
    }

    pub fn render(self, theme: &Theme) -> impl IntoElement {
        let Slider {
            value,
            vertical,
            enabled,
            dragging,
            on_press,
            on_drag,
            on_release,
        } = self;
        let filled = if enabled {
            theme.highlight
        } else {
            theme.tint(0.3)
        };
        // The track runs between the handle's centers at 0 and at 1.
        let half = px(HANDLE / 2.);
        let inset = px((HANDLE - GROOVE) / 2.);
        let handle = div()
            .absolute()
            .size(px(HANDLE))
            .rounded_full()
            .bg(theme.base)
            .border_1()
            .border_color(theme.tint(0.4));
        let (track, groove, fill, handle, area) = if vertical {
            (
                div().absolute().top(half).bottom(half).left_0().right_0(),
                div().absolute().left(inset).w(px(GROOVE)).h_full(),
                div()
                    .absolute()
                    .left(inset)
                    .w(px(GROOVE))
                    .bottom_0()
                    .h(relative(value)),
                handle.left_0().bottom(relative(value)).mb(-half),
                div().w(px(HANDLE)).h_full(),
            )
        } else {
            (
                div().absolute().left(half).right(half).top_0().bottom_0(),
                div().absolute().top(inset).h(px(GROOVE)).w_full(),
                div()
                    .absolute()
                    .top(inset)
                    .h(px(GROOVE))
                    .left_0()
                    .w(relative(value)),
                handle.top_0().left(relative(value)).ml(-half),
                div().h(px(HANDLE)).w_full(),
            )
        };
        let track = track
            .child(groove.rounded_full().bg(theme.tint(0.2)))
            .child(fill.rounded_full().bg(filled))
            .child(handle);
        let input = canvas(
            |bounds, _, _| bounds,
            move |_, bounds: Bounds<Pixels>, window, _| {
                if !enabled {
                    return;
                }
                let at = move |point: Point<Pixels>| -> f32 {
                    let inner = bounds.size.map(|s| s - px(HANDLE));
                    let fraction = if vertical {
                        1. - f32::from(point.y - bounds.top() - px(HANDLE / 2.))
                            / f32::from(inner.height)
                    } else {
                        f32::from(point.x - bounds.left() - px(HANDLE / 2.))
                            / f32::from(inner.width)
                    };
                    fraction.clamp(0., 1.)
                };
                if let Some(press) = on_press {
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && bounds.contains(&event.position)
                        {
                            press(at(event.position), window, cx);
                        }
                    });
                }
                if !dragging {
                    return;
                }
                if let Some(drag) = on_drag {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.pressed_button == Some(MouseButton::Left)
                        {
                            drag(at(event.position), window, cx);
                        }
                    });
                }
                if let Some(release) = on_release {
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            release(at(event.position), window, cx);
                        }
                    });
                }
            },
        )
        .absolute()
        .size_full();
        area.relative()
            .when(enabled, |area| area.cursor_pointer())
            .child(track)
            .child(input)
    }
}
