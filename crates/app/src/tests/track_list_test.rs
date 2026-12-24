//! The track pane over a synthetic library, laid out and drawn headless
//! with the platform's text system but no GPU: where it keeps its place,
//! and a benchmark of its frames (`--ignored --nocapture` to see them).

use std::time::{Duration, Instant};

use gpui::{
    Entity, ListOffset, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
    point, px, size,
};
use lune_core::Catalog;
use lune_ui::services::session;

use super::*;
use crate::filter_pane::FilterPane;
use crate::library::LibraryState;
use crate::player_bar::PlayerBar;

const TRACKS: usize = 100_000;
/// Pixels a frame of steady scrolling moves: 3000 a second at 60 frames.
const STEP: f32 = 50.;
const SCROLL_FRAMES: usize = 300;
const JUMPS: usize = 100;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system())
}

// The Mac platform may only be made on the main thread, which tests don't
// run on; its text system needs no platform.
#[cfg(target_os = "macos")]
fn text_system() -> std::sync::Arc<dyn gpui::PlatformTextSystem> {
    std::sync::Arc::new(gpui_apple::MacTextSystem::new())
}

#[cfg(not(target_os = "macos"))]
fn text_system() -> std::sync::Arc<dyn gpui::PlatformTextSystem> {
    gpui_platform::current_platform(true).text_system()
}

/// The pane in a 1280 by 800 window.
fn pane(cx: &mut TestAppContext) -> (Entity<TrackList>, &mut VisualTestContext) {
    let (list, cx) = cx.add_window_view(|_, cx| {
        let filters = cx.new(FilterPane::new);
        let player = cx.new(|cx| PlayerBar::unopened(Rc::default(), cx));
        let library = cx.new(|_| LibraryState {
            library: lune_ui::state::library::Library::new(Rc::default()),
        });
        TrackList::new(filters, player, library, cx)
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    (list, cx)
}

fn synthetic_catalog(tracks: usize) -> Catalog {
    let mut library = lune_core::Library::open_in_memory().unwrap();
    lune_test::synthetic::generate(&mut library, tracks).unwrap();
    Catalog::new(library.track_list().unwrap())
}

/// The library loads again, as after a scan: the view is refreshed.
fn rescan(catalog: &Catalog, cx: &mut VisualTestContext) {
    session::set_catalog(catalog.clone());
    cx.run_until_parked();
    frame(cx);
}

#[test]
fn a_refreshed_view_keeps_the_list_where_it_was() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    let catalog = synthetic_catalog(2_000);
    rescan(&catalog, cx);
    let to = ListOffset {
        item_ix: 40,
        offset_in_item: px(10.),
    };
    list.read_with(cx, |list, _| list.rows.scroll_to(to));
    frame(cx);
    rescan(&catalog, cx);
    let top = list.read_with(cx, |list, _| list.rows.logical_scroll_top());
    assert_eq!(top.item_ix, to.item_ix);
}

#[test]
fn a_resized_grid_keeps_its_first_album_in_view() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    rescan(&synthetic_catalog(2_000), cx);
    list.update(cx, |list, cx| list.set_album_grid(true, cx));
    frame(cx);
    let (columns, row) = (list.read_with(cx, |list, _| list.grid.columns()), 20);
    list.read_with(cx, |list, _| {
        list.grid_rows.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    });
    frame(cx);
    cx.simulate_resize(size(px(800.), px(800.)));
    frame(cx);
    frame(cx);
    let (now, top) = list.read_with(cx, |list, _| {
        (
            list.grid.columns(),
            list.grid_rows.logical_scroll_top().item_ix,
        )
    });
    assert_ne!(now, columns, "the grid didn't relay");
    assert_eq!(top, row * columns / now);
}

#[test]
fn an_album_opened_in_the_grid_scrolls_its_tracks_into_view() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    rescan(&synthetic_catalog(2_000), cx);
    list.update(cx, |list, cx| list.set_album_grid(true, cx));
    frame(cx);
    frame(cx);

    click_cover(&list, 0, cx);
    let top = list.read_with(cx, |list, _| list.grid_rows.logical_scroll_top());
    assert_eq!((top.item_ix, top.offset_in_item), (0, px(0.)));

    let (mut fitted, mut too_tall) = (0, 0);
    // No row twice: a click on the open album closes it.
    for (height, starts) in [(900., [5, 11, 2]), (400., [20, 24, 17])] {
        cx.simulate_resize(size(px(1280.), px(height)));
        for start in starts {
            list.read_with(cx, |list, _| {
                list.grid_rows.scroll_to(ListOffset {
                    item_ix: start,
                    offset_in_item: px(0.),
                });
            });
            frame(cx);
            let row = list.read_with(cx, |list, _| {
                let bottom = list.grid_rows.viewport_bounds().bottom();
                (start..list.grid.row_count())
                    .take_while(|&row| {
                        list.grid_rows
                            .bounds_for_item(row)
                            .is_some_and(|bounds| bounds.top() + COVER_CENTER < bottom)
                    })
                    .last()
                    .unwrap()
            });
            click_cover(&list, row, cx);
            let (opened, pane) = list.read_with(cx, |list, _| {
                assert!(list.grid.open_album_id().is_some());
                (
                    list.grid_rows.bounds_for_item(row).unwrap(),
                    list.grid_rows.viewport_bounds(),
                )
            });
            let slack = px(0.5);
            if opened.size.height <= pane.size.height {
                fitted += 1;
                assert!(
                    opened.top() >= pane.top() - slack && opened.bottom() <= pane.bottom() + slack,
                    "row {row} at {opened:?} is cut off by {pane:?}"
                );
            } else {
                too_tall += 1;
                assert!(
                    (opened.top() - pane.top()).abs() <= slack,
                    "row {row} at {opened:?} doesn't start {pane:?}"
                );
            }
        }
    }
    assert!(
        fitted > 0 && too_tall > 0,
        "{fitted} fit, {too_tall} didn't"
    );
}

#[test]
fn the_album_the_last_run_left_open_opens_until_the_user_goes_elsewhere() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    let catalog = synthetic_catalog(2_000);
    let album = catalog.track(1_000).unwrap().album_id;
    list.update(cx, |list, cx| {
        list.saved_album = Some(album);
        list.set_album_grid(true, cx);
    });
    frame(cx);
    let open = |cx: &mut VisualTestContext| {
        list.read_with(cx, |list, _| {
            (list.grid.open_album_id(), list.album_to_save())
        })
    };
    assert_eq!(
        open(cx),
        (None, Some(album)),
        "forgotten before the library loads"
    );

    rescan(&catalog, cx);
    assert_eq!(open(cx), (Some(album), Some(album)));
    let shown = list.read_with(cx, |list, _| {
        let top = list.grid_rows.logical_scroll_top().item_ix;
        let pane = list.grid_rows.viewport_bounds();
        (top..list.grid.row_count())
            .take_while(|&row| {
                list.grid_rows
                    .bounds_for_item(row)
                    .is_some_and(|bounds| bounds.top() < pane.bottom())
            })
            .any(|row| list.grid.row(row).unwrap().open_tile.is_some())
    });
    assert!(shown, "the open album is out of view");

    // As when the saved search's matches arrive after the library.
    session::set_view((*session::view()).clone(), true);
    cx.run_until_parked();
    frame(cx);
    assert_eq!(open(cx), (Some(album), Some(album)));

    let filters = list.read_with(cx, |list, _| list.filters.clone());
    filters.update(cx, |filters, _| filters.browser.select(1));
    cx.run_until_parked();
    frame(cx);
    assert_eq!(open(cx), (None, None));
}

/// The middle of a cover, from the top of its grid row.
const COVER_CENTER: Pixels = px(ALBUM_PADDING + COVER_SIZE / 2.);

/// Clicks the first cover of grid row `row`, and draws until it settles.
fn click_cover(list: &Entity<TrackList>, row: usize, cx: &mut VisualTestContext) {
    let at = list.read_with(cx, |list, _| {
        let bounds = list.grid_rows.bounds_for_item(row).unwrap();
        let tile = bounds.size.width / list.grid.columns() as f32;
        point(bounds.left() + tile / 2., bounds.top() + COVER_CENTER)
    });
    cx.simulate_click(at, Modifiers::none());
    frame(cx);
    frame(cx);
}

#[test]
fn the_scroll_bar_over_the_rows_takes_the_pointer() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    rescan(&synthetic_catalog(2_000), cx);
    // On the bar, at the window's right edge, below the pane's header.
    let x = px(1280. - crate::scroll_bar::WIDTH / 2.);
    cx.simulate_mouse_move(point(x, px(300.)), None, Modifiers::none());
    cx.simulate_mouse_down(point(x, px(300.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(x, px(600.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_up(point(x, px(600.)), MouseButton::Left, Modifiers::none());
    frame(cx);
    let top = list.read_with(cx, |list, _| list.rows.logical_scroll_top().item_ix);
    assert!(top > 0, "the list didn't scroll");
}

#[test]
#[ignore = "a benchmark: run with --ignored --nocapture"]
fn the_track_pane_draws_a_large_library() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    let generating = Instant::now();
    let catalog = synthetic_catalog(TRACKS);
    println!("{TRACKS} tracks: generated in {:.1?}", generating.elapsed());
    let loading = Instant::now();
    session::set_catalog(catalog);
    cx.run_until_parked();
    let first = frame(cx);
    println!(
        "loaded and first frame in {:.1?} (the frame {first:.1?})",
        loading.elapsed()
    );
    let albums = list.read_with(cx, |list, _| list.albums.len());
    assert!(albums > 5_000, "{albums} albums");

    let scroll = phase(cx, SCROLL_FRAMES, |cx| {
        list.read_with(cx, |list, _| list.rows.scroll_by(px(STEP)));
    });
    report("scroll", &scroll);
    let top = list.read_with(cx, |list, _| list.rows.logical_scroll_top().item_ix);
    assert!(top > 0, "the list didn't scroll");

    let mut jump = 0;
    let jumps = phase(cx, JUMPS, |cx| {
        // Spread over the list, in no order.
        jump = (jump + albums * 7 / 17) % albums;
        list.read_with(cx, |list, _| {
            list.rows.scroll_to(ListOffset {
                item_ix: jump,
                offset_in_item: px(0.),
            });
        });
    });
    report("jump", &jumps);

    list.update(cx, |list, cx| list.set_album_grid(true, cx));
    frame(cx);
    assert!(list.read_with(cx, |list, _| list.grid_shown));
    let grid = phase(cx, SCROLL_FRAMES, |cx| {
        list.read_with(cx, |list, _| list.grid_rows.scroll_by(px(STEP)));
    });
    report("grid", &grid);
}

/// Draws `frames` frames, calling `step` before each, and returns how long
/// each took.
fn phase(
    cx: &mut VisualTestContext,
    frames: usize,
    mut step: impl FnMut(&mut VisualTestContext),
) -> Vec<Duration> {
    (0..frames)
        .map(|_| {
            step(cx);
            frame(cx)
        })
        .collect()
}

/// Renders, lays out and paints the window, as for a frame on screen.
fn frame(cx: &mut VisualTestContext) -> Duration {
    cx.update(|window, cx| {
        window.refresh();
        let started = Instant::now();
        window.draw(cx).clear(cx);
        started.elapsed()
    })
}

fn report(name: &str, frames: &[Duration]) {
    let mut sorted = frames.to_vec();
    sorted.sort();
    let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
    let mean = frames.iter().sum::<Duration>() / frames.len() as u32;
    println!(
        "{name}: {} frames, mean {mean:.2?}, median {:.2?}, 95th {:.2?}, max {:.2?}",
        frames.len(),
        at(0.5),
        at(0.95),
        at(1.),
    );
}
