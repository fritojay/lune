use lune_core::SCROLL_SPEEDS;

use super::*;

#[test]
fn a_scroll_speed_from_qml_is_clamped_even_when_negative() {
    assert_eq!(scroll_speed_from_qml(4), 4);
    assert_eq!(scroll_speed_from_qml(-5), *SCROLL_SPEEDS.start());
    assert_eq!(scroll_speed_from_qml(0), *SCROLL_SPEEDS.start());
    assert_eq!(scroll_speed_from_qml(i32::MAX), *SCROLL_SPEEDS.end());
}
