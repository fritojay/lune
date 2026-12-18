//! A headless benchmark of drawing the track pane over a synthetic
//! library: the frames of steady scrolling, of jumps across the list (as a
//! scroll bar drag makes), and of scrolling the album grid. It lays out and
//! shapes text with the platform's text system, but doesn't draw on the GPU.
//! Run with `--nocapture` to see the times.

use std::time::{Duration, Instant};

use gpui::{ListOffset, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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

#[test]
fn the_track_pane_draws_a_large_library() {
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        gpui_platform::current_platform(true).text_system(),
    );
    let (list, cx) = cx.add_window_view(|_, cx| {
        let filters = cx.new(FilterPane::new);
        let player = cx.new(PlayerBar::unopened);
        let library = cx.new(|_| LibraryState {
            library: lune_ui::state::library::Library::default(),
        });
        TrackList::new(filters, player, library, cx)
    });
    cx.simulate_resize(size(px(1280.), px(800.)));

    let generating = Instant::now();
    let mut library = lune_core::Library::open_in_memory().unwrap();
    lune_test::synthetic::generate(&mut library, TRACKS).unwrap();
    println!("{TRACKS} tracks: generated in {:.1?}", generating.elapsed());
    let loading = Instant::now();
    session::set_catalog(Catalog::new(library.track_list().unwrap()));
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
