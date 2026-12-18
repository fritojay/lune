//! Elements that report where their parent was laid out, for the code that
//! needs a size or position before it can draw.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Bounds, IntoElement, Pixels, Styled, Window, canvas};

/// Calls `laid_out` with its parent's bounds each time it is laid out.
pub fn on_layout(laid_out: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static) -> impl IntoElement {
    canvas(
        move |bounds, window, _| laid_out(bounds, window),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Records where its parent was laid out in `bounds`.
pub fn record_bounds(bounds: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    on_layout(move |laid_out, _| bounds.set(laid_out))
}

/// Records its parent's width in `width`, drawing again when it changes so
/// the next frame is laid out for it. (A window can't be redrawn while it is
/// drawing.)
pub fn record_width(width: Rc<Cell<Pixels>>) -> impl IntoElement {
    on_layout(move |bounds, window| {
        if width.replace(bounds.size.width) != bounds.size.width {
            window.on_next_frame(|window, _| window.refresh());
        }
    })
}
