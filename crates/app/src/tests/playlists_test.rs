use gpui::{IntoElement, Render, TestAppContext, div};

use super::*;
use crate::dialog;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

#[test]
fn only_a_path_without_a_type_gets_the_playlist_type() {
    assert_eq!(
        with_type(Path::new("/music/Road Trip")),
        Some(PathBuf::from("/music/Road Trip.m3u8"))
    );
    assert_eq!(with_type(Path::new("/music/Road Trip.m3u")), None);
    assert_eq!(with_type(Path::new("/music/Road Trip.m3u8")), None);
}

#[gpui::test]
#[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
fn a_file_under_the_added_type_is_replaced_only_once_confirmed(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("lune-app-export-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let kept = dir.join("Kept.m3u8");
    std::fs::write(&kept, "#EXTM3U\n").unwrap();
    let lune = cx.update(crate::test_util::lune);
    let (_, cx) = cx.add_window_view(|_, _| Blank);
    // No such playlist, so nothing is written even once asked.
    let id: ListId = "-1".parse().unwrap();
    let asked = |name: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            export_to(&lune, id, dir.join(name), window, cx);
            let asked = !dialog::shown(cx).is_empty();
            dialog::close(window, cx);
            asked
        })
    };
    assert!(asked("Kept", cx));
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "#EXTM3U\n");
    assert!(!asked("New", cx));
    assert!(!asked("Kept.m3u8", cx));
    std::fs::remove_dir_all(&dir).unwrap();
}
