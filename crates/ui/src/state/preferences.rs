//! The preferences, saved in the settings file as they change, and the
//! audio outputs to choose from.

use lune_core::{ColorScheme, ReplayGainMode, ScanMode, SortOrder, clamp_db, clamp_scroll_speed};
use lune_core::{PREAMP_DB, Settings, UNTAGGED_DB};
use lune_engine::OutputDevice;

use crate::services::session;
use crate::services::settings::{save_setting, with_store};
use crate::services::ui_thread::UiThread;

#[derive(Default)]
pub struct Preferences {
    /// Why a setting wasn't saved, or empty.
    error: Option<String>,
    output_devices: Vec<String>,
    output_device: usize,
    /// The device each of `output_devices` names; `None` is the default.
    output_ids: Vec<Option<String>>,
    /// Only one listing runs at a time, so a sound server that never answers
    /// holds one thread rather than one per refresh.
    listing_outputs: bool,
}

impl Preferences {
    pub fn scroll_speed(&self) -> u32 {
        with_store(|store| store.settings().scroll_speed)
    }

    pub fn gapless(&self) -> bool {
        with_store(|store| store.settings().gapless)
    }

    pub fn replaygain_mode(&self) -> ReplayGainMode {
        with_store(|store| store.settings().replaygain)
    }

    /// In dB.
    pub fn replaygain_preamp(&self) -> f32 {
        with_store(|store| store.settings().replaygain_preamp_db)
    }

    /// In dB.
    pub fn replaygain_untagged(&self) -> f32 {
        with_store(|store| store.settings().replaygain_untagged_db)
    }

    /// The startup scan is thorough; otherwise quick. Takes effect at the
    /// next launch.
    pub fn thorough_startup_scan(&self) -> bool {
        with_store(|store| store.settings().startup_scan == ScanMode::Thorough)
    }

    /// Takes effect at the next launch.
    pub fn daily_thorough_scan(&self) -> bool {
        with_store(|store| store.settings().daily_thorough_scan)
    }

    pub fn color_scheme(&self) -> ColorScheme {
        with_store(|store| store.settings().color_scheme)
    }

    pub fn sort_order(&self) -> SortOrder {
        with_store(|store| store.settings().sort_order)
    }

    /// The last setting that couldn't be saved, until it is dismissed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What [`Self::output_device`] picks from: the system default first.
    pub fn output_devices(&self) -> &[String] {
        &self.output_devices
    }

    pub fn output_device(&self) -> usize {
        self.output_device
    }

    pub fn set_scroll_speed(&mut self, speed: u32) {
        let speed = clamp_scroll_speed(speed);
        let saved = with_store(|store| store.update(|s| s.set_scroll_speed(speed)));
        self.show_save_error(saved);
    }

    pub fn set_output_device(&mut self, index: usize) {
        let Some(id) = self.output_ids.get(index).cloned() else {
            return;
        };
        let saved = save_setting(id, |s| &mut s.output_device);
        if index != self.output_device {
            self.output_device = index;
            session::output_device_changed();
        }
        self.show_save_error(saved);
    }

    pub fn set_gapless(&mut self, gapless: bool) {
        let changed = gapless != self.gapless();
        let saved = save_setting(gapless, |s| &mut s.gapless);
        if changed {
            session::gapless_changed();
        }
        self.show_save_error(saved);
    }

    pub fn set_replaygain_mode(&mut self, mode: ReplayGainMode) {
        let changed = mode != self.replaygain_mode();
        let saved = save_setting(mode, |s| &mut s.replaygain);
        if changed {
            session::replaygain_changed();
        }
        self.show_save_error(saved);
    }

    /// Clamped to [`PREAMP_DB`].
    pub fn set_replaygain_preamp(&mut self, db: f32) {
        let db = clamp_db(db, &PREAMP_DB);
        let changed = db != self.replaygain_preamp();
        let saved = save_setting(db, |s| &mut s.replaygain_preamp_db);
        if changed {
            session::replaygain_changed();
        }
        self.show_save_error(saved);
    }

    /// Clamped to [`UNTAGGED_DB`].
    pub fn set_replaygain_untagged(&mut self, db: f32) {
        let db = clamp_db(db, &UNTAGGED_DB);
        let changed = db != self.replaygain_untagged();
        let saved = save_setting(db, |s| &mut s.replaygain_untagged_db);
        if changed {
            session::replaygain_changed();
        }
        self.show_save_error(saved);
    }

    pub fn set_thorough_startup_scan(&mut self, thorough: bool) {
        let mode = if thorough {
            ScanMode::Thorough
        } else {
            ScanMode::Quick
        };
        let saved = save_setting(mode, |s| &mut s.startup_scan);
        self.show_save_error(saved);
    }

    pub fn set_daily_thorough_scan(&mut self, daily: bool) {
        let saved = save_setting(daily, |s| &mut s.daily_thorough_scan);
        self.show_save_error(saved);
    }

    /// Returns whether the scheme changed, so the UI must apply it.
    pub fn set_color_scheme(&mut self, scheme: ColorScheme) -> bool {
        let changed = scheme != self.color_scheme();
        let saved = save_setting(scheme, |s| &mut s.color_scheme);
        self.show_save_error(saved);
        changed
    }

    pub fn set_sort_order(&mut self, sort_order: SortOrder) {
        let saved = save_setting(sort_order, |s| &mut s.sort_order);
        self.show_save_error(saved);
    }

    /// Every setting but the library folders. The UI must apply the color
    /// scheme and the sort order.
    pub fn restore_defaults(&mut self) {
        let (before, after, saved) = with_store(|store| {
            let before = store.settings().clone();
            let saved = store.update(Settings::restore_defaults);
            (before, store.settings().clone(), saved)
        });
        // The system default is always listed first.
        self.output_device = 0;
        if before.output_device != after.output_device {
            session::output_device_changed();
        }
        if before.gapless != after.gapless {
            session::gapless_changed();
        }
        let gain = |s: &Settings| {
            (
                s.replaygain,
                s.replaygain_preamp_db,
                s.replaygain_untagged_db,
            )
        };
        if gain(&before) != gain(&after) {
            session::replaygain_changed();
        }
        self.show_save_error(saved);
    }

    fn show_save_error(&mut self, saved: Result<(), String>) {
        if let Err(message) = saved {
            self.error = Some(message);
        }
    }

    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Lists the connected devices again, in the background (slow on some
    /// systems), then calls `listed` with them on `ui`'s object, which shows
    /// them with [`Self::show_output_devices`].
    pub fn refresh_output_devices<T: 'static>(
        &mut self,
        ui: impl UiThread<T>,
        listed: fn(&mut T, Option<Vec<OutputDevice>>),
    ) {
        if self.listing_outputs {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("lune-output-devices".into())
            .spawn(move || {
                // The sound server's replies are parsed here, so a panic
                // mustn't keep `listing_outputs` set for good.
                let devices = std::panic::catch_unwind(lune_engine::output_devices)
                    .inspect_err(|_| tracing::error!("listing the audio outputs panicked"))
                    .ok();
                ui.invoke(move |object| listed(object, devices));
            });
        match spawned {
            Ok(_) => self.listing_outputs = true,
            Err(err) => tracing::warn!(%err, "could not list the audio outputs"),
        }
    }

    /// `None` if the listing panicked: the devices shown stay.
    pub fn show_output_devices(&mut self, devices: Option<&[OutputDevice]>) {
        self.listing_outputs = false;
        let Some(devices) = devices else {
            return;
        };
        let saved = with_store(|store| store.settings().output_device.clone());
        let (choices, chosen) = device_choices(devices, saved.as_deref());
        let (ids, labels): (Vec<_>, Vec<_>) = choices.into_iter().unzip();
        self.output_ids = ids;
        self.output_devices = labels;
        self.output_device = chosen;
    }
}

/// The log file's path, or empty when there is none.
pub fn log_file() -> String {
    crate::logging::log_path()
        .map(|path| path.display().to_string())
        .unwrap_or_default()
}

/// What this run has logged so far, or why it can't be read.
pub fn read_log() -> String {
    log_or_error(crate::logging::log_text())
}

/// Logged only after the log is read: logging while reading it would wait
/// on itself.
fn log_or_error(text: Option<std::io::Result<String>>) -> String {
    match text {
        Some(Ok(text)) => text,
        Some(Err(err)) => {
            tracing::warn!(%err, "could not read the log file");
            format!("The log file could not be read: {err}")
        }
        None => "This run has no log file.".to_owned(),
    }
}

/// The outputs to choose from, as (device id, label), and which one is
/// chosen. A saved device that isn't connected stays listed, so looking at
/// the list doesn't change the choice.
fn device_choices(
    devices: &[OutputDevice],
    saved: Option<&str>,
) -> (Vec<(Option<String>, String)>, usize) {
    let mut choices = vec![(None, "System Default".to_owned())];
    choices.extend(devices.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
    if let Some(saved) = saved
        && !devices.iter().any(|d| d.id == saved)
    {
        choices.push((
            Some(saved.to_owned()),
            "Chosen Device (not connected)".to_owned(),
        ));
    }
    let chosen = choices
        .iter()
        .position(|(id, _)| id.as_deref() == saved)
        .unwrap_or(0);
    (choices, chosen)
}

pub fn mode_label(mode: ReplayGainMode) -> &'static str {
    match mode {
        ReplayGainMode::Off => "Off",
        ReplayGainMode::Track => "Track gain",
        ReplayGainMode::Album => "Album gain",
        ReplayGainMode::ByOrder => "Album gain, track gain on shuffle",
    }
}

#[cfg(test)]
#[path = "../tests/state/preferences_test.rs"]
mod tests;
