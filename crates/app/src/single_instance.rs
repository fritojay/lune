//! One app per library: a second launch asks the running app to bring its
//! window forward, then quits.
//!
//! A message is lines ending in an empty line: "raise", then optionally
//! "token=<activation token>". Unknown lines are ignored, so later versions
//! can add their own. The app answers "ok".

use std::io::{self, BufRead, BufReader, Read, Write};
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

/// Waits for the answer on another thread: named pipes have no timeouts. A
/// hung app leaves that thread blocked until this launch quits.
fn send(address: &str, token: &str) -> io::Result<bool> {
    let name = name(address)?;
    let message = message(token);
    let (answered, answer) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || answered.send(exchange(name, &message)).ok())?;
    answer
        .recv_timeout(REPLY_TIMEOUT)
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

fn exchange(name: Name<'static>, message: &str) -> io::Result<bool> {
    let mut stream = Stream::connect(name)?;
    stream.write_all(message.as_bytes())?;
    let mut reply = [0; REPLY.len()];
    stream.read_exact(&mut reply)?;
    Ok(reply == REPLY)
}

/// Reads a request and answers it, returning its activation token, which
/// may be empty.
fn read_request(mut stream: Stream) -> io::Result<String> {
    // Named pipes have no timeouts; a stalled launch frees the pipe when it
    // gives up and quits.
    if let Err(err) = stream
        .set_recv_timeout(Some(REPLY_TIMEOUT))
        .and_then(|()| stream.set_send_timeout(Some(REPLY_TIMEOUT)))
        && err.kind() != io::ErrorKind::Unsupported
    {
        return Err(err);
    }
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

/// The socket at `address`. A bare name is put in the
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
        let mut path = std::path::PathBuf::from(address);
        if !path.is_absolute() {
            path = std::env::temp_dir().join(path);
        }
        path.to_fs_name::<GenericFilePath>()
    }
}

#[cfg(test)]
#[path = "tests/single_instance_test.rs"]
mod tests;
