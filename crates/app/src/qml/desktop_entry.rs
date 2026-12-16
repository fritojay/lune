#![expect(
    unsafe_code,
    reason = "the CXX-Qt bridge below generates its FFI glue as unsafe code"
)]

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("lune-app/src/platform/desktop_entry.h");
        #[namespace = "lune"]
        #[cxx_name = "setDesktopFileName"]
        fn set_desktop_file_name(name: &QString);

        #[namespace = "lune"]
        #[cxx_name = "desktopFileName"]
        fn desktop_file_name() -> QString;

        #[namespace = "lune"]
        #[cxx_name = "setApplicationVersion"]
        fn set_application_version(version: &QString);
    }
}
