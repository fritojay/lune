use super::*;

#[test]
fn a_gain_slider_spans_its_range_in_half_db_steps() {
    assert_eq!(Gain::Preamp.db(0.), -20.);
    assert_eq!(Gain::Preamp.db(0.5), 0.);
    assert_eq!(Gain::Preamp.db(1.), 20.);
    assert_eq!(Gain::Preamp.db(0.26), -9.5);
    assert_eq!(Gain::Untagged.db(0.), -20.);
    assert_eq!(Gain::Untagged.db(1.), 0.);
    assert_eq!(Gain::Untagged.db(0.51), -10.);
}
