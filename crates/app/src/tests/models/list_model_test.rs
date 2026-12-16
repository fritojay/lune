use proptest::prelude::*;

use super::*;

const ROLES: &[Role<i32>] = &[
    ("same", |n| QVariant::from(n)),
    ("doubled", |n| QVariant::from(&(n * 2))),
];

#[test]
fn roles_are_numbered_from_the_user_role_in_table_order() {
    let names = role_names(ROLES);
    assert_eq!(names.len(), ROLES.len() as isize);
    for (id, (name, _)) in (0x0100..).zip(ROLES) {
        assert_eq!(
            names.get(&id).map(|n| n.to_string()),
            Some(name.to_string())
        );
    }
}

proptest! {
    #[test]
    fn a_row_finds_the_item_at_its_position_and_any_other_row_none(
        items in prop::collection::vec(any::<u8>(), 0..6),
        row in prop_oneof![-2..8, Just(i32::MIN), Just(i32::MAX)],
    ) {
        let at = items
            .iter()
            .enumerate()
            .find(|&(i, _)| i64::try_from(i) == Ok(i64::from(row)))
            .map(|(_, item)| item);
        prop_assert_eq!(item(&items, row), at);
    }
}

#[test]
fn data_reads_the_role_of_the_row() {
    assert_eq!(data(ROLES, Some(&21), 0x0101).value::<i32>(), Some(42));
}

#[test]
fn a_missing_row_or_unknown_role_has_no_data() {
    for (row, role) in [
        (None, 0x0100),
        (Some(&1), 0x0100 - 1),
        (Some(&1), 0x0100 + 2),
        (Some(&1), i32::MIN),
        (Some(&1), -1),
    ] {
        assert!(data(ROLES, row, role).is_null(), "{row:?} {role}");
    }
}

#[test]
fn the_row_count_is_the_length_capped_at_i32_max() {
    assert_eq!(row_count(3, &QModelIndex::default()), 3);
    assert_eq!(row_count(usize::MAX, &QModelIndex::default()), i32::MAX);
}
