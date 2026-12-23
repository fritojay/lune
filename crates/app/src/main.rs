//! Lune, a music player: the window on gpui-ce, over the library, playback,
//! and state in `lune-ui`.

// No console window behind the app in release builds on Windows; they log to
// a file instead (`logging::HAS_CONSOLE`). Debug builds keep the console for the log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod about;
mod controls;
mod dates;
mod dialog;
mod error_lists;
mod filter_pane;
mod grouping_bar;
mod icons;
mod layout;
mod library;
mod menu;
mod menu_bar;
mod menus;
mod now_playing_cover;
mod now_playing_line;
mod player_bar;
mod playlists;
mod preferences;
mod properties;
mod queue_pane;
mod reorder;
mod scroll_bar;
mod search_field;
mod shortcuts;
mod single_instance;
mod slider;
mod theme;
mod tooltip;
mod track_list;
mod track_menu;
mod track_rows;
mod ui_thread;
mod window;

use std::time::Instant;

use anyhow::bail;
use gpui::{
    App, Bounds, Focusable, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px,
    size,
};

use lune_ui::services::session;
use lune_ui::state::window_layout;
use lune_ui::{config, logging};

use crate::window::MainWindow;

fn main() -> anyhow::Result<()> {
    let started = Instant::now();
    logging::init();
    run(started).inspect_err(|err| {
        if !logging::HAS_CONSOLE {
            tracing::error!("{err:#}");
        }
    })
}

fn run(started: Instant) -> anyhow::Result<()> {
    let config = config::from_command_line(started)?;
    // Held until the app quits.
    let _lock = match lune_core::lock_library(&config.db_path) {
        Ok(lock) => lock,
        Err(lune_core::CoreError::LibraryInUse(_)) => {
            if single_instance::bring_running_forward(
                &config.instance_address,
                &config.activation_token,
            ) {
                tracing::warn!("another Lune has the library open; brought its window forward");
            } else {
                tracing::warn!("another Lune has the library open but didn't answer; quitting");
            }
            return Ok(());
        }
        Err(err) => bail!("couldn't lock the library: {err}"),
    };
    config::set(config)?;
    session::set_ui_thread();
    #[cfg(target_os = "linux")]
    lune_pulse_cookie::ensure();

    gpui_platform::application()
        .with_assets(icons::Icons)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            cx.on_app_quit(|_| {
                save_on_quit();
                async {}
            })
            .detach();
            cx.bind_keys(
                gpui_elements::editable_text::actions::default_bindings().as_keybindings(Some(
                    gpui_elements::editable_text::actions::DEFAULT_INPUT_CONTEXT,
                )),
            );
            menus::bind_keys(cx);
            shortcuts::bind_keys(cx);
            filter_pane::bind_keys(cx);
            cx.bind_keys([gpui::KeyBinding::new(
                "secondary-f",
                window::FocusSearch,
                None,
            )]);
            // Not from this callback: gpui-ce 0.3.0 on macOS calls it while
            // holding its platform lock, which opening a window takes too, so
            // it would wait forever (gpui-ce/gpui-ce#432). This runs just
            // after the callback returns.
            cx.spawn(async |cx| cx.update(open_main_window)).detach();
            single_instance::listen(&lune_ui::config().instance_address, cx);
        });
    Ok(())
}

fn open_main_window(cx: &mut App) {
    // The last run's layout, fitted to the screen.
    let available = cx
        .primary_display()
        .map(|display| display.visible_bounds().size)
        .unwrap_or_default();
    let layout = window_layout::fitted(
        f32::from(available.width) as u32,
        f32::from(available.height) as u32,
        f64::from(window::MIN_MAIN_WIDTH),
    );
    let bounds = Bounds::centered(
        None,
        size(px(layout.width as f32), px(layout.height as f32)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(if layout.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        titlebar: Some(TitlebarOptions {
            title: Some("Lune".into()),
            ..Default::default()
        }),
        // Linux shells match the window to its installed `.desktop` file
        // (name and icon) by this, as `crates/app`'s `desktop_entry` sets.
        app_id: Some(APP_ID.into()),
        #[cfg(target_os = "linux")]
        icon: window_icon(),
        ..Default::default()
    };
    if let Err(err) = cx.open_window(options, |window, cx| {
        let main = cx.new(|cx| MainWindow::new(&layout, cx));
        main.update(cx, |main, cx| {
            main.update_menus(cx);
            main.follow_bounds(window, cx);
        });
        window::at_quit(main.clone(), cx, MainWindow::save_layout);
        window.focus(&main.focus_handle(cx), cx);
        main
    }) {
        tracing::error!(%err, "couldn't open the window");
        cx.quit();
    }
    cx.activate(true);
}

/// The app's desktop entry name.
const APP_ID: &str = "io.github.fritojay.Lune";

/// The window's icon where gpui takes it as pixels: elsewhere it's the
/// exe's (`lune.rc`) or the bundle's.
#[cfg(target_os = "linux")]
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    match image::load_from_memory_with_format(about::ICON_PNG, image::ImageFormat::Png) {
        Ok(icon) => Some(std::sync::Arc::new(icon.thumbnail(256, 256).into_rgba8())),
        Err(err) => {
            tracing::warn!(%err, "the window icon couldn't be read");
            None
        }
    }
}

fn save_on_quit() {
    // Before the library loads, the queue in memory is empty, not the saved one.
    if session::catalog().is_some() {
        session::queue().save_position();
    }
    session::finish_saving();
}
