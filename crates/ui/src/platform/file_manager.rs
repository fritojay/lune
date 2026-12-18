//! Shows a file selected in its folder in the system file manager, behind
//! [`FileManager`] so callers don't depend on the platform.

use std::io;
use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;
use std::process::Command;

pub trait FileManager {
    /// Shows `path` in its folder, selected where the file manager can
    /// select it. Blocks until the file manager has been asked, so call it
    /// off the UI thread.
    fn reveal(&self, path: &Path) -> io::Result<()>;
}

pub fn system() -> impl FileManager {
    System
}

struct System;

/// `open -R`, never `open` on the folder: opening a folder named like a
/// bundle (`Foo.app`) launches it.
#[cfg(target_os = "macos")]
impl FileManager for System {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        let status = Command::new("/usr/bin/open").arg("-R").arg(path).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("open -R {status}")))
        }
    }
}

#[cfg(windows)]
impl FileManager for System {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        use std::os::windows::process::CommandExt;
        // By full path: a bare name is looked for in the app's folder first.
        let explorer = windows_directory()?.join("explorer.exe");
        // Explorer parses its command line itself, not by the C runtime's
        // quoting rules. A Windows path can't hold `"`.
        let mut select = std::ffi::OsString::from("/select,\"");
        select.push(explorer_path(path));
        select.push("\"");
        // Explorer's exit code means nothing, even on success.
        Command::new(explorer).raw_arg(select).status().map(drop)
    }
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "finding the Windows folder is a Win32 call")]
fn windows_directory() -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
    // MAX_PATH; the call says how much it needs when that is too short.
    let mut buffer = vec![0u16; 260];
    loop {
        // SAFETY: the buffer is live and writable for the length the call
        // is given with it.
        let len = unsafe { GetWindowsDirectoryW(Some(&mut buffer)) } as usize;
        match len {
            0 => return Err(io::Error::last_os_error()),
            // The length without the terminating NUL.
            len if len < buffer.len() => {
                buffer.truncate(len);
                return Ok(std::ffi::OsString::from_wide(&buffer).into());
            }
            // The size needed, NUL included.
            len => buffer.resize(len, 0),
        }
    }
}

/// `path` without the verbatim prefix (`\\?\`) `canonicalize` gives library
/// paths, which Explorer doesn't understand. Other verbatim paths, such as
/// `\\?\Volume{…}`, are left as they are.
#[cfg(any(windows, test))]
fn explorer_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if starts_with_drive(rest) => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

#[cfg(any(windows, test))]
fn starts_with_drive(path: &str) -> bool {
    match path.as_bytes() {
        [letter, b':'] => letter.is_ascii_alphabetic(),
        [letter, b':', b'\\', ..] => letter.is_ascii_alphabetic(),
        _ => false,
    }
}

#[cfg(target_os = "linux")]
impl FileManager for System {
    fn reveal(&self, path: &Path) -> io::Result<()> {
        // Opening a FIFO would block until something writes to it.
        if !std::fs::metadata(path)?.is_file() {
            return Err(io::Error::other("it is not a regular file"));
        }
        let file = std::fs::File::open(path)?;
        linux::first_that_works(&[
            ("the OpenURI portal", &|| linux::open_directory(&file)),
            ("the file manager", &|| linux::show_items(path)),
            ("xdg-open", &|| linux::open_folder(path)),
        ])
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::File;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    use dbus::Message;
    use dbus::arg::PropMap;
    use dbus::blocking::Connection;
    use dbus::message::MatchRule;

    use super::Command;
    use crate::services::uri;

    pub type Step<'a> = (&'a str, &'a dyn Fn() -> io::Result<()>);

    pub fn first_that_works(steps: &[Step]) -> io::Result<()> {
        let mut last = io::Error::other("there is no way to show it");
        for (name, step) in steps {
            match step() {
                Ok(()) => return Ok(()),
                Err(err) => {
                    tracing::debug!(%err, "{name} could not show the file");
                    last = err;
                }
            }
        }
        Err(last)
    }

    /// Starting a file manager can take a while.
    const TIMEOUT: Duration = Duration::from_secs(25);

    /// The portal needs no Flatpak permission. It takes the file as a
    /// descriptor, since a path in the sandbox may not be the host's.
    pub fn open_directory(file: &File) -> io::Result<()> {
        let fd = OwnedFd::from(file.try_clone()?);
        let connection = Connection::new_session().map_err(io::Error::other)?;
        // Matched before the call, so the answer can't come before it.
        let (responses, received) = mpsc::channel();
        connection
            .add_match(
                MatchRule::new_signal("org.freedesktop.portal.Request", "Response"),
                move |(response,): (u32,), _: &Connection, message: &Message| {
                    if let (Some(request), Some(sender)) = (message.path(), message.sender()) {
                        let _ = responses.send(Answer {
                            request: request.into_static(),
                            sender: sender.to_string(),
                            response,
                        });
                    }
                    true
                },
            )
            .map_err(io::Error::other)?;
        let deadline = Instant::now() + TIMEOUT;
        let call = connection
            .with_proxy(PORTAL, "/org/freedesktop/portal/desktop", TIMEOUT)
            .method_call::<(dbus::Path<'static>,), _, _, _>(
                "org.freedesktop.portal.OpenURI",
                "OpenDirectory",
                ("", fd, PropMap::new()),
            );
        let request = match call {
            Ok((request,)) => request,
            Err(err) => return asked(Err(err)),
        };
        // Any peer can send this connection a Response, so only the
        // portal's counts. It is running now: it took the call.
        let owner = connection
            .with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", TIMEOUT)
            .method_call::<(String,), _, _, _>("org.freedesktop.DBus", "GetNameOwner", (PORTAL,));
        let portal = match owner {
            Ok((portal,)) => portal,
            Err(err) => {
                tracing::debug!(%err, "the portal took the call but has no owner to hear from");
                return Ok(());
            }
        };
        let wait = |left| connection.process(left).map(drop).map_err(io::Error::other);
        answered(response(&received, &request, &portal, deadline, wait)?)
    }

    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    /// A `Response` signal, as it came.
    pub struct Answer {
        pub request: dbus::Path<'static>,
        pub sender: String,
        pub response: u32,
    }

    /// The answer `portal` gives to `request`, or `None` if it gives none
    /// by `deadline`. `wait` takes in messages for up to the time it is
    /// given.
    pub fn response(
        received: &Receiver<Answer>,
        request: &dbus::Path,
        portal: &str,
        deadline: Instant,
        mut wait: impl FnMut(Duration) -> io::Result<()>,
    ) -> io::Result<Option<u32>> {
        loop {
            let answer = received.try_iter().find_map(|answer| {
                (answer.request == *request && answer.sender == portal).then_some(answer.response)
            });
            if answer.is_some() {
                return Ok(answer);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            wait(left)?;
        }
    }

    /// Taking the call only means the portal will try, so the next way is tried
    /// only if it answers that it failed: a dismissal (1) or no answer isn't one.
    pub fn answered(response: Option<u32>) -> io::Result<()> {
        match response {
            None | Some(0 | 1) => Ok(()),
            Some(code) => Err(io::Error::other(format!(
                "the portal could not show it ({code})"
            ))),
        }
    }

    pub fn show_items(path: &Path) -> io::Result<()> {
        let connection = Connection::new_session().map_err(io::Error::other)?;
        asked(
            connection
                .with_proxy(
                    "org.freedesktop.FileManager1",
                    "/org/freedesktop/FileManager1",
                    TIMEOUT,
                )
                .method_call::<(), _, _, _>(
                    "org.freedesktop.FileManager1",
                    "ShowItems",
                    (vec![uri::file_uri(path.as_os_str().as_bytes())], ""),
                ),
        )
    }

    /// Opens the folder without selecting the file, for desktops with
    /// neither D-Bus service.
    pub fn open_folder(path: &Path) -> io::Result<()> {
        let folder = path
            .parent()
            .ok_or_else(|| io::Error::other("the file has no folder"))?;
        // Waited for, so it is reaped and its exit status says whether it
        // worked. Where xdg-open runs the file manager in the foreground
        // that lasts until its window closes, which holds only this thread.
        let status = Command::new("xdg-open").arg(folder).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("xdg-open {status}")))
        }
    }

    /// A call that timed out may still be carried out, so it counts as
    /// asked: trying the next way could open a second window.
    pub fn asked(call: Result<(), dbus::Error>) -> io::Result<()> {
        match call {
            Err(err) if err.name() == Some("org.freedesktop.DBus.Error.NoReply") => {
                tracing::debug!(%err, "no answer; it may still show the file");
                Ok(())
            }
            call => call.map_err(io::Error::other),
        }
    }
}

#[cfg(test)]
#[path = "../tests/platform/file_manager_test.rs"]
mod tests;
