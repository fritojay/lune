use super::*;

#[test]
fn a_pass_waits_then_moves_the_copy_into_place() {
    let at = |secs: f32| shift(Duration::from_secs_f32(secs), 352.);
    assert_eq!(at(0.), 0.);
    assert_eq!(at(1.9), 0.);
    assert!((at(3.) - 40.).abs() < 0.01);
    // 400 px at 40 px/s ends 12 s in, where the next pass waits again.
    assert!((at(11.99) - 399.6).abs() < 0.1);
    assert_eq!(at(12.5), 0.);
}
