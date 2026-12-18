use super::*;

#[test]
fn explorer_gets_library_paths_without_their_verbatim_prefix() {
    for (path, explorer) in [
        (r"\\?\C:\music\a.flac", r"C:\music\a.flac"),
        (r"\\?\d:\a.flac", r"d:\a.flac"),
        (r"\\?\C:", r"C:"),
        (r"\\?\UNC\server\share\a.flac", r"\\server\share\a.flac"),
        (r"C:\music\a.flac", r"C:\music\a.flac"),
        (r"\\server\share\a.flac", r"\\server\share\a.flac"),
        (r"\\?\Volume{0b1c}\a.flac", r"\\?\Volume{0b1c}\a.flac"),
        (r"\\?\1:\a.flac", r"\\?\1:\a.flac"),
        (r"\\?\C:a.flac", r"\\?\C:a.flac"),
        (r"\\?\", r"\\?\"),
        ("", ""),
    ] {
        assert_eq!(
            explorer_path(Path::new(path)),
            Path::new(explorer),
            "{path}"
        );
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;
    use std::io;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::super::linux::{Answer, answered, asked, first_that_works, response};
    use super::super::{FileManager, system};
    use crate::test_util::TempDir;

    #[test]
    fn only_a_regular_file_is_shown_and_others_fail_before_any_call() {
        let dir = TempDir::new();
        let fifo = dir.path().join("pipe.flac");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());

        let gone = system().reveal(&dir.path().join("gone.flac")).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        for path in [dir.path(), fifo.as_path()] {
            let err = system().reveal(path).unwrap_err();
            assert_eq!(
                err.to_string(),
                "it is not a regular file",
                "{}",
                path.display()
            );
        }
    }

    /// Runs steps that work or fail as `works` says, and returns the result
    /// with the steps that ran.
    fn run(works: &[bool]) -> (Result<(), String>, Vec<usize>) {
        let ran = RefCell::new(Vec::new());
        let step = |i: usize| {
            ran.borrow_mut().push(i);
            if works[i] {
                Ok(())
            } else {
                Err(io::Error::other(format!("step {i}")))
            }
        };
        let calls: Vec<Box<dyn Fn() -> io::Result<()> + '_>> = (0..works.len())
            .map(|i| Box::new(move || step(i)) as Box<dyn Fn() -> io::Result<()>>)
            .collect();
        let steps: Vec<_> = calls.iter().map(|call| ("step", &**call)).collect();
        let result = first_that_works(&steps).map_err(|err| err.to_string());
        (result, ran.borrow().clone())
    }

    #[test]
    fn the_ways_to_show_a_file_are_tried_in_order_until_one_works() {
        assert_eq!(run(&[true, true, true]), (Ok(()), vec![0]));
        assert_eq!(run(&[false, true, true]), (Ok(()), vec![0, 1]));
        assert_eq!(run(&[false, false, true]), (Ok(()), vec![0, 1, 2]));
        assert_eq!(
            run(&[false, false, false]),
            (Err("step 2".to_owned()), vec![0, 1, 2])
        );
        assert!(run(&[]).0.is_err());
    }

    #[test]
    fn a_call_that_timed_out_counts_as_asked_and_other_errors_do_not() {
        let error = |name| Err(dbus::Error::new_custom(name, "message"));
        assert!(asked(Ok(())).is_ok());
        assert!(asked(error("org.freedesktop.DBus.Error.NoReply")).is_ok());
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.UnknownMethod",
            "org.freedesktop.portal.Error.Failed",
        ] {
            assert!(asked(error(name)).is_err(), "{name}");
        }
    }

    #[test]
    fn the_portal_failing_is_an_error_and_any_other_answer_counts_as_asked() {
        for response in [None, Some(0), Some(1)] {
            assert!(answered(response).is_ok(), "{response:?}");
        }
        for code in [2, 3, u32::MAX] {
            assert!(answered(Some(code)).is_err(), "{code}");
        }
    }

    const PORTAL: &str = ":1.7";
    const REQUEST: &str = "/org/freedesktop/portal/desktop/request/1_9/t1";

    fn answer(request: &str, sender: &str, response: u32) -> Answer {
        Answer {
            request: dbus::Path::new(request).unwrap(),
            sender: sender.to_owned(),
            response,
        }
    }

    /// A deadline no scripted case reaches, so none depends on timing.
    fn never() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    /// `response` for `REQUEST` from `PORTAL`, with `before` already
    /// received and each wait receiving the next of `during`; with how
    /// many times it waited. A wait past `during` sleeps out the
    /// deadline, which must then be near.
    fn wait_for(
        before: Vec<Answer>,
        during: Vec<io::Result<Vec<Answer>>>,
        deadline: Instant,
    ) -> (io::Result<Option<u32>>, usize) {
        let (sent, received) = mpsc::channel();
        for answer in before {
            sent.send(answer).unwrap();
        }
        let mut during = during.into_iter();
        let mut waits = 0;
        let result = response(
            &received,
            &dbus::Path::new(REQUEST).unwrap(),
            PORTAL,
            deadline,
            |left| {
                waits += 1;
                let Some(answers) = during.next() else {
                    assert!(left < Duration::from_secs(1), "waited past the script");
                    std::thread::sleep(left);
                    return Ok(());
                };
                for answer in answers? {
                    sent.send(answer).unwrap();
                }
                Ok(())
            },
        );
        (result, waits)
    }

    #[test]
    fn only_the_portals_answer_to_this_request_counts() {
        let others = || {
            vec![
                answer("/org/freedesktop/portal/desktop/request/1_9/t2", PORTAL, 2),
                answer(REQUEST, ":1.66", 2),
            ]
        };
        let (got, waits) = wait_for(others(), vec![], Instant::now());
        assert_eq!((got.unwrap(), waits), (None, 0));

        let mut before = others();
        before.push(answer(REQUEST, PORTAL, 0));
        let (got, waits) = wait_for(before, vec![], never());
        assert_eq!((got.unwrap(), waits), (Some(0), 0));

        let mut during = others();
        during.push(answer(REQUEST, PORTAL, 2));
        let (got, waits) = wait_for(others(), vec![Ok(vec![]), Ok(during)], never());
        assert_eq!((got.unwrap(), waits), (Some(2), 2));
    }

    #[test]
    fn waiting_for_the_portal_stops_at_the_deadline_or_a_failed_wait() {
        let soon = Instant::now() + Duration::from_millis(20);
        assert_eq!(wait_for(vec![], vec![], soon).0.unwrap(), None);

        let failed = vec![Err(io::Error::other("bus gone"))];
        let (got, waits) = wait_for(vec![], failed, never());
        assert_eq!(
            (got.unwrap_err().to_string(), waits),
            ("bus gone".to_owned(), 1)
        );
    }
}
