#![expect(
    unsafe_code,
    reason = "the CXX-Qt bridge below generates its FFI glue as unsafe code"
)]

use crate::api::library::LibraryManagerRust;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qurl.h");
        type QUrl = cxx_qt_lib::QUrl;
        include!("cxx-qt-lib/qlist.h");
        type QList_QVariant = cxx_qt_lib::QList<cxx_qt_lib::QVariant>;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element = "Library"]
        #[qml_singleton]
        /// `{ path, lastScanned, scanTimes }` per folder; `lastScanned` is
        /// epoch ms, absent if never scanned; `scanTimes` says how long its
        /// last quick and thorough scans took, absent until one was timed.
        #[qproperty(QList_QVariant, folders, READ, NOTIFY)]
        #[qproperty(bool, busy, READ, NOTIFY)]
        #[qproperty(QString, status, READ, NOTIFY)]
        #[qproperty(QString, error, READ, NOTIFY)]
        #[qproperty(i32, missing_count, cxx_name = "missingCount", READ, NOTIFY)]
        /// How many files the scans didn't add (listed by `LeftOutModel`).
        #[qproperty(i32, left_out_count, cxx_name = "leftOutCount", READ, NOTIFY)]
        /// Those files counted by why, or empty if there are none.
        #[qproperty(QString, left_out, cxx_name = "leftOut", READ, NOTIFY)]
        #[qproperty(
            bool,
            native_folder_dialog,
            cxx_name = "nativeFolderDialog",
            READ,
            CONSTANT
        )]
        type LibraryManager = super::LibraryManagerRust;
    }

    unsafe extern "RustQt" {
        /// `folder` is a local `file:` URL, as a folder picker returns.
        #[qinvokable]
        #[cxx_name = "addFolder"]
        fn add_folder(self: Pin<&mut LibraryManager>, folder: &QUrl);

        /// `path` is a folder's `path` as `folders` shows it.
        #[qinvokable]
        #[cxx_name = "removeFolder"]
        fn remove_folder(self: Pin<&mut LibraryManager>, path: &QString);

        /// What removing the folder `path` takes out of the queue and the
        /// playlists, as a sentence, or empty if nothing.
        #[qinvokable]
        #[cxx_name = "listedInFolder"]
        fn listed_in_folder(self: &LibraryManager, path: &QString) -> QString;

        #[qinvokable]
        fn rescan(self: Pin<&mut LibraryManager>);

        /// Lists the library again in the saved sort order.
        #[qinvokable]
        fn resort(self: Pin<&mut LibraryManager>);

        #[qinvokable]
        #[cxx_name = "forgetMissing"]
        fn forget_missing(self: Pin<&mut LibraryManager>, id: i64);

        #[qinvokable]
        #[cxx_name = "forgetAllMissing"]
        fn forget_all_missing(self: Pin<&mut LibraryManager>);

        /// What removing the unavailable track `id` takes out of the queue
        /// and the playlists, as a sentence, or empty if nothing.
        #[qinvokable]
        #[cxx_name = "listedMissing"]
        fn listed_missing(self: &LibraryManager, id: i64) -> QString;

        /// Whether removing the unavailable track `id` takes it out of the
        /// queue or a playlist, so the user is asked first.
        #[qinvokable]
        #[cxx_name = "missingIsListed"]
        fn missing_is_listed(self: &LibraryManager, id: i64) -> bool;

        /// [`listedMissing`] for every unavailable track.
        #[qinvokable]
        #[cxx_name = "listedAllMissing"]
        fn listed_all_missing(self: &LibraryManager) -> QString;

        #[qinvokable]
        #[cxx_name = "clearError"]
        fn clear_error(self: Pin<&mut LibraryManager>);
    }

    impl cxx_qt::Threading for LibraryManager {}
    impl cxx_qt::Initialize for LibraryManager {}
}
