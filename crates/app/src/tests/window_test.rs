use gpui::{Bounds, point, px, size};

use super::*;

/// A 1000-wide window from x = 100: 600 of it is room the panes can take.
fn panes() -> Bounds<Pixels> {
    Bounds::new(point(px(100.), px(0.)), size(px(1000.), px(800.)))
}

#[test]
fn the_filter_pane_follows_the_divider_within_its_bounds() {
    let width = |x: f32, queue| pane_width(Divider::Filter, px(x), panes(), 0., queue);
    assert_eq!(width(400., None), 300.);
    assert_eq!(width(120., None), MIN_FILTER_WIDTH);
    assert_eq!(width(1000., None), 600.);
    assert_eq!(width(1000., Some(250.)), 350.);
}

#[test]
fn the_queue_follows_the_divider_within_its_bounds() {
    let width = |x: f32| pane_width(Divider::Queue, px(x), panes(), 250., None);
    assert_eq!(width(800.), 300.);
    assert_eq!(width(1050.), MIN_QUEUE_WIDTH);
    assert_eq!(width(200.), 350.);
}

#[test]
fn panes_keep_their_minimums_in_a_window_too_narrow_for_them() {
    let narrow = Bounds::new(point(px(0.), px(0.)), size(px(500.), px(800.)));
    assert_eq!(
        pane_width(Divider::Filter, px(400.), narrow, 0., Some(200.)),
        MIN_FILTER_WIDTH
    );
    assert_eq!(
        pane_width(Divider::Queue, px(0.), narrow, 300., None),
        MIN_QUEUE_WIDTH
    );
}

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui::test]
fn a_window_closed_before_the_app_quits_is_still_saved(cx: &mut gpui::TestAppContext) {
    thread_local!(static SAVED: Cell<u32> = const { Cell::new(0) });
    let window = cx.add_window(|_, _| Empty);
    window
        .update(cx, |_, window, cx| {
            at_quit(cx.entity(), cx, |_, _| SAVED.set(SAVED.get() + 1));
            window.remove_window();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    cx.quit();
    assert_eq!(SAVED.get(), 1);
}

#[gpui::test]
fn the_select_all_key_selects_tracks_unless_typing(cx: &mut gpui::TestAppContext) {
    let lune = cx.update(crate::test_util::lune);
    cx.update(shortcuts::bind_keys);
    let layout = WindowState::default();
    let shown = lune.clone();
    let (main, cx) = cx.add_window_view(|_, cx| MainWindow::new(shown, &layout, cx));
    let catalog = crate::test_util::synthetic_catalog(20);
    cx.update(|_, cx| {
        lune.update(cx, |lune| {
            lune.apply(lune_ui::services::library::Update::Library(catalog));
        });
    });
    let press_in = |focus: FocusHandle, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| window.focus(&focus, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("secondary-a");
        main.read_with(cx, |main, cx| {
            main.tracks.read(cx).track_rows.selection.rows().len()
        })
    };
    let (search, window) = main.read_with(cx, |main, cx| {
        (main.search.focus_handle(cx), main.focus.clone())
    });
    assert_eq!(press_in(search, cx), 0);
    assert_eq!(press_in(window, cx), 20);
}

#[gpui::test]
fn a_position_tick_redraws_only_the_player_bar(cx: &mut gpui::TestAppContext) {
    let lune = cx.update(crate::test_util::lune);
    let layout = WindowState::default();
    let main = cx.new(|cx| MainWindow::new(lune.clone(), &layout, cx));
    let drawn = Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|cx| {
        fn watch<T: 'static>(
            name: &'static str,
            view: &Entity<T>,
            drawn: &Rc<std::cell::RefCell<Vec<&'static str>>>,
            cx: &mut App,
        ) {
            let drawn = Rc::clone(drawn);
            cx.observe(view, move |_, _| drawn.borrow_mut().push(name))
                .detach();
        }
        let window = main.read(cx);
        let (search, grouping, filters) = (
            window.search.clone(),
            window.grouping.clone(),
            window.filters.clone(),
        );
        let (cover, tracks, line) = (
            window.cover.clone(),
            window.tracks.clone(),
            window.line.clone(),
        );
        let (player, queue) = (window.player.clone(), window.queue.clone());
        watch("window", &main, &drawn, cx);
        watch("search", &search, &drawn, cx);
        watch("grouping", &grouping, &drawn, cx);
        watch("filters", &filters, &drawn, cx);
        watch("cover", &cover, &drawn, cx);
        watch("tracks", &tracks, &drawn, cx);
        watch("line", &line, &drawn, cx);
        watch("player", &player, &drawn, cx);
        watch("queue", &queue, &drawn, cx);
    });
    cx.update(|cx| lune.emit(Change::Position, cx));
    cx.run_until_parked();
    assert_eq!(drawn.take(), ["player"]);
    cx.update(|cx| lune.emit(Change::Browse, cx));
    cx.run_until_parked();
    assert!(!drawn.take().contains(&"player"));
}
