//! The real path of a folder the Flatpak's folder picker gave as a document
//! portal path (`/run/user/<uid>/doc/<id>/<name>`). The picker gives those
//! for folders the sandbox can only read, and they deliver no inotify
//! events, so a library folder added by one would never be watched.

use std::path::{Component, Path, PathBuf};

/// Where `folder` should be added from.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    /// The folder itself, or the real path of the document portal path it was.
    Real(PathBuf),
    /// A document portal path whose real path the sandbox can't read: it is
    /// scanned but not watched.
    Unwatched(PathBuf),
}

/// `folder`, as a path the sandbox reads it by directly when it can.
pub fn resolve(folder: PathBuf) -> Resolved {
    resolve_with(folder, system::host_path, |path| {
        std::fs::read_dir(path).is_ok()
    })
}

/// `host_path` gives the real path of a document id, and `readable` says
/// whether the sandbox can read a folder.
fn resolve_with(
    folder: PathBuf,
    host_path: impl FnOnce(&str) -> Option<PathBuf>,
    readable: impl FnOnce(&Path) -> bool,
) -> Resolved {
    let Some((id, inside)) = document(&folder) else {
        return Resolved::Real(folder);
    };
    let real = host_path(id).map(|host| {
        if inside.as_os_str().is_empty() {
            host
        } else {
            host.join(inside)
        }
    });
    match real {
        Some(real) if readable(&real) => Resolved::Real(real),
        Some(real) => {
            tracing::warn!(folder = %folder.display(), real = %real.display(), "the sandbox can't read the folder");
            Resolved::Unwatched(folder)
        }
        None => {
            tracing::warn!(folder = %folder.display(), "the document portal has no path for the folder");
            Resolved::Unwatched(folder)
        }
    }
}

/// The document id in a document portal path, and the path under the
/// document itself: `/run/user/1000/doc/ab12/Music/Jazz` is document
/// `ab12`, which is the folder `Music`, and `Jazz` in it.
fn document(path: &Path) -> Option<(&str, PathBuf)> {
    let mut parts = path.components();
    let [
        Component::RootDir,
        run,
        user,
        _uid,
        doc,
        id,
        Component::Normal(_),
    ] = std::array::from_fn(|_| parts.next().unwrap_or(Component::CurDir))
    else {
        return None;
    };
    let named = |part: Component, name: &str| part.as_os_str() == name;
    if !(named(run, "run") && named(user, "user") && named(doc, "doc")) {
        return None;
    }
    let Component::Normal(id) = id else {
        return None;
    };
    Some((id.to_str()?, parts.collect()))
}

#[cfg(target_os = "linux")]
mod system {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::time::Duration;

    use dbus::blocking::Connection;

    /// The portal answers at once; this only bounds a hung session bus.
    const TIMEOUT: Duration = Duration::from_secs(2);

    /// From the Documents portal's `GetHostPaths`, which it has from
    /// version 5 (xdg-desktop-portal 1.17).
    pub fn host_path(id: &str) -> Option<PathBuf> {
        let connection = Connection::new_session()
            .inspect_err(|err| tracing::debug!(%err, "no session bus"))
            .ok()?;
        let proxy = connection.with_proxy(
            "org.freedesktop.portal.Documents",
            "/org/freedesktop/portal/documents",
            TIMEOUT,
        );
        let (paths,): (HashMap<String, Vec<u8>>,) = proxy
            .method_call(
                "org.freedesktop.portal.Documents",
                "GetHostPaths",
                (vec![id],),
            )
            .inspect_err(|err| tracing::debug!(%err, "the document portal gave no host path"))
            .ok()?;
        // A C string: the portal may end it with a NUL.
        let mut path = paths.get(id)?.clone();
        if path.last() == Some(&0) {
            path.pop();
        }
        (!path.is_empty()).then(|| OsString::from_vec(path).into())
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use std::path::PathBuf;

    pub fn host_path(_id: &str) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
#[path = "../tests/platform/document_portal_test.rs"]
mod tests;
