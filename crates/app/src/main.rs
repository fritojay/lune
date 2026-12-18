// No console window behind the app in release builds on Windows; they log to
// a file instead (`logging::HAS_CONSOLE`). Debug builds keep the console for the log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod config;
mod logging;
mod models;
mod platform;
mod qml;
mod qt;
mod services;
mod state;
#[cfg(test)]
#[path = "tests/test_util.rs"]
mod test_util;

use std::time::Instant;

use anyhow::bail;
use cxx_qt_lib::QString;
use qtbridge::QApp;

const MAIN_QML: &str = "qrc:/qt/qml/com/lune/player/qml/main.qml";

pub use config::config;

fn main() -> anyhow::Result<()> {
    let started = Instant::now();
    logging::init();
    run(started).inspect_err(|err| {
        // With a console, returning the error prints it.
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
            if platform::single_instance::bring_running_forward(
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
    #[cfg(target_os = "linux")]
    lune_pulse_cookie::ensure();

    let mut app = QApp::new();
    platform::desktop_entry::set_version(env!("CARGO_PKG_VERSION"));
    // Fusion everywhere, so the app looks and behaves the same on every
    // platform and follows the system palette, dark mode included. The
    // platform styles don't: KDE's can't load the icons in our QML module and
    // runs menu shortcuts into their text, Windows' draw their own light or
    // dark controls under the app's palette-tinted text and backgrounds, and
    // macOS's can't be restyled. This takes precedence over Qt's
    // QT_QUICK_CONTROLS_STYLE.
    cxx_qt_lib::QQuickStyle::set_style(&QString::from("Fusion"));
    platform::desktop_entry::register();
    app.register::<api::bench::BenchProbe>()
        .register::<api::columns::Columns>()
        .register::<api::library::Library>()
        .register::<api::player::Player>()
        .register::<api::preferences::Preferences>()
        .register::<api::track_selection::TrackSelection>()
        .register::<api::window_layout::WindowLayout>()
        .register::<models::album_grid::AlbumGridModel>()
        .register::<models::albums::AlbumListModel>()
        .register::<models::filters::Filters>()
        .register::<models::left_out::LeftOutModel>()
        .register::<models::missing::MissingModel>()
        .register::<models::playlists::Playlists>()
        .register::<models::properties::TrackProperties>()
        .register::<models::queue::QueueModel>()
        .register::<models::sources::SourcesModel>()
        .load_qml_from_file(MAIN_QML);
    platform::color_scheme::apply(services::settings::with_store(|store| {
        store.settings().color_scheme
    }));
    platform::single_instance::listen(&crate::config().instance_address);

    let code = app.run();
    // Before the library loads, the queue in memory is empty, not the saved one.
    if services::session::catalog().is_some() {
        services::session::save(services::session::Save::Cursor);
    }
    services::session::finish_saving();
    if code != 0 {
        anyhow::bail!("Qt event loop exited with code {code}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/main_test.rs"]
mod tests;
