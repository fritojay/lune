//! The `Preferences` QML singleton: QML's view of the [`State`] preferences.

use lune_core::{
    ColorScheme, PREAMP_DB, ReplayGainMode, SCROLL_SPEEDS, SortOrder, UNTAGGED_DB,
    clamp_scroll_speed,
};
use qtbridge::{QmlObject, qobject};

use crate::platform::{clipboard, color_scheme};
use crate::property::set;
use crate::qt::QtThread;
use lune_ui::services::format::qml_int;
use lune_ui::state::preferences::{self as state, Preferences as State, mode_label};

pub struct Preferences {
    scroll_speed: i32,
    min_scroll_speed: i32,
    max_scroll_speed: i32,
    error: String,
    log_file: String,
    output_devices: Vec<String>,
    output_device: i32,
    gapless: bool,
    replaygain_modes: Vec<String>,
    replaygain_mode: i32,
    replaygain_on: bool,
    replaygain_preamp: f64,
    min_preamp: f64,
    max_preamp: f64,
    replaygain_untagged: f64,
    min_untagged: f64,
    max_untagged: f64,
    thorough_startup_scan: bool,
    daily_thorough_scan: bool,
    sort_order: String,
    color_scheme: String,
    state: State,
}

impl Default for Preferences {
    fn default() -> Self {
        let mut preferences = Self {
            scroll_speed: 0,
            min_scroll_speed: qml_int(*SCROLL_SPEEDS.start()),
            max_scroll_speed: qml_int(*SCROLL_SPEEDS.end()),
            error: String::new(),
            log_file: state::log_file(),
            output_devices: Vec::new(),
            output_device: 0,
            gapless: false,
            replaygain_modes: ReplayGainMode::ALL
                .iter()
                .map(|&mode| mode_label(mode).to_owned())
                .collect(),
            replaygain_mode: 0,
            replaygain_on: false,
            replaygain_preamp: 0.0,
            min_preamp: f64::from(*PREAMP_DB.start()),
            max_preamp: f64::from(*PREAMP_DB.end()),
            replaygain_untagged: 0.0,
            min_untagged: f64::from(*UNTAGGED_DB.start()),
            max_untagged: f64::from(*UNTAGGED_DB.end()),
            thorough_startup_scan: false,
            daily_thorough_scan: false,
            sort_order: String::new(),
            color_scheme: String::new(),
            state: State::default(),
        };
        preferences.load();
        preferences
    }
}

#[qobject(Singleton, ConvertToCamelCase)]
impl Preferences {
    // Clamped to minScrollSpeed..=maxScrollSpeed.
    qproperty!(
        "scrollSpeed",
        Member = scroll_speed,
        Write = set_scroll_speed,
        Notify = scroll_speed_changed
    );
    qproperty!("minScrollSpeed", Member = min_scroll_speed, Constant);
    qproperty!("maxScrollSpeed", Member = max_scroll_speed, Constant);
    qproperty!("error", Read = error, Notify = error_changed);
    // Empty when there is none.
    qproperty!("logFile", Member = log_file, Constant);
    // What outputDevice picks from: the system default first.
    qproperty!(
        "outputDevices",
        Read = output_devices,
        Notify = output_devices_changed
    );
    qproperty!(
        "outputDevice",
        Member = output_device,
        Write = set_output_device,
        Notify = output_device_changed
    );
    qproperty!(
        "gapless",
        Member = gapless,
        Write = set_gapless,
        Notify = gapless_changed
    );
    // What replayGainMode picks from.
    qproperty!("replayGainModes", Member = replaygain_modes, Constant);
    qproperty!(
        "replayGainMode",
        Member = replaygain_mode,
        Write = set_replaygain_mode,
        Notify = replaygain_mode_changed
    );
    // Whether replayGainMode is one other than off.
    qproperty!(
        "replayGainOn",
        Read = replaygain_on,
        Notify = replaygain_on_changed
    );
    // In dB, clamped to minPreamp..=maxPreamp.
    qproperty!(
        "replayGainPreamp",
        Member = replaygain_preamp,
        Write = set_replaygain_preamp,
        Notify = replaygain_preamp_changed
    );
    qproperty!("minPreamp", Member = min_preamp, Constant);
    qproperty!("maxPreamp", Member = max_preamp, Constant);
    // In dB, clamped to minUntagged..=maxUntagged.
    qproperty!(
        "replayGainUntagged",
        Member = replaygain_untagged,
        Write = set_replaygain_untagged,
        Notify = replaygain_untagged_changed
    );
    qproperty!("minUntagged", Member = min_untagged, Constant);
    qproperty!("maxUntagged", Member = max_untagged, Constant);
    // The startup scan is thorough; otherwise quick.
    qproperty!(
        "thoroughStartupScan",
        Member = thorough_startup_scan,
        Write = set_thorough_startup_scan,
        Notify = thorough_startup_scan_changed
    );
    qproperty!(
        "dailyThoroughScan",
        Member = daily_thorough_scan,
        Write = set_daily_thorough_scan,
        Notify = daily_thorough_scan_changed
    );
    // "system", "light", or "dark"; setting another name changes nothing.
    qproperty!(
        "colorScheme",
        Member = color_scheme,
        Write = set_color_scheme,
        Notify = color_scheme_changed
    );
    // "lexicographical" or "natural"; setting another name changes nothing.
    qproperty!(
        "sortOrder",
        Member = sort_order,
        Write = set_sort_order,
        Notify = sort_order_changed
    );

    #[qsignal]
    fn scroll_speed_changed(&mut self);
    #[qsignal]
    fn error_changed(&mut self);
    #[qsignal]
    fn output_devices_changed(&mut self);
    #[qsignal]
    fn output_device_changed(&mut self);
    #[qsignal]
    fn gapless_changed(&mut self);
    #[qsignal]
    fn replaygain_mode_changed(&mut self);
    #[qsignal]
    fn replaygain_on_changed(&mut self);
    #[qsignal]
    fn replaygain_preamp_changed(&mut self);
    #[qsignal]
    fn replaygain_untagged_changed(&mut self);
    #[qsignal]
    fn thorough_startup_scan_changed(&mut self);
    #[qsignal]
    fn daily_thorough_scan_changed(&mut self);
    #[qsignal]
    fn color_scheme_changed(&mut self);
    #[qsignal]
    fn sort_order_changed(&mut self);

    fn error(&self) -> &String {
        &self.error
    }

    fn output_devices(&self) -> &Vec<String> {
        &self.output_devices
    }

    fn replaygain_on(&self) -> bool {
        self.replaygain_on
    }

    fn set_scroll_speed(&mut self, speed: i32) {
        self.state.set_scroll_speed(scroll_speed_from_qml(speed));
        self.sync();
    }

    fn set_output_device(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.state.set_output_device(index);
            self.sync();
        }
    }

    fn set_gapless(&mut self, gapless: bool) {
        self.state.set_gapless(gapless);
        self.sync();
    }

    fn set_replaygain_mode(&mut self, index: i32) {
        let mode = ReplayGainMode::from_index(usize::try_from(index).unwrap_or(0));
        self.state.set_replaygain_mode(mode);
        self.sync();
    }

    fn set_replaygain_preamp(&mut self, db: f64) {
        self.state.set_replaygain_preamp(db_from_qml(db));
        self.sync();
    }

    fn set_replaygain_untagged(&mut self, db: f64) {
        self.state.set_replaygain_untagged(db_from_qml(db));
        self.sync();
    }

    fn set_thorough_startup_scan(&mut self, thorough: bool) {
        self.state.set_thorough_startup_scan(thorough);
        self.sync();
    }

    fn set_daily_thorough_scan(&mut self, daily: bool) {
        self.state.set_daily_thorough_scan(daily);
        self.sync();
    }

    fn set_color_scheme(&mut self, name: String) {
        let Some(scheme) = ColorScheme::from_name(&name) else {
            tracing::warn!(%name, "unknown color scheme is ignored");
            return;
        };
        if self.state.set_color_scheme(scheme) {
            color_scheme::apply(scheme);
        }
        self.sync();
    }

    fn set_sort_order(&mut self, name: String) {
        let Some(sort_order) = SortOrder::from_name(&name) else {
            tracing::warn!(%name, "unknown sort order is ignored");
            return;
        };
        self.state.set_sort_order(sort_order);
        self.sync();
    }

    /// Lists the connected devices again, in the background (slow on some
    /// systems).
    #[qslot]
    fn refresh_output_devices(&mut self) {
        let handle = QtThread(self.get_thread_handle());
        self.state
            .refresh_output_devices(handle, |preferences, devices| {
                preferences.state.show_output_devices(devices.as_deref());
                preferences.sync();
            });
    }

    #[qslot]
    fn clear_error(&mut self) {
        self.state.clear_error();
        self.sync();
    }

    #[qslot]
    fn copy_log_file(&self) {
        if !self.log_file.is_empty() {
            clipboard::set_text(&self.log_file);
        }
    }

    /// What this run has logged to `logFile` so far, or why it can't be read.
    #[qslot]
    fn read_log(&self) -> String {
        state::read_log()
    }

    #[qslot]
    fn copy_log(&self) {
        clipboard::set_text(&self.read_log());
    }
}

impl Preferences {
    /// Takes the state's values without telling QML, as it hasn't read any.
    fn load(&mut self) {
        let state = &self.state;
        self.scroll_speed = qml_int(state.scroll_speed());
        self.gapless = state.gapless();
        self.replaygain_mode = mode_index(state.replaygain_mode());
        self.replaygain_on = state.replaygain_mode() != ReplayGainMode::Off;
        self.replaygain_preamp = f64::from(state.replaygain_preamp());
        self.replaygain_untagged = f64::from(state.replaygain_untagged());
        self.thorough_startup_scan = state.thorough_startup_scan();
        self.daily_thorough_scan = state.daily_thorough_scan();
        self.sort_order = state.sort_order().name().to_owned();
        self.color_scheme = state.color_scheme().name().to_owned();
    }

    /// Tells QML what changed in the state.
    fn sync(&mut self) {
        let state = &self.state;
        let scroll_speed = qml_int(state.scroll_speed());
        let output_devices = state.output_devices().to_vec();
        let output_device = i32::try_from(state.output_device()).unwrap_or(0);
        let gapless = state.gapless();
        let mode = state.replaygain_mode();
        let preamp = f64::from(state.replaygain_preamp());
        let untagged = f64::from(state.replaygain_untagged());
        let thorough = state.thorough_startup_scan();
        let daily = state.daily_thorough_scan();
        let color_scheme = state.color_scheme().name().to_owned();
        let sort_order = state.sort_order().name().to_owned();
        let error = state.error().unwrap_or_default().to_owned();
        set!(self.scroll_speed, scroll_speed_changed, scroll_speed);
        set!(self.output_devices, output_devices_changed, output_devices);
        set!(self.output_device, output_device_changed, output_device);
        set!(self.gapless, gapless_changed, gapless);
        set!(
            self.replaygain_mode,
            replaygain_mode_changed,
            mode_index(mode)
        );
        set!(
            self.replaygain_on,
            replaygain_on_changed,
            mode != ReplayGainMode::Off
        );
        set!(self.replaygain_preamp, replaygain_preamp_changed, preamp);
        set!(
            self.replaygain_untagged,
            replaygain_untagged_changed,
            untagged
        );
        set!(
            self.thorough_startup_scan,
            thorough_startup_scan_changed,
            thorough
        );
        set!(self.daily_thorough_scan, daily_thorough_scan_changed, daily);
        set!(self.color_scheme, color_scheme_changed, color_scheme);
        set!(self.sort_order, sort_order_changed, sort_order);
        set!(self.error, error_changed, error);
    }
}

fn scroll_speed_from_qml(speed: i32) -> u32 {
    clamp_scroll_speed(u32::try_from(speed).unwrap_or(0))
}

fn db_from_qml(db: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "QML's number; the ranges are small"
    )]
    let db = db as f32;
    db
}

fn mode_index(mode: ReplayGainMode) -> i32 {
    i32::try_from(mode.index()).unwrap_or(0)
}

#[cfg(test)]
#[path = "../tests/api/preferences_test.rs"]
mod tests;
