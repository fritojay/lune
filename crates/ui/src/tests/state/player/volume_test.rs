use super::*;

fn unmuted(level: f64) -> Volume {
    Volume {
        level,
        muted: false,
    }
}

#[test]
fn muting_silences_output_and_unmuting_restores_the_level() {
    let mut volume = unmuted(0.6);
    volume.toggle_mute();
    assert_eq!(volume.output(), 0.0);
    volume.toggle_mute();
    assert_eq!(volume, unmuted(0.6));
    assert_eq!(volume.output(), 0.6);
}

#[test]
fn choosing_a_level_while_muted_unmutes_at_that_level() {
    let mut volume = unmuted(0.6);
    volume.toggle_mute();
    volume.set_level(0.3);
    assert_eq!(volume, unmuted(0.3));
    assert_eq!(volume.output(), 0.3);
}

#[test]
fn muting_at_zero_stays_silent_either_way() {
    let mut volume = unmuted(0.0);
    volume.toggle_mute();
    assert_eq!(volume.output(), 0.0);
    volume.toggle_mute();
    assert_eq!(volume, unmuted(0.0));
}

#[test]
fn levels_are_clamped_and_a_non_finite_level_changes_nothing() {
    let mut volume = unmuted(0.5);
    volume.set_level(1.5);
    assert_eq!(volume, unmuted(1.0));
    volume.set_level(-0.2);
    assert_eq!(volume, unmuted(0.0));
    volume.set_level(0.4);
    volume.toggle_mute();
    let muted = volume;
    for level in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        volume.set_level(level);
        assert_eq!(volume, muted, "{level}");
    }
}
