use lune_core::WindowState;

use super::*;
use crate::window::MainWindow;

#[gpui::test]
fn typing_past_the_edge_keeps_the_caret_in_the_field(cx: &mut gpui::TestAppContext) {
    let lune = cx.update(crate::test_util::lune);
    let layout = WindowState::default();
    let (main, cx) = cx.add_window_view(|_, cx| MainWindow::new(lune, &layout, cx));
    let search = main.read_with(cx, |main, _| main.search.clone());
    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    cx.run_until_parked();
    let text = "album_artist:\"the strokes\" ".repeat(4);
    cx.simulate_input(&text);
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    let field_end = cx.debug_bounds("search-help").unwrap().left();
    let caret = cx.update(|window, cx| {
        search.read(cx).text.clone().update(cx, |state, cx| {
            let end = text.len();
            state.bounds_for_range(end..end, Default::default(), window, cx)
        })
    });
    let caret = caret.unwrap().left();
    assert!(
        caret > px(0.) && caret < field_end,
        "{caret:?} {field_end:?}"
    );
}
