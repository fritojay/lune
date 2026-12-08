#![expect(
    unsafe_code,
    reason = "the CXX-Qt bridge below generates its FFI glue as unsafe code"
)]

use crate::api::preferences::PreferencesRust;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        /// Clamped to `minScrollSpeed`..=`maxScrollSpeed`.
        #[qproperty(i32, scroll_speed, cxx_name = "scrollSpeed", READ, WRITE = set_scroll_speed, NOTIFY)]
        #[qproperty(i32, min_scroll_speed, cxx_name = "minScrollSpeed", READ, CONSTANT)]
        #[qproperty(i32, max_scroll_speed, cxx_name = "maxScrollSpeed", READ, CONSTANT)]
        #[qproperty(QString, error, READ, NOTIFY)]
        /// Empty when there is none.
        #[qproperty(QString, log_file, cxx_name = "logFile", READ, CONSTANT)]
        /// What `outputDevice` picks from: the system default first.
        #[qproperty(QStringList, output_devices, cxx_name = "outputDevices", READ, NOTIFY)]
        #[qproperty(i32, output_device, cxx_name = "outputDevice", READ, WRITE = set_output_device, NOTIFY)]
        #[qproperty(bool, gapless, READ, WRITE = set_gapless, NOTIFY)]
        /// What `replayGainMode` picks from.
        #[qproperty(
            QStringList,
            replaygain_modes,
            cxx_name = "replayGainModes",
            READ,
            CONSTANT
        )]
        #[qproperty(i32, replaygain_mode, cxx_name = "replayGainMode", READ, WRITE = set_replaygain_mode, NOTIFY)]
        /// Whether `replayGainMode` is one other than off.
        #[qproperty(bool, replaygain_on, cxx_name = "replayGainOn", READ, NOTIFY)]
        /// In dB, clamped to `minPreamp`..=`maxPreamp`.
        #[qproperty(f64, replaygain_preamp, cxx_name = "replayGainPreamp", READ, WRITE = set_replaygain_preamp, NOTIFY)]
        #[qproperty(f64, min_preamp, cxx_name = "minPreamp", READ, CONSTANT)]
        #[qproperty(f64, max_preamp, cxx_name = "maxPreamp", READ, CONSTANT)]
        /// In dB, clamped to `minUntagged`..=`maxUntagged`.
        #[qproperty(f64, replaygain_untagged, cxx_name = "replayGainUntagged", READ, WRITE = set_replaygain_untagged, NOTIFY)]
        #[qproperty(f64, min_untagged, cxx_name = "minUntagged", READ, CONSTANT)]
        #[qproperty(f64, max_untagged, cxx_name = "maxUntagged", READ, CONSTANT)]
        /// The startup scan is thorough; otherwise quick.
        #[qproperty(bool, thorough_startup_scan, cxx_name = "thoroughStartupScan", READ, WRITE = set_thorough_startup_scan, NOTIFY)]
        #[qproperty(bool, daily_thorough_scan, cxx_name = "dailyThoroughScan", READ, WRITE = set_daily_thorough_scan, NOTIFY)]
        /// "system", "light", or "dark"; setting another name changes nothing.
        #[qproperty(QString, color_scheme, cxx_name = "colorScheme", READ, WRITE = set_color_scheme, NOTIFY)]
        /// "lexicographical" or "natural"; setting another name changes nothing.
        #[qproperty(QString, sort_order, cxx_name = "sortOrder", READ, WRITE = set_sort_order, NOTIFY)]
        type Preferences = super::PreferencesRust;
    }

    impl cxx_qt::Threading for Preferences {}
    impl cxx_qt::Initialize for Preferences {}

    unsafe extern "RustQt" {
        #[cxx_name = "setScrollSpeed"]
        fn set_scroll_speed(self: Pin<&mut Preferences>, speed: i32);

        #[cxx_name = "setOutputDevice"]
        fn set_output_device(self: Pin<&mut Preferences>, index: i32);

        #[cxx_name = "setGapless"]
        fn set_gapless(self: Pin<&mut Preferences>, gapless: bool);

        #[cxx_name = "setReplayGainMode"]
        fn set_replaygain_mode(self: Pin<&mut Preferences>, index: i32);

        #[cxx_name = "setReplayGainPreamp"]
        fn set_replaygain_preamp(self: Pin<&mut Preferences>, db: f64);

        #[cxx_name = "setReplayGainUntagged"]
        fn set_replaygain_untagged(self: Pin<&mut Preferences>, db: f64);

        #[cxx_name = "setThoroughStartupScan"]
        fn set_thorough_startup_scan(self: Pin<&mut Preferences>, thorough: bool);

        #[cxx_name = "setDailyThoroughScan"]
        fn set_daily_thorough_scan(self: Pin<&mut Preferences>, daily: bool);

        #[cxx_name = "setColorScheme"]
        fn set_color_scheme(self: Pin<&mut Preferences>, name: QString);

        #[cxx_name = "setSortOrder"]
        fn set_sort_order(self: Pin<&mut Preferences>, name: QString);

        /// Lists the connected devices again, in the background (slow on
        /// some systems).
        #[qinvokable]
        #[cxx_name = "refreshOutputDevices"]
        fn refresh_output_devices(self: Pin<&mut Preferences>);

        #[qinvokable]
        #[cxx_name = "clearError"]
        fn clear_error(self: Pin<&mut Preferences>);

        #[qinvokable]
        #[cxx_name = "copyLogFile"]
        fn copy_log_file(self: &Preferences);

        /// What this run has logged to `logFile` so far, or why it can't be read.
        #[qinvokable]
        #[cxx_name = "readLog"]
        fn read_log(self: &Preferences) -> QString;

        #[qinvokable]
        #[cxx_name = "copyLog"]
        fn copy_log(self: &Preferences);
    }
}
