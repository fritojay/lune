use super::*;

use crate::test_util::QueuedCalls;

struct Object {
    state: u32,
    shown: Vec<u32>,
}

#[test]
fn a_part_runs_each_call_on_the_state_then_shows_it_on_the_object() {
    let queued = QueuedCalls::default();
    let part = AnyUiThread::new(Part::new(
        queued.clone(),
        |object: &mut Object| &mut object.state,
        |object| object.shown.push(object.state),
    ));
    part.invoke(|state| *state += 1);
    part.clone().invoke(|state| *state *= 10);
    let mut object = Object {
        state: 0,
        shown: Vec::new(),
    };
    assert_eq!(queued.run(&mut object), 2);
    assert_eq!(object.shown, [1, 10]);
}
