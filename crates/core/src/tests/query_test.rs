use super::*;

#[test]
fn a_track_whose_stored_tags_are_unreadable_still_has_its_properties() {
    let dir = crate::test_util::TempDir::new();
    dir.write("1.wav", &crate::test_util::wav_bytes(1000));
    let mut conn = crate::db::open_in_memory().unwrap();
    crate::scan::scan(&mut conn, dir.path(), crate::ScanMode::Quick, &mut |_| {}).unwrap();
    let id = track_list(&conn).unwrap()[0].id;
    conn.execute("UPDATE track_tags SET json = '{not json'", [])
        .unwrap();

    let properties = track_properties(&conn, id).unwrap().unwrap();
    assert_eq!(properties.details, None);
    assert_eq!(properties.codec, "wav");
}

#[test]
fn an_id_no_track_has_has_no_properties() {
    let conn = crate::db::open_in_memory().unwrap();
    assert_eq!(track_properties(&conn, 1).unwrap(), None);
    assert_eq!(track_properties(&conn, -1).unwrap(), None);
}
