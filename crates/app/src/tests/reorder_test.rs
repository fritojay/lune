use gpui::{point, px, size};

use super::*;

#[test]
fn a_drag_lands_before_the_row_from_its_upper_half_and_after_it_from_its_lower() {
    let bounds = Bounds::new(point(px(0.), px(100.)), size(px(300.), px(20.)));
    let at = |y: f32| landing(4, bounds, point(px(50.), px(y)));
    assert_eq!(at(101.), Some(4));
    assert_eq!(at(110.), Some(4));
    assert_eq!(at(111.), Some(5));
    assert_eq!(at(119.), Some(5));
    assert_eq!(at(130.), None);
}
