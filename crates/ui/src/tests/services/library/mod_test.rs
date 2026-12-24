use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use lune_core::{CoreError, Library, ListTrack, Settings};

use super::status::watch_status;
use super::*;

use crate::services::settings::Store;
use crate::test_util::{TempDir, wav_bytes};

/// Longer than `WATCH_DELAY` plus a scan, with room for a slow CI machine.
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    dir: TempDir,
    service: LibraryService,
    updates: Receiver<Update>,
}

impl Harness {
    fn db(dir: &TempDir) -> PathBuf {
        dir.path().join("data/library.sqlite3")
    }

    fn config(dir: &TempDir) -> PathBuf {
        dir.path().join("config/config.toml")
    }

    fn thumbnails(dir: &TempDir) -> PathBuf {
        dir.path().join("cache/thumbnails")
    }

    fn options(dir: &TempDir, store: &Store) -> Options {
        Options {
            db_path: Self::db(dir),
            folders: store.startup_folders(),
            thumbnail_dir: None,
            startup_scan: StartupScan::from_settings(store.settings()),
            sort_order: store.settings().sort_order,
            errors: Errors::default(),
        }
    }

    /// As `folder`'s watcher reports a change.
    fn changed(&self, folder: PathBuf, dirs: Vec<PathBuf>) {
        let _ = self.service.events.send(Event::Changed { folder, dirs });
    }

    fn start(dir: TempDir) -> Self {
        Self::start_with_clock(dir, &FakeClock::default())
    }

    fn start_with_clock(dir: TempDir, clock: &FakeClock) -> Self {
        Self::start_with(dir, clock, PUBLISH_DELAY)
    }

    fn start_with(dir: TempDir, clock: &FakeClock, publish_delay: Duration) -> Self {
        Self::start_watching_with(dir, clock, publish_delay, Arc::new(watch_folder))
    }

    fn start_watching_with(
        dir: TempDir,
        clock: &FakeClock,
        publish_delay: Duration,
        watch: Watch,
    ) -> Self {
        let resolve: Resolve = Arc::new(|folder: &Path| std::fs::canonicalize(folder));
        Self::start_using(dir, clock, publish_delay, STALL_DEADLINE, watch, resolve)
    }

    fn start_using(
        dir: TempDir,
        clock: &FakeClock,
        publish_delay: Duration,
        stall_deadline: Duration,
        watch: Watch,
        resolve: Resolve,
    ) -> Self {
        let (tx, updates) = mpsc::channel();
        let clock = clock.clone();
        let store = Store::load(Self::config(&dir));
        let service = LibraryService::start(
            Options {
                thumbnail_dir: Some(Self::thumbnails(&dir)),
                ..Self::options(&dir, &store)
            },
            Environment {
                now: Box::new(move || clock.now()),
                publish_delay,
                stall_deadline,
                watch,
                resolve,
            },
            move |u| {
                let _ = tx.send(u);
            },
        );
        Self {
            dir,
            service,
            updates,
        }
    }

    /// The first update `pick` accepts, skipping the others.
    fn wait_for<T>(&self, mut pick: impl FnMut(Update) -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.updates.recv_timeout(left) {
                Ok(update) => {
                    if let Some(found) = pick(update) {
                        return found;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("no matching update within {WAIT:?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("the library thread stopped"),
            }
        }
    }

    fn idle(&self) {
        self.wait_for(|u| matches!(u, Update::Status(None)).then_some(()));
    }

    fn library(&self) -> Catalog {
        self.wait_for(|u| match u {
            Update::Library(catalog) => Some(catalog),
            _ => None,
        })
    }

    fn library_size(&self) -> usize {
        self.library().len()
    }

    fn deleted(&self) -> Vec<i64> {
        self.wait_for(|u| match u {
            Update::Deleted(ids) => Some(ids),
            _ => None,
        })
    }

    fn loaded_size(&self) -> usize {
        self.wait_for(|u| match u {
            Update::Loaded(catalog, _, _) => Some(catalog.len()),
            _ => None,
        })
    }
}

/// A wall clock that only moves when told to, so periodic rescans happen
/// exactly when a test wants them.
#[derive(Clone)]
struct FakeClock(Arc<Mutex<SystemTime>>);

impl Default for FakeClock {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(SystemTime::UNIX_EPOCH)))
    }
}

impl FakeClock {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }

    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

/// A library DB holding the tracks of `folders`, scanned without the app.
fn prescanned(dir: &TempDir, folders: &[&str]) {
    let mut library = Library::open(&Harness::db(dir)).unwrap();
    for folder in folders {
        library
            .scan(&dir.path().join(folder), ScanMode::Thorough, |_| {})
            .unwrap();
    }
}

fn two_folders() -> TempDir {
    let dir = TempDir::new();
    dir.wav("a/Artist/1.wav");
    dir.wav("a/Artist/2.wav");
    dir.wav("b/1.wav");
    dir
}

#[test]
fn the_saved_playlists_arrive_with_the_library() {
    let dir = two_folders();
    prescanned(&dir, &["a"]);
    let saved = Library::open(&Harness::db(&dir))
        .unwrap()
        .playlists()
        .unwrap();
    let h = Harness::start(dir);
    let loaded = h.wait_for(|u| match u {
        Update::Loaded(_, _, playlists) => Some(playlists),
        _ => None,
    });
    assert_eq!(loaded.map(|p| p.playlists), Some(saved));
}

#[test]
fn without_a_settings_file_a_library_built_elsewhere_is_kept() {
    let dir = two_folders();
    prescanned(&dir, &["a", "b"]);
    let h = Harness::start(dir);
    assert_eq!(h.loaded_size(), 3);
    assert!(h.folders().is_empty());
    h.wait_for(|u| match u {
        Update::Library(_) => panic!("nothing should have been dropped"),
        _ => matches!(u, Update::Status(None)).then_some(()),
    });
}

#[test]
fn a_library_that_cannot_be_opened_names_its_file() {
    let dir = TempDir::new();
    let db = Harness::db(&dir);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    dir.write("data/library.sqlite3", b"not a database, just some text");
    let harness = Harness::start(dir);
    let message = harness.wait_for(|u| match u {
        Update::Error(message) => Some(message),
        _ => None,
    });
    assert!(message.contains(&db.display().to_string()), "{message}");
}

#[test]
fn an_empty_new_library_loads_empty() {
    let h = Harness::start(TempDir::new());
    assert_eq!(h.loaded_size(), 0);
    h.idle();
}

#[test]
fn adding_a_folder_lists_it_and_scans_it() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.folders(), [(a, None)]);
    assert_eq!(h.library_size(), 2);
}

#[test]
fn once_the_writer_ends_the_error_is_shown_and_the_library_still_goes_idle() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.writes().close();
    h.wait_for(|u| matches!(u, Update::Error(_)).then_some(()));

    h.service.send(Request::ForgetAllMissing);
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.folders(), [(a, None)]);
    h.wait_for(|u| match u {
        u if is_scanning(&u) => panic!("scanned with no writer to save it"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn adding_a_folder_twice_changes_nothing_the_second_time() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.library_size(), 2);
    h.idle();
    h.service.send(Request::AddFolder(a.join("Artist")));
    h.wait_for(|u| match u {
        Update::Library(_) => panic!("nothing should have changed"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn removing_a_folder_drops_its_tracks() {
    let dir = two_folders();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let h = Harness::start(dir);
    h.idle();
    // One at a time: sent together, they may or may not land in one batch.
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.library_size(), 2);
    h.idle();
    h.service.send(Request::AddFolder(b.clone()));
    let before = h.library();
    assert_eq!(before.len(), 3);
    h.idle();
    h.service.send(Request::RemoveFolder(a));
    let folders: Vec<PathBuf> = h.folders().into_iter().map(|(path, _)| path).collect();
    assert_eq!(folders, [b]);
    let deleted = h.deleted();
    let after = h.library();
    assert_eq!((deleted.len(), after.len()), (2, 1));
    for id in deleted {
        assert!(before.by_id(id).is_some() && after.by_id(id).is_none());
    }
}

#[test]
fn removing_unavailable_tracks_names_the_ones_deleted() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a));
    assert_eq!(h.library_size(), 2);
    h.idle();
    h.dir.remove_dir("a/Artist");
    let missing = h.wait_for(|u| match u {
        Update::Missing(tracks) if tracks.len() == 2 => Some(tracks),
        _ => None,
    });
    h.idle();

    h.service
        .send(Request::ForgetMissing(vec![missing[0].id, i64::MAX]));
    assert_eq!(h.deleted(), [missing[0].id]);
    h.idle();
    h.service.send(Request::ForgetAllMissing);
    assert_eq!(h.deleted(), [missing[1].id]);
    h.idle();
    h.service.send(Request::ForgetAllMissing);
    h.wait_for(|u| match u {
        Update::Deleted(ids) => panic!("nothing was left to delete: {ids:?}"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn startup_drops_tracks_outside_the_configured_folders() {
    let dir = two_folders();
    prescanned(&dir, &["a", "b"]);
    Settings {
        library_folders: vec![dir.path().join("a")],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let h = Harness::start(dir);
    assert_eq!(h.loaded_size(), 3, "the stored library shows first");
    assert_eq!(h.library_size(), 2);
}

#[test]
fn startup_picks_up_changes_made_while_the_app_was_closed() {
    let dir = two_folders();
    prescanned(&dir, &["a"]);
    Settings {
        library_folders: vec![dir.path().join("a")],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    dir.wav("a/Artist/3.wav");
    let h = Harness::start(dir);
    assert_eq!(h.loaded_size(), 2);
    assert_eq!(h.library_size(), 3);
}

#[test]
fn a_broken_settings_file_drops_nothing() {
    let dir = two_folders();
    prescanned(&dir, &["a", "b"]);
    dir.write("config/config.toml", b"library_folders = [");
    let h = Harness::start(dir);
    assert_eq!(h.loaded_size(), 3);
    h.wait_for(|u| match u {
        Update::Library(_) => panic!("nothing should have been dropped"),
        _ => matches!(u, Update::Status(None)).then_some(()),
    });
}

#[test]
fn files_added_to_and_removed_from_a_watched_folder_show_up() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a));
    assert_eq!(h.library_size(), 2);
    h.idle();

    h.dir.wav("a/Other/new.wav");
    assert_eq!(h.library_size(), 3);
    h.idle();

    h.dir.remove_dir("a/Artist");
    assert_eq!(h.library_size(), 1);
    let missing = h.wait_for(|u| match u {
        Update::Missing(tracks) => Some(tracks),
        _ => None,
    });
    assert_eq!(missing.len(), 2);
}

/// Folder `a` added and scanned, with watched changes sent `publish_delay`
/// after the first.
fn watching_a(publish_delay: Duration) -> (Harness, PathBuf) {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start_with(dir, &FakeClock::default(), publish_delay);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.library_size(), 2);
    h.idle();
    (h, a.join("New"))
}

/// Adds track `n` under `a/New` and sends the watcher's rescan of it.
fn watched_change(h: &Harness, new: &Path, n: usize) {
    h.dir.wav(&format!("a/New/{n}.wav"));
    h.changed(h.dir.path().join("a"), vec![new.to_path_buf()]);
}

#[test]
fn watched_changes_wait_and_a_job_the_user_starts_sends_them_together_at_once() {
    const CHANGES: usize = 3;
    // Longer than the test waits, so only the request can send them.
    let (h, new) = watching_a(WAIT * 2);
    let started = format!("Scanning {} (1/2): checking folders", new.display());
    for n in 0..CHANGES {
        watched_change(&h, &new, n);
        h.wait_for(|u| match u {
            Update::Library(catalog) => panic!("sent after {n} changes: {}", catalog.len()),
            Update::Status(None) => panic!("idle with changes not sent"),
            Update::Status(Some(s)) => (s == started).then_some(()),
            _ => None,
        });
    }
    // Finds nothing new itself.
    h.service.send(Request::RescanAll);
    assert_eq!(h.library_size(), 2 + CHANGES);
    h.wait_for(|u| match u {
        Update::Library(catalog) => panic!("sent again: {}", catalog.len()),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn watched_changes_that_keep_coming_are_sent_while_they_do() {
    const CHANGES: usize = 10;
    const EVERY: Duration = Duration::from_millis(200);
    let (h, new) = watching_a(Duration::from_secs(1));
    let (mut first, mut last) = (None, None);
    for n in 0..CHANGES {
        watched_change(&h, &new, n);
        std::thread::sleep(EVERY);
        for update in h.updates.try_iter() {
            if let Update::Library(catalog) = update {
                first.get_or_insert(catalog.len());
                last = Some(catalog.len());
            }
        }
    }
    let first = first.expect("not sent until the changes stopped");
    assert!(
        first < 2 + CHANGES,
        "only some changes were sent first: {first}"
    );
    if last != Some(2 + CHANGES) {
        h.wait_for(|u| match u {
            Update::Library(catalog) => (catalog.len() == 2 + CHANGES).then_some(()),
            _ => None,
        });
    }
}

/// Sends a request that changes nothing, so the library thread checks the clock.
fn wake_up(h: &Harness) {
    h.changed(PathBuf::new(), Vec::new());
}

fn wake(h: &Harness) {
    wake_up(h);
    h.idle();
}

fn is_watch_status(status: &str) -> bool {
    status.starts_with("Preparing to watch ")
}

fn is_scanning(u: &Update) -> bool {
    matches!(u, Update::Status(Some(s)) if s.starts_with("Scanning"))
}

#[test]
fn the_folders_are_rescanned_once_the_rescan_is_due() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a));
    h.idle();

    clock.advance(RESCAN_EVERY - Duration::from_secs(1));
    wake(&h);
    h.service.send(Request::ForgetAllMissing);
    h.wait_for(|u| match u {
        u if is_scanning(&u) => panic!("rescanned early"),
        Update::Status(None) => Some(()),
        _ => None,
    });

    clock.advance(Duration::from_secs(1));
    // The thread now rechecks the clock every second, so the rescan may start
    // before this request arrives; waiting for idle here could skip it.
    wake_up(&h);
    h.wait_for(|u| is_scanning(&u).then_some(()));
    h.idle();
}

#[test]
fn a_rescan_all_postpones_the_periodic_rescan() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a));
    h.idle();

    clock.advance(RESCAN_EVERY / 2);
    h.service.send(Request::RescanAll);
    h.idle();
    clock.advance(RESCAN_EVERY / 2);
    wake(&h);
    h.service.send(Request::ForgetAllMissing);
    h.wait_for(|u| match u {
        u if is_scanning(&u) => panic!("the rescan all should have reset the timer"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

/// The scans that start, by status, until the thread is idle, after a request
/// that only wakes it.
fn scans_started_on_waking(h: &Harness) -> Vec<String> {
    wake_up(h);
    let mut started = Vec::new();
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if s.ends_with("): checking folders") => {
            started.push(s);
            None
        }
        Update::Status(None) => Some(()),
        _ => None,
    });
    started
}

#[test]
fn each_folder_is_rescanned_a_day_after_its_own_last_scan() {
    let dir = two_folders();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    h.idle();
    clock.advance(RESCAN_EVERY / 2);
    h.service.send(Request::AddFolder(b.clone()));
    h.idle();

    clock.advance(RESCAN_EVERY / 2);
    assert_eq!(
        scans_started_on_waking(&h),
        [format!("Scanning {} (1/2): checking folders", a.display())]
    );
    clock.advance(RESCAN_EVERY / 2);
    assert_eq!(
        scans_started_on_waking(&h),
        [format!("Scanning {} (1/2): checking folders", b.display())]
    );
}

#[test]
fn a_scan_inside_a_folder_leaves_its_rescan_due() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    h.idle();
    clock.advance(RESCAN_EVERY / 2);
    h.changed(a.clone(), vec![a.join("Artist")]);
    h.idle();

    clock.advance(RESCAN_EVERY / 2);
    assert_eq!(
        scans_started_on_waking(&h),
        [format!("Scanning {} (1/2): checking folders", a.display())]
    );
}

/// A file rewritten in place while the app was closed leaves its
/// directory's mtime alone, so only a thorough startup scan reads it again.
#[test]
fn the_startup_scan_rereads_a_file_rewritten_in_place_only_when_thorough() {
    const HOUR: Duration = Duration::from_secs(60 * 60);
    // (startup scan, daily thorough scan, age of the last thorough scan, reread)
    let cases = [
        (ScanMode::Thorough, false, Some(HOUR), true),
        (ScanMode::Thorough, true, Some(HOUR), true),
        (ScanMode::Quick, false, None, false),
        (ScanMode::Quick, false, Some(48 * HOUR), false),
        (ScanMode::Quick, true, None, true),
        (ScanMode::Quick, true, Some(23 * HOUR), false),
        (ScanMode::Quick, true, Some(24 * HOUR), true),
        (ScanMode::Quick, true, Some(48 * HOUR), true),
    ];
    for (startup_scan, daily_thorough_scan, age, reread) in cases {
        let case = format!("{startup_scan:?}, daily {daily_thorough_scan}, age {age:?}");
        let dir = two_folders();
        dir.age("a");
        dir.age("a/Artist");
        prescanned(&dir, &["a"]);
        let a = dir.path().join("a");
        let clock = FakeClock::default();
        if let Some(age) = age {
            Library::open(&Harness::db(&dir))
                .unwrap()
                .record_folder_scan(&a, clock.now(), ScanMode::Thorough, Duration::ZERO)
                .unwrap();
            clock.advance(age);
        }
        let last_thorough = age.map(|_| 0);
        Settings {
            library_folders: vec![a.clone()],
            startup_scan,
            daily_thorough_scan,
            ..Settings::default()
        }
        .save(&Harness::config(&dir))
        .unwrap();
        dir.write("a/Artist/1.wav", &wav_bytes(44_100));

        let h = Harness::start_with_clock(dir, &clock);
        h.idle();
        let library = Library::open(&Harness::db(&h.dir)).unwrap();
        let durations: Vec<u64> = library
            .track_list()
            .unwrap()
            .iter()
            .map(|t| t.duration_ms)
            .collect();
        assert_eq!(durations.contains(&1000), reread, "{case}: {durations:?}");
        let thorough_ns = library.folder_scans(&[a]).unwrap()[0].unwrap().thorough_ns;
        let expected = if reread {
            Some(unix_ns(clock.now()))
        } else {
            last_thorough
        };
        assert_eq!(
            thorough_ns, expected,
            "{case}: when the last thorough scan was"
        );
    }
}

/// `a` is due a thorough scan and `b` isn't; both have a file rewritten in
/// place. Their directories are settled, so a quick scan skips them.
fn one_folder_due_a_thorough_scan(clock_now: SystemTime) -> (TempDir, PathBuf, PathBuf) {
    let dir = two_folders();
    for rel in ["a", "a/Artist", "b"] {
        dir.age(rel);
    }
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let mut library = Library::open(&Harness::db(&dir)).unwrap();
    for folder in [&a, &b] {
        library.scan(folder, ScanMode::Thorough, |_| {}).unwrap();
    }
    library
        .record_folder_scan(&b, clock_now, ScanMode::Thorough, Duration::ZERO)
        .unwrap();
    Settings {
        library_folders: vec![a.clone(), b.clone()],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    dir.write("a/Artist/1.wav", &wav_bytes(44_100));
    dir.write("b/1.wav", &wav_bytes(44_100));
    (dir, a, b)
}

/// The paths of the tracks lasting a second: the files rewritten and read
/// again.
fn reread(h: &Harness) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Library::open(&Harness::db(&h.dir))
        .unwrap()
        .track_list()
        .unwrap()
        .into_iter()
        .filter(|t| t.duration_ms == 1000)
        .map(|t| t.path)
        .collect();
    paths.sort();
    paths
}

fn thorough_ns(h: &Harness, folders: &[PathBuf]) -> Vec<Option<i64>> {
    Library::open(&Harness::db(&h.dir))
        .unwrap()
        .folder_scans(folders)
        .unwrap()
        .into_iter()
        .map(|scan| scan.and_then(|scan| scan.thorough_ns))
        .collect()
}

fn unix_ns(t: SystemTime) -> i64 {
    i64::try_from(t.duration_since(UNIX_EPOCH).unwrap().as_nanos()).unwrap()
}

#[test]
fn only_the_folders_due_a_thorough_scan_get_one_at_startup() {
    let clock = FakeClock::default();
    let (dir, a, b) = one_folder_due_a_thorough_scan(clock.now());
    clock.advance(Duration::from_secs(60 * 60));
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    assert_eq!(reread(&h), [a.join("Artist/1.wav")]);
    assert_eq!(
        thorough_ns(&h, &[a, b]),
        [Some(unix_ns(clock.now())), Some(0)]
    );
}

#[test]
fn a_folder_scan_records_how_long_it_took_for_its_mode() {
    let clock = FakeClock::default();
    let (dir, a, b) = one_folder_due_a_thorough_scan(clock.now());
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    let [a, b] = Library::open(&Harness::db(&h.dir))
        .unwrap()
        .folder_scans(&[a, b])
        .unwrap()[..]
    else {
        unreachable!()
    };
    let (a, b) = (a.unwrap(), b.unwrap());
    // Not a's quick time: a quick scan of a follows its thorough one when
    // its watch is set up only after that scan started.
    assert!(a.thorough_took_ms.is_some(), "a's thorough scan is timed");
    assert!(b.quick_took_ms.is_some(), "b's quick scan is timed");
    assert_eq!(
        b.thorough_took_ms,
        Some(0),
        "b keeps its earlier thorough time"
    );
}

#[test]
fn a_scan_of_a_directory_inside_a_folder_records_no_scan_of_the_folder() {
    let clock = FakeClock::default();
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start_with(dir, &clock, Duration::ZERO);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.library_size(), 2);
    h.idle();
    let folder_scan = |h: &Harness| {
        Library::open(&Harness::db(&h.dir))
            .unwrap()
            .folder_scans(std::slice::from_ref(&a))
            .unwrap()[0]
    };
    let before = folder_scan(&h);
    assert!(before.is_some_and(|scan| scan.quick_took_ms.is_some()));

    clock.advance(Duration::from_secs(60));
    watched_change(&h, &a.join("New"), 0);
    assert_eq!(h.library_size(), 3);
    h.idle();
    assert_eq!(folder_scan(&h), before);
}

#[test]
fn a_job_runs_while_a_scan_runs_and_the_scan_goes_on() {
    let (dir, a, b) = one_folder_due_a_thorough_scan(SystemTime::now());
    let held = a.clone();
    let (h, release) = start_holding(dir, move |status| {
        scanning(status, &held) && status.contains("reading tags")
    });
    h.wait_for(|u| {
        matches!(&u, Update::Status(Some(s)) if scanning(s, &a) && s.contains("reading tags"))
            .then_some(())
    });
    h.service.send(Request::RemoveFolder(b));
    assert_eq!(h.deleted().len(), 1, "b's track, while a's scan waits");
    drop(release);
    h.idle();
    assert_eq!(reread(&h), [a.join("Artist/1.wav")]);
    assert!(thorough_ns(&h, &[a])[0].is_some());
}

fn missing_ids(h: &Harness) -> Vec<i64> {
    h.wait_for(|u| match u {
        Update::Missing(tracks) => Some(tracks.iter().map(|t| t.id).collect()),
        _ => None,
    })
}

#[test]
fn unavailable_tracks_can_be_forgotten_one_at_a_time_or_all_at_once() {
    let dir = two_folders();
    dir.wav("a/3.wav");
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a));
    h.idle();
    h.dir.remove_dir("a/Artist");
    h.changed(h.dir.path().join("a"), vec![h.dir.path().join("a")]);
    let missing = missing_ids(&h);
    assert_eq!(missing.len(), 2);
    h.idle();

    let present = Library::open(&Harness::db(&h.dir))
        .unwrap()
        .track_list()
        .unwrap()[0]
        .id;
    h.service
        .send(Request::ForgetMissing(vec![missing[0], present]));
    assert_eq!(missing_ids(&h), missing[1..]);
    h.idle();

    h.service.send(Request::ForgetAllMissing);
    assert!(missing_ids(&h).is_empty());
    h.idle();
    assert_eq!(
        Library::open(&Harness::db(&h.dir))
            .unwrap()
            .track_list()
            .unwrap()
            .len(),
        1,
        "the present track stays"
    );
}

#[test]
fn unavailable_tracks_are_removed_while_watching_is_still_being_set_up() {
    let (dir, _, _) = two_configured_folders();
    prescanned(&dir, &["a", "b"]);
    dir.remove_dir("a/Artist");
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let held: Watch = Arc::new(move |folder: &Path, changed| {
        let _ = released.lock().unwrap().recv();
        watch_folder(folder, changed)
    });
    let h = Harness::start_watching_with(dir, &FakeClock::default(), PUBLISH_DELAY, held);
    let mut missing = h.wait_for(|u| match u {
        Update::Missing(tracks) if !tracks.is_empty() => {
            Some(tracks.iter().map(|t| t.id).collect::<Vec<_>>())
        }
        _ => None,
    });
    h.wait_for(|u| matches!(&u, Update::Status(Some(s)) if is_watch_status(s)).then_some(()));

    h.service.send(Request::ForgetAllMissing);
    let mut deleted = h.deleted();
    missing.sort_unstable();
    deleted.sort_unstable();
    assert_eq!(deleted, missing);
    assert!(missing_ids(&h).is_empty());

    drop(release);
    h.idle();
}

/// Starts the service on `dir` with every folder's watch setup held until
/// the returned sender drops.
fn start_with_watching_held(dir: TempDir) -> (Harness, Sender<()>) {
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let held: Watch = Arc::new(move |folder: &Path, changed| {
        let _ = released.lock().unwrap().recv();
        watch_folder(folder, changed)
    });
    let h = Harness::start_watching_with(dir, &FakeClock::default(), PUBLISH_DELAY, held);
    (h, release)
}

#[test]
fn removing_a_folder_does_not_wait_for_its_watch_setup() {
    let (dir, _, b) = two_configured_folders();
    prescanned(&dir, &["a", "b"]);
    let (h, release) = start_with_watching_held(dir);
    h.wait_for(|u| matches!(&u, Update::Status(Some(s)) if is_watch_status(s)).then_some(()));
    h.service.send(Request::RemoveFolder(b));
    assert_eq!(
        h.deleted().len(),
        1,
        "b's track, with the setups still held"
    );
    drop(release);
    h.idle();

    h.dir.wav("a/new.wav");
    assert_eq!(h.library_size(), 4, "a is watched");
}

#[test]
fn a_folder_is_scanned_quickly_once_its_watch_is_ready() {
    let dir = two_folders();
    Settings {
        library_folders: vec![dir.path().join("a")],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let (h, release) = start_with_watching_held(dir);
    assert_eq!(h.library_size(), 2);
    // Too late for the startup scan, too early for the watch.
    h.dir.wav("a/Artist/late.wav");
    drop(release);
    assert_eq!(h.library_size(), 3);
}

#[test]
fn the_missing_tracks_are_sent_after_loading() {
    let h = Harness::start(TempDir::new());
    h.loaded_size();
    let missing = h.wait_for(|u| match u {
        Update::Missing(tracks) => Some(tracks),
        _ => None,
    });
    assert!(missing.is_empty());
}

#[test]
fn startup_deletes_thumbnails_of_covers_no_longer_in_the_library() {
    let dir = TempDir::new();
    let stale = format!("cache/thumbnails/{}-320.jpg", "a".repeat(64));
    let stale = dir.write(&stale, b"");
    let other = dir.write("cache/thumbnails/notes.txt", b"");
    let h = Harness::start(dir);
    h.loaded_size();
    h.idle();
    assert!(!stale.exists());
    assert!(other.exists());
}

#[test]
fn adding_a_folder_reports_setting_up_watching_before_scanning() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    let first = h.wait_for(|u| match u {
        Update::Status(Some(s)) => Some(s),
        _ => None,
    });
    assert_eq!(first, watch_status(&a));
    h.wait_for(|u| is_scanning(&u).then_some(()));
    h.idle();
}

#[test]
fn removing_the_last_folder_reports_no_status() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    h.idle();
    h.service.send(Request::RemoveFolder(a));
    h.wait_for(|u| match u {
        Update::Status(Some(s)) => panic!("unexpected status {s:?}"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn adding_a_folder_reports_how_many_tags_are_left_to_read() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a));
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if s.contains("reading tags, 0 of 2") => Some(()),
        _ => None,
    });
    h.idle();
}

impl Harness {
    fn folders(&self) -> Vec<(PathBuf, Option<i64>)> {
        self.wait_for(|u| match u {
            Update::Folders(folders) => Some(
                folders
                    .into_iter()
                    .map(|f| (f.path, f.scan.map(|scan| scan.scanned_ns)))
                    .collect(),
            ),
            _ => None,
        })
    }
}

fn at(secs: i64) -> i64 {
    secs * 1_000_000_000
}

#[test]
fn adding_a_folder_lists_it_unscanned_then_scanned() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    clock.advance(Duration::from_secs(100));
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.folders(), [(a.clone(), None)]);
    assert_eq!(h.folders(), [(a, Some(at(100)))]);
}

#[test]
fn a_rescan_all_updates_every_folder_and_survives_a_restart() {
    let dir = two_folders();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    Settings {
        library_folders: vec![a.clone(), b.clone()],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let clock = FakeClock::default();
    clock.advance(Duration::from_secs(100));
    let h = Harness::start_with_clock(dir, &clock);
    assert_eq!(h.folders(), [(a.clone(), None), (b.clone(), None)]);
    h.idle();

    clock.advance(Duration::from_secs(50));
    h.service.send(Request::RescanAll);
    let scanned = [(a.clone(), Some(at(150))), (b.clone(), Some(at(150)))];
    // Each folder's time is sent as its scan ends.
    assert_eq!(
        h.folders(),
        [(a.clone(), Some(at(150))), (b.clone(), Some(at(100)))]
    );
    assert_eq!(h.folders(), scanned);
    h.idle();

    let Harness { dir, service, .. } = h;
    drop(service);
    let h = Harness::start_with_clock(dir, &clock);
    assert_eq!(h.folders(), scanned, "listed before the startup scan");
    h.idle();
}

#[test]
fn rescanning_a_directory_inside_a_folder_leaves_its_time_alone() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    h.idle();

    let inside = a.join("Artist");
    // A missing directory would be rescanned through its folder instead.
    assert!(inside.is_dir());
    clock.advance(Duration::from_secs(10));
    h.changed(a.clone(), vec![inside]);
    h.wait_for(|u| match u {
        Update::Folders(_) => panic!("only a scan of the whole folder counts"),
        Update::Status(None) => Some(()),
        _ => None,
    });
}

#[test]
fn an_unavailable_folder_stays_unscanned() {
    let dir = two_folders();
    let (a, gone) = (dir.path().join("a"), dir.path().join("unmounted"));
    Settings {
        library_folders: vec![a.clone(), gone.clone()],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let clock = FakeClock::default();
    clock.advance(Duration::from_secs(100));
    let h = Harness::start_with_clock(dir, &clock);
    assert_eq!(h.folders(), [(a.clone(), None), (gone.clone(), None)]);
    assert_eq!(h.folders(), [(a, Some(at(100))), (gone, None)]);
}

#[test]
fn a_folder_unavailable_at_startup_is_watched_once_it_is_scanned() {
    let dir = TempDir::new();
    let late = dir.path().join("unmounted");
    Settings {
        library_folders: vec![late],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let h = Harness::start(dir);
    h.idle();

    // Still missing: nothing to watch, so no retry.
    h.service.send(Request::RescanAll);
    h.wait_for(|u| match u {
        Update::Status(Some(status)) => {
            assert!(!is_watch_status(&status), "{status}");
            None
        }
        Update::Status(None) => Some(()),
        _ => None,
    });

    h.dir.wav("unmounted/1.wav");
    h.service.send(Request::RescanAll);
    assert_eq!(h.library_size(), 1);
    h.idle();

    h.dir.wav("unmounted/2.wav");
    assert_eq!(h.library_size(), 2);
}

// inotify refuses a folder it can't read; making one needs `std::os::unix`.
// Root reads it anyway, so run as root this checks nothing.
#[cfg(target_os = "linux")]
/// With a thorough scan on record the startup scan is quick, and without one
/// it is thorough: either way it is one scan.
#[test]
fn a_folder_that_cant_be_watched_is_tried_once_at_startup_and_again_by_the_next_scan() {
    use std::os::unix::fs::PermissionsExt;
    for thorough_on_record in [false, true] {
        let dir = TempDir::new();
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        if thorough_on_record {
            Library::open(&Harness::db(&dir))
                .unwrap()
                .record_folder_scan(
                    &locked,
                    SystemTime::UNIX_EPOCH,
                    ScanMode::Thorough,
                    Duration::ZERO,
                )
                .unwrap();
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::read_dir(&locked).is_err(),
            "the folder is still readable: run the tests as a user other than root"
        );
        Settings {
            library_folders: vec![locked.clone()],
            ..Settings::default()
        }
        .save(&Harness::config(&dir))
        .unwrap();
        let h = Harness::start(dir);
        // Counted when a scan follows: a setup still running once the scan
        // is done is shown again.
        let watch_attempts = || {
            let mut attempts = 0;
            let mut setting_up = false;
            h.wait_for(|u| match u {
                Update::Status(Some(status)) => {
                    attempts += usize::from(setting_up && status.starts_with("Scanning"));
                    setting_up = is_watch_status(&status);
                    None
                }
                Update::Status(None) => Some(()),
                _ => None,
            });
            attempts
        };
        let at_startup = watch_attempts();
        h.service.send(Request::RescanAll);
        let by_the_next_scan = watch_attempts();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            (at_startup, by_the_next_scan),
            (1, 1),
            "thorough scan on record: {thorough_on_record}"
        );
    }
}

#[test]
fn a_removed_folder_added_again_starts_unscanned() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    clock.advance(Duration::from_secs(100));
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.folders(), [(a.clone(), None)]);
    assert_eq!(h.folders(), [(a.clone(), Some(at(100)))]);
    h.idle();

    h.service.send(Request::RemoveFolder(a.clone()));
    assert_eq!(h.folders(), []);
    h.idle();
    clock.advance(Duration::from_secs(50));
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(h.folders(), [(a.clone(), None)]);
    assert_eq!(h.folders(), [(a, Some(at(150)))]);
}

#[test]
fn the_periodic_rescan_updates_the_folder_times() {
    let dir = two_folders();
    let a = dir.path().join("a");
    let clock = FakeClock::default();
    let h = Harness::start_with_clock(dir, &clock);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    h.idle();

    clock.advance(RESCAN_EVERY);
    let due = at(i64::try_from(RESCAN_EVERY.as_secs()).unwrap());
    // Only wakes the thread, which may already have started the rescan.
    wake_up(&h);
    h.wait_for(|u| match u {
        Update::Folders(folders) => {
            (folders[0].scan.map(|scan| scan.scanned_ns) == Some(due)).then_some(())
        }
        _ => None,
    });
}

// Only the tests that make links (`std::os::unix`) wait for the list.
#[cfg(unix)]
fn left_out_of(h: &Harness, wanted: usize) -> Vec<LeftOut> {
    h.wait_for(|u| match u {
        Update::Error(message) => panic!("reported as an error: {message}"),
        Update::LeftOut(files) => (files.len() == wanted).then(|| files.to_vec()),
        _ => None,
    })
}

#[cfg(unix)]
#[test]
fn what_a_scan_left_out_is_listed_not_reported_as_an_error() {
    use lune_core::LeftOutReason;

    let dir = TempDir::new();
    let song = dir.wav("a/1.wav");
    std::os::unix::fs::symlink(&song, dir.path().join("a/link.wav")).unwrap();
    dir.write("a/sub/bad.mp3", b"not an mp3");
    let a = dir.path().join("a");
    let resolved_a = std::fs::canonicalize(&a).unwrap();
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a.clone()));
    let left_out = left_out_of(&h, 2);
    assert_eq!(
        left_out[0],
        LeftOut {
            path: resolved_a.join("link.wav"),
            reason: LeftOutReason::Link,
        }
    );
    assert_eq!(left_out[1].path, resolved_a.join("sub/bad.mp3"));
    assert!(
        matches!(left_out[1].reason, LeftOutReason::Tags(_)),
        "{left_out:?}"
    );

    // Gone from disk, a rescan takes it off the list.
    h.dir.remove_dir("a/sub");
    h.service.send(Request::RescanAll);
    assert_eq!(left_out_of(&h, 1)[0].path, resolved_a.join("link.wav"));

    // Removed, the folder takes what it left out with it; added back, it
    // lists it again.
    h.service.send(Request::RemoveFolder(a.clone()));
    left_out_of(&h, 0);
    h.service.send(Request::AddFolder(a.clone()));
    assert_eq!(left_out_of(&h, 1)[0].path, resolved_a.join("link.wav"));
}

#[cfg(unix)]
#[test]
fn removing_a_folder_that_links_into_another_keeps_what_the_other_left_out() {
    let dir = TempDir::new();
    let song = dir.wav("a/sub/1.wav");
    std::os::unix::fs::symlink(&song, dir.path().join("a/sub/link.wav")).unwrap();
    dir.wav("c/2.wav");
    std::os::unix::fs::symlink(&song, dir.path().join("c/link.wav")).unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let c = dir.path().join("c");
    std::os::unix::fs::symlink(a.join("sub"), &b).unwrap();
    let linked = std::fs::canonicalize(&a).unwrap().join("sub/link.wav");
    let h = Harness::start(dir);
    h.idle();
    h.service.send(Request::AddFolder(a));
    left_out_of(&h, 1);
    h.service.send(Request::AddFolder(b.clone()));
    h.service.send(Request::RemoveFolder(b));
    // Neither changes the list, so the next one sent is what `c` adds to it.
    h.service.send(Request::AddFolder(c));
    let left_out = left_out_of(&h, 2);
    assert_eq!(left_out[0].path, linked, "{left_out:?}");
}

/// Starts the service on `dir`, holding the thread that sends the first
/// status that `hold` accepts until the returned sender sends (or drops).
/// Nothing is watched, so no scan follows a watch setup.
fn start_holding(
    dir: TempDir,
    hold: impl Fn(&str) -> bool + Send + Sync + 'static,
) -> (Harness, Sender<()>) {
    let (tx, updates) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(Some(released));
    let store = Store::load(Harness::config(&dir));
    let service = LibraryService::start(
        Harness::options(&dir, &store),
        Environment {
            watch: Arc::new(|_: &Path, _| Err(CoreError::Watch("not watched in this test".into()))),
            ..Environment::default()
        },
        move |u| {
            let held = matches!(&u, Update::Status(Some(status)) if hold(status));
            let _ = tx.send(u);
            if held && let Some(released) = released.lock().unwrap().take() {
                let _ = released.recv();
            }
        },
    );
    let harness = Harness {
        dir,
        service,
        updates,
    };
    (harness, release)
}

/// A library of folders `a` (three tracks) and `b` (one), both configured.
fn two_configured_folders() -> (TempDir, PathBuf, PathBuf) {
    let dir = two_folders();
    dir.wav("a/Artist/3.wav");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    Settings {
        library_folders: vec![a.clone(), b.clone()],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    (dir, a, b)
}

fn scanning(status: &str, folder: &Path) -> bool {
    status.starts_with(&format!("Scanning {} (", folder.display()))
}

#[test]
fn removing_a_folder_stops_its_scan_and_the_other_folders_are_scanned_after() {
    let (dir, a, b) = two_configured_folders();
    let held = a.clone();
    let (h, release) = start_holding(dir, move |status| {
        scanning(status, &held) && status.contains("reading tags")
    });
    let (a_shown, b_shown) = (a.clone(), b.clone());
    h.wait_for(|u| {
        matches!(&u, Update::Status(Some(s)) if scanning(s, &a_shown) && s.contains("reading tags"))
            .then_some(())
    });
    h.service.send(Request::RemoveFolder(a.clone()));
    drop(release);

    let folders = h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &b_shown) => {
            panic!("{} was scanned before the removal: {s}", b_shown.display())
        }
        Update::Folders(folders) => Some(folders.into_iter().map(|f| f.path).collect::<Vec<_>>()),
        _ => None,
    });
    assert_eq!(folders, std::slice::from_ref(&b));
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &a) => panic!("the removed folder resumed: {s}"),
        Update::Status(Some(s)) => scanning(&s, &b).then_some(()),
        _ => None,
    });
    let size = h.wait_for(|u| match u {
        Update::Library(catalog) => Some(catalog.len()),
        Update::Status(Some(s)) if scanning(&s, &a) => panic!("the removed folder resumed: {s}"),
        _ => None,
    });
    assert_eq!(size, 1, "only b's track");
    h.idle();
}

#[test]
fn a_watched_change_waits_for_the_running_scan_instead_of_stopping_it() {
    let (dir, a, b) = two_configured_folders();
    let held = a.clone();
    let (h, release) = start_holding(dir, move |status| {
        scanning(status, &held) && status.contains("reading tags")
    });
    let a_shown = a.clone();
    h.wait_for(|u| {
        matches!(&u, Update::Status(Some(s)) if scanning(s, &a_shown) && s.contains("reading tags"))
            .then_some(())
    });
    h.changed(b.clone(), vec![b.clone()]);
    drop(release);

    let mut size = None;
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &a) && s.contains("checking folders") => {
            panic!("the scan of a was stopped and started over: {s}")
        }
        Update::Library(catalog) => {
            size = Some(catalog.len());
            None
        }
        Update::Status(None) => Some(()),
        _ => None,
    });
    assert_eq!(size, Some(4));
}

#[test]
fn tracks_a_scan_marks_missing_show_up_after_a_job_sent_during_it() {
    let (dir, a, _) = two_configured_folders();
    prescanned(&dir, &["a", "b"]);
    dir.remove_dir("a/Artist");
    // Its only file to read fails, so the scan adds nothing.
    dir.write("a/unreadable.wav", b"not audio");
    let held = a.clone();
    let (h, release) = start_holding(dir, move |status| {
        scanning(status, &held) && status.contains("reading tags")
    });
    assert_eq!(h.loaded_size(), 4);
    let a_shown = a.clone();
    h.wait_for(|u| {
        matches!(&u, Update::Status(Some(s)) if scanning(s, &a_shown) && s.contains("reading tags"))
            .then_some(())
    });
    h.service.send(Request::ForgetMissing(Vec::new()));
    drop(release);

    let size = h.wait_for(|u| match u {
        Update::Library(catalog) => Some(catalog.len()),
        Update::Status(None) => panic!("idle with the missing tracks still shown"),
        _ => None,
    });
    assert_eq!(size, 1, "only b's track");
}

#[test]
fn rescan_now_sent_again_and_again_scans_each_folder_once() {
    let (dir, a, b) = two_configured_folders();
    let held = a.clone();
    let (h, release) = start_holding(dir, move |status| {
        scanning(status, &held) && status.contains("reading tags")
    });
    h.wait_for(|u| {
        matches!(&u, Update::Status(Some(s)) if scanning(s, &a) && s.contains("reading tags"))
            .then_some(())
    });
    // a's thorough startup scan is running and b's is queued.
    for _ in 0..10 {
        h.service.send(Request::RescanAll);
    }
    drop(release);
    let mut started = Vec::new();
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if s.ends_with("): checking folders") => {
            started.push(s);
            None
        }
        Update::Status(None) => Some(()),
        _ => None,
    });
    assert_eq!(
        started,
        [format!("Scanning {} (1/2): checking folders", b.display())]
    );
}

#[test]
fn a_folder_added_while_a_removed_one_is_pruned_keeps_the_tracks_they_share() {
    let dir = TempDir::new();
    dir.wav("music/a/1.wav");
    dir.wav("music/b/2.wav");
    // Settled, so a scan that took them as known would skip them from then on.
    for rel in ["music", "music/a", "music/b"] {
        dir.age(rel);
    }
    let (music, a) = (dir.path().join("music"), dir.path().join("music/a"));
    Settings {
        library_folders: vec![a.clone()],
        ..Settings::default()
    }
    .save(&Harness::config(&dir))
    .unwrap();
    let h = Harness::start(dir);
    h.idle();

    h.service.send(Request::RemoveFolder(a));
    h.service.send(Request::AddFolder(music.clone()));
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &music) => {
            panic!("scanned before the prune it would undo: {s}")
        }
        Update::Deleted(_) => Some(()),
        _ => None,
    });
    h.idle();
    let tracks = Library::open(&Harness::db(&h.dir))
        .unwrap()
        .track_list()
        .unwrap();
    assert_eq!(tracks.len(), 2, "{tracks:?}");
}

#[test]
fn a_folder_that_doesnt_answer_holds_its_scans_and_the_prune_but_not_the_others() {
    let (dir, a, b) = two_configured_folders();
    dir.wav("c/stray.wav");
    prescanned(&dir, &["a", "b", "c"]);
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let held = b.clone();
    let resolve: Resolve = Arc::new(move |folder: &Path| {
        if folder == held {
            let _ = released.lock().unwrap().recv();
        }
        std::fs::canonicalize(folder)
    });
    let h = Harness::start_using(
        dir,
        &FakeClock::default(),
        PUBLISH_DELAY,
        STALL_DEADLINE,
        Arc::new(watch_folder),
        resolve,
    );
    let waiting = format!("Waiting for {}", b.display());
    let (mut a_scanned, mut b_waited) = (false, false);
    h.wait_for(|u| {
        match u {
            Update::Deleted(ids) => panic!("pruned {ids:?} without b's answer"),
            Update::Status(Some(s)) if scanning(&s, &b) => panic!("scanned b unanswered"),
            Update::Status(Some(s)) if scanning(&s, &a) => a_scanned = true,
            Update::Status(Some(s)) if s == waiting => b_waited = true,
            _ => {}
        }
        (a_scanned && b_waited).then_some(())
    });

    drop(release);
    h.wait_for(|u| match u {
        Update::Deleted(ids) => panic!("pruned {ids:?} after the prune was skipped"),
        Update::Status(Some(s)) if scanning(&s, &b) => Some(()),
        _ => None,
    });
    h.idle();
    let tracks = Library::open(&Harness::db(&h.dir))
        .unwrap()
        .track_list()
        .unwrap();
    assert_eq!(tracks.len(), 5, "c's stray track is kept: {tracks:?}");
}

struct Stuck {
    /// Sent each time a scan of `b` gets stuck.
    stuck: Receiver<()>,
    /// Dropping it lets `b`'s scans go on.
    release: Sender<()>,
}

/// Starts the library on folders `a` and `b`, with `b`'s scans stuck, as on
/// a share that stopped answering after its probe.
fn start_with_b_stuck(stall_deadline: Duration) -> (Harness, PathBuf, PathBuf, Stuck) {
    let (dir, a, b) = two_configured_folders();
    prescanned(&dir, &["a", "b"]);
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (stuck_tx, stuck) = mpsc::channel();
    let held = b.clone();
    let resolve: Resolve = Arc::new(move |folder: &Path| {
        if folder == held && std::thread::current().name() == Some("lune-scan") {
            let _ = stuck_tx.send(());
            let _ = released.lock().unwrap().recv();
        }
        std::fs::canonicalize(folder)
    });
    let h = Harness::start_using(
        dir,
        &FakeClock::default(),
        PUBLISH_DELAY,
        stall_deadline,
        Arc::new(|_: &Path, _| Err(CoreError::Watch("not watched in this test".into()))),
        resolve,
    );
    (h, a, b, Stuck { stuck, release })
}

fn stored_tracks(h: &Harness) -> Vec<ListTrack> {
    Library::open_read_only(&Harness::db(&h.dir))
        .unwrap()
        .track_list()
        .unwrap()
}

/// Adds a track to `a`, rescans, and waits for it to show up while `b` stays
/// stuck.
fn a_is_scanned_while_b_is_stuck(h: &Harness, a: &Path, b: &Path) {
    let tracks = stored_tracks(h).len();
    h.dir.wav("a/New/1.wav");
    h.service.send(Request::RescanAll);
    let mut a_scanned = false;
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, a) => {
            a_scanned = true;
            None
        }
        Update::Library(catalog) if a_scanned => (catalog.len() == tracks + 1).then_some(()),
        _ => None,
    });
    let waiting = format!("Waiting for {}", b.display());
    h.wait_for(|u| matches!(u, Update::Status(Some(s)) if s == waiting).then_some(()));
}

#[test]
fn a_scan_that_stops_answering_is_set_aside_and_tried_again_once_its_folder_answers() {
    let (h, a, b, Stuck { release, .. }) = start_with_b_stuck(Duration::from_millis(500));
    let waiting = format!("Waiting for {}", b.display());
    h.wait_for(|u| matches!(u, Update::Status(Some(s)) if s == waiting).then_some(()));
    a_is_scanned_while_b_is_stuck(&h, &a, &b);

    h.dir.wav("b/New/1.wav");
    drop(release);
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &b) => Some(()),
        _ => None,
    });
    h.idle();
    let tracks = stored_tracks(&h);
    assert!(
        tracks.iter().any(|t| t.path.ends_with("b/New/1.wav")),
        "b is scanned once it answers: {tracks:?}"
    );
}

#[test]
fn removing_a_folder_whose_scan_is_stuck_lets_the_others_be_scanned() {
    let (h, a, b, held) = start_with_b_stuck(Duration::from_secs(3600));
    held.stuck
        .recv_timeout(WAIT)
        .expect("b's scan never started");
    h.service.send(Request::RemoveFolder(b));
    h.deleted();
    let tracks = stored_tracks(&h).len();
    h.dir.wav("a/New/1.wav");
    h.service.send(Request::RescanAll);
    h.wait_for(|u| match u {
        Update::Status(Some(s)) if scanning(&s, &a) => Some(()),
        _ => None,
    });
    h.idle();
    assert_eq!(stored_tracks(&h).len(), tracks + 1);
}
