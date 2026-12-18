//! One app per library: a second launch asks the running app to bring its
//! window forward, then quits.
//!
//! A message is lines ending in an empty line: "raise", then optionally
//! "token=<activation token>". Unknown lines are ignored, so later versions
//! can add their own. The app answers "ok", as the Qt app's
//! `single_instance.h` does.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, AsyncApp};
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{ListenerOptions, Name, Stream};

const REPLY: &[u8] = b"ok\n";
const TOKEN_KEY: &str = "token=";
const MAX_MESSAGE_BYTES: u64 = 64 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(1);

/// Whether the app listening at `address` heard the request. `token` lets
/// it take focus on Wayland, where only the launched app may.
pub fn bring_running_forward(address: &str, token: &str) -> bool {
    match send(address, token) {
        Ok(heard) => heard,
        Err(err) => {
            tracing::debug!(%address, %err, "no running app answered");
            false
        }
    }
}

/// Brings the app's windows forward when another launch asks. Any socket
/// left at `address` is a crashed app's: the caller holds the library's
/// lock.
pub fn listen(address: &str, cx: &mut App) {
    let listener = name(address).and_then(|name| {
        let options = ListenerOptions::new().name(name).try_overwrite(true);
        #[cfg(unix)]
        let options = {
            use interprocess::os::unix::local_socket::ListenerOptionsExt;
            options.mode(0o600)
        };
        options.create_sync()
    });
    let listener = match listener {
        Ok(listener) => listener,
        Err(err) => {
            tracing::warn!(%address, %err, "a second launch can't bring this window forward");
            return;
        }
    };
    tracing::debug!(%address, "listening for other launches");
    let (raise, mut raised) = mpsc::unbounded();
    let spawned = thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream.and_then(read_request) {
                    Ok(token) => {
                        if raise.unbounded_send(token).is_err() {
                            return;
                        }
                    }
                    Err(err) => tracing::debug!(%err, "a launch's request couldn't be read"),
                }
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "a second launch can't bring this window forward");
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(token) = raised.next().await {
            cx.update(|cx| raise_windows(&token, cx));
        }
    })
    .detach();
}

fn send(address: &str, token: &str) -> io::Result<bool> {
    let mut stream = Stream::connect(name(address)?)?;
    stream.set_recv_timeout(Some(REPLY_TIMEOUT))?;
    stream.set_send_timeout(Some(REPLY_TIMEOUT))?;
    stream.write_all(message(token).as_bytes())?;
    let mut reply = [0; REPLY.len()];
    stream.read_exact(&mut reply)?;
    Ok(reply == REPLY)
}

/// Reads a request and answers it, returning its activation token, which
/// may be empty.
fn read_request(mut stream: Stream) -> io::Result<String> {
    stream.set_recv_timeout(Some(REPLY_TIMEOUT))?;
    stream.set_send_timeout(Some(REPLY_TIMEOUT))?;
    let mut lines = BufReader::new((&mut stream).take(MAX_MESSAGE_BYTES)).lines();
    let mut token = String::new();
    loop {
        let line = lines.next().ok_or(io::ErrorKind::UnexpectedEof)??;
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix(TOKEN_KEY) {
            token = value.to_owned();
        }
    }
    drop(lines);
    stream.write_all(REPLY)?;
    Ok(token)
}

fn message(token: &str) -> String {
    let mut message = String::from("raise\n");
    if !token.is_empty() && !token.contains('\n') {
        message.push_str(TOKEN_KEY);
        message.push_str(token);
        message.push('\n');
    }
    message.push('\n');
    message
}

fn raise_windows(token: &str, cx: &mut App) {
    cx.activate(true);
    for window in cx.windows() {
        window
            .update(cx, |_, window, _| {
                if !window.activate_with_token(token) {
                    window.activate();
                }
            })
            .ok();
    }
}

/// The socket at `address`. A bare name is put where Qt puts it: in the
/// per-user temporary folder on Unix, as a named pipe on Windows.
fn name(address: &str) -> io::Result<Name<'static>> {
    #[cfg(windows)]
    {
        use interprocess::local_socket::GenericNamespaced;
        address.to_owned().to_ns_name::<GenericNamespaced>()
    }
    #[cfg(not(windows))]
    {
        use interprocess::local_socket::GenericFilePath;
        let mut path = PathBuf::from(address);
        if !path.is_absolute() {
            path = std::env::temp_dir().join(path);
        }
        path.to_fs_name::<GenericFilePath>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_carries_a_token_only_when_it_is_one_line() {
        assert_eq!(message(""), "raise\n\n");
        assert_eq!(message("abc"), "raise\ntoken=abc\n\n");
        assert_eq!(message("a\nb"), "raise\n\n");
    }

    #[test]
    fn a_running_app_answers_and_passes_on_the_token() {
        let dir = std::env::temp_dir().join(format!("lune-gpui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let address = dir.join("instance").to_str().unwrap().to_owned();
        let listener = ListenerOptions::new()
            .name(name(&address).unwrap())
            .create_sync()
            .unwrap();
        let server = thread::spawn(move || read_request(listener.accept().unwrap()).unwrap());
        assert!(bring_running_forward(&address, "abc"));
        assert_eq!(server.join().unwrap(), "abc");
        #[expect(clippy::disallowed_methods, reason = "test fixture in a temp dir")]
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_listening_is_not_heard() {
        let address = std::env::temp_dir()
            .join(format!("lune-gpui-none-{}", std::process::id()))
            .to_str()
            .unwrap()
            .to_owned();
        assert!(!bring_running_forward(&address, ""));
    }
}
