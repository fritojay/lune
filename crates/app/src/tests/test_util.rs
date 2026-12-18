//! Test helpers for the Qt adapters; the rest are [`lune_ui::test_util`].

/// What an entry QML reads as an object (a `QVariantMap`) has at `key`.
pub fn entry_value(entry: &cxx_qt_lib::QVariant, key: &str) -> Option<cxx_qt_lib::QVariant> {
    entry
        .value::<cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>>()
        .unwrap()
        .get(&cxx_qt_lib::QString::from(key))
}
