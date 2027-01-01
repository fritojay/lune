//! The track pane over a synthetic library, laid out and drawn headless
//! with the platform's text system but no GPU: where it keeps its place,
//! and a benchmark of its frames (`--ignored --nocapture` to see them).

use std::time::{Duration, Instant};

use gpui::{
    Entity, ListOffset, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
    point, px, size,
};
use lune_core::Source;
use lune_ui::services::library::Update;
use lune_ui::state::sources::Tab;

use super::*;
use crate::test_util::{self, synthetic_catalog};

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
        let lune = test_util::lune(cx);
        TrackList::new(lune, cx)
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    (list, cx)
}

fn on_lune(
    list: &Entity<TrackList>,
    cx: &mut VisualTestContext,
    act: impl FnOnce(&mut lune_ui::lune::Lune),
) {
    let lune = list.read_with(cx, |list, _| list.lune.clone());
    cx.update(|_, cx| lune.update(cx, act));
    cx.run_until_parked();
}

/// The library loads again, as after a scan: the view is refreshed.
fn rescan(list: &Entity<TrackList>, catalog: &Catalog, cx: &mut VisualTestContext) {
    on_lune(list, cx, |lune| {
        lune.apply(Update::Library(catalog.clone()));
    });
    frame(cx);
}

#[test]
fn a_refreshed_view_keeps_the_list_where_it_was() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    let catalog = synthetic_catalog(2_000);
    rescan(&list, &catalog, cx);
    let to = ListOffset {
        item_ix: 40,
        offset_in_item: px(10.),
    };
    list.read_with(cx, |list, _| list.rows.scroll_to(to));
    frame(cx);
    rescan(&list, &catalog, cx);
    let top = list.read_with(cx, |list, _| list.rows.logical_scroll_top());
    assert_eq!(top.item_ix, to.item_ix);
}

#[test]
fn a_resized_grid_keeps_its_first_album_in_view() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    rescan(&list, &synthetic_catalog(2_000), cx);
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
    rescan(&list, &synthetic_catalog(2_000), cx);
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

    rescan(&list, &catalog, cx);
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
    on_lune(&list, cx, |lune| {
        let Source::Library(grouping) = lune.browser().source() else {
            panic!("a playlist shows");
        };
        lune.show_source(Tab::Grouping(grouping));
        assert!(lune.browser().as_saved());
    });
    frame(cx);
    assert_eq!(open(cx), (Some(album), Some(album)));

    on_lune(&list, cx, |lune| lune.select(1));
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

fn selected(list: &Entity<TrackList>, cx: &mut VisualTestContext) -> Vec<usize> {
    list.read_with(cx, |list, _| {
        list.track_rows.selection.rows().rows().collect()
    })
}

#[test]
fn select_all_takes_the_view_in_the_list_and_the_open_album_in_the_grid() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    list.update(cx, TrackList::select_all);
    assert!(selected(&list, cx).is_empty(), "nothing has loaded");
    rescan(&list, &synthetic_catalog(2_000), cx);
    list.update(cx, TrackList::select_all);
    assert_eq!(selected(&list, cx), (0..2_000).collect::<Vec<_>>());

    list.update(cx, |list, cx| {
        list.track_rows.selection.edit(Rows::clear);
        list.set_album_grid(true, cx);
    });
    frame(cx);
    frame(cx);
    list.update(cx, TrackList::select_all);
    assert!(selected(&list, cx).is_empty(), "no album is open");
    click_cover(&list, 1, cx);
    list.update(cx, TrackList::select_all);
    let album = list.read_with(cx, |list, cx| {
        list.view(cx).albums[list.grid.columns()].clone()
    });
    assert_eq!(selected(&list, cx), album.collect::<Vec<_>>());

    let beside_tile = list.read_with(cx, |list, _| {
        list.grid_rows.bounds_for_item(1).unwrap().origin + point(px(2.), COVER_CENTER)
    });
    cx.simulate_click(beside_tile, Modifiers::none());
    assert!(selected(&list, cx).is_empty(), "blank space deselects");
    assert!(list.read_with(cx, |list, _| list.grid.open_album_id().is_some()));
}

#[test]
fn a_click_on_a_cover_selects_the_album_across_its_discs_and_one_under_it_deselects() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    let catalog = synthetic_catalog(2_000);
    rescan(&list, &catalog, cx);
    let (row, album) = list.read_with(cx, |list, cx| {
        let discs = |row: &usize| list.albums.get(*row).unwrap().disc_starts().len();
        let row = (0..list.albums.len()).find(|row| discs(row) > 1).unwrap();
        let album = list.albums.get(row).unwrap();
        assert!(album.is_header());
        let first = album.first_index();
        let albums = &list.view(cx).albums;
        let range = albums.iter().find(|range| range.start == first).unwrap();
        (row, range.clone())
    });
    list.read_with(cx, |list, _| {
        list.rows.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    });
    frame(cx);
    let origin = list.read_with(cx, |list, _| list.rows.bounds_for_item(row).unwrap().origin);
    let first_track = point(
        px(600.),
        px(ALBUM_PADDING + HEADER_HEIGHT + ROW_HEIGHT * 1.5),
    );
    let under_cover = point(COVER_CENTER, px(ALBUM_PADDING + COVER_SIZE + 10.));
    for (at, expected) in [
        (point(COVER_CENTER, COVER_CENTER), album.clone()),
        (under_cover, 0..0),
        (first_track, album.start..album.start + 1),
        (under_cover, 0..0),
    ] {
        cx.simulate_click(origin + at, Modifiers::none());
        assert_eq!(selected(&list, cx), expected.collect::<Vec<_>>(), "{at:?}");
    }
}

#[test]
fn the_scroll_bar_over_the_rows_takes_the_pointer() {
    let mut app = app();
    let (list, cx) = pane(&mut app);
    rescan(&list, &synthetic_catalog(2_000), cx);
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
    on_lune(&list, cx, |lune| lune.apply(Update::Library(catalog)));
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
