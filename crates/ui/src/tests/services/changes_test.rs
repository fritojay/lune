use super::*;

#[test]
fn each_change_is_taken_once_in_the_order_first_made() {
    let changes = Changes::default();
    let shared = changes.clone();
    changes.add(Change::View);
    shared.add(Change::Queue);
    changes.add(Change::View);
    assert_eq!(changes.take(), [Change::View, Change::Queue]);
    assert_eq!(shared.take(), []);
}
