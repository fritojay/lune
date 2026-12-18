use super::*;

#[test]
fn a_menu_shows_a_name_as_written() {
    for (name, shown) in [
        ("Mix", "Mix"),
        ("Rock & Roll", "Rock && Roll"),
        ("<b>Loud</b>", "<\u{2060}b>Loud<\u{2060}/b>"),
    ] {
        assert_eq!(menu_text(name), shown);
    }
}
