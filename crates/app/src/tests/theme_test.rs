use super::*;

#[test]
fn the_system_font_is_the_default_and_the_fallback_of_any_other() {
    let system = Font::default();
    assert_eq!(font_of(None), system);
    for family in ["Noto Sans", "No Such Font", ""] {
        let font = font_of(Some(family));
        assert_eq!(font.family, family);
        let fallbacks = font.fallbacks.unwrap();
        assert_eq!(fallbacks.fallback_list(), [system.family.to_string()]);
    }
}
