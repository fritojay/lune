//! Media keys and the OS "Now Playing" display (MPRIS on Linux, Now Playing
//! on macOS, the system media transport controls on Windows), behind
//! [`MediaControls`] so the player doesn't depend on the platform library.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lune_core::Repeat;
use souvlaki::{
    MediaControlEvent, MediaControls as _, MediaMetadata, MediaPlayback, MediaPosition,
    OsMediaControls, SeekDirection,
};

type Permissions = <OsMediaControls as souvlaki::MediaControls>::Permissions;
type Cover = <OsMediaControls as souvlaki::MediaControls>::Cover;

/// The Flatpak's ID, which may own only this D-Bus name, and the name of the
/// .desktop file.
#[cfg(target_os = "linux")]
const APP_ID: &str = "io.github.fritojay.Lune";

/// How far a "seek" without an amount (a media key) moves.
const SEEK_STEP: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    /// To an absolute position.
    Seek(Duration),
    /// Relative, in seconds; negative is backward.
    SeekBy(f64),
    SetVolume(f64),
    SetShuffle(bool),
    SetRepeat(Repeat),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<Duration>,
    pub cover: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Playback {
    Stopped,
    Paused(Duration),
    Playing(Duration),
}

pub trait MediaControls {
    fn set_now_playing(&mut self, now: &NowPlaying);
    fn set_playback(&mut self, playback: Playback);
    fn set_volume(&mut self, volume: f64);
    fn set_shuffle(&mut self, on: bool);
    fn set_repeat(&mut self, repeat: Repeat);
}

/// The OS media controls, or `None` where they can't be set up (e.g. no
/// D-Bus session). `on_command` is called from a platform thread.
pub fn system(
    on_command: impl Fn(MediaCommand) + Send + 'static,
) -> Option<Box<dyn MediaControls>> {
    #[cfg(windows)]
    let window = match hidden_window::HiddenWindow::new() {
        Ok(window) => window,
        Err(err) => {
            tracing::warn!(%err, "no media key or Now Playing support");
            return None;
        }
    };
    #[cfg(target_os = "linux")]
    let config = souvlaki::platform::mpris::MprisConfig {
        dbus_name: APP_ID.to_owned(),
        identity: "Lune".to_owned(),
        desktop_entry: APP_ID.to_owned(),
    };
    #[cfg(target_os = "macos")]
    let config = ();
    #[cfg(windows)]
    let config = souvlaki::platform::windows::WindowsConfig {
        hwnd: window.hwnd(),
    };
    let mut controls = match OsMediaControls::new(config) {
        Ok(controls) => controls,
        Err(err) => {
            tracing::warn!(?err, "no media key or Now Playing support");
            return None;
        }
    };
    // Attaching turns every control off, so the permissions come after it.
    let attached = controls
        .attach(move |event| {
            if let Some(command) = command_for(event) {
                on_command(command);
            }
        })
        .and_then(|()| controls.set_permissions(permissions()));
    if let Err(err) = attached {
        tracing::warn!(?err, "no media key or Now Playing support");
        return None;
    }
    Some(Box::new(Souvlaki {
        controls,
        #[cfg(windows)]
        _window: window,
    }))
}

/// The controls the OS offers: those [`command_for`] has a command for.
#[cfg(target_os = "linux")]
fn permissions() -> Permissions {
    Permissions {
        can_go_next: true,
        can_go_previous: true,
        can_play: true,
        can_pause: true,
        can_seek: true,
        can_control: true,
        ..Permissions::none()
    }
}

#[cfg(target_os = "macos")]
fn permissions() -> Permissions {
    Permissions {
        toggle_play_pause: true,
        play: true,
        pause: true,
        stop: true,
        previous_track: true,
        next_track: true,
        change_repeat_mode: true,
        change_shuffle_mode: true,
        change_playback_rate: false,
        seek_backward: false,
        seek_forward: false,
        // Now Playing shows these in place of previous and next.
        skip_backward: false,
        skip_forward: false,
        change_playback_position: true,
    }
}

#[cfg(windows)]
fn permissions() -> Permissions {
    Permissions {
        is_enabled: true,
        is_play_enabled: true,
        is_pause_enabled: true,
        is_stop_enabled: true,
        is_next_enabled: true,
        is_previous_enabled: true,
        is_fast_forward_enabled: true,
        is_rewind_enabled: true,
        ..Permissions::none()
    }
}

/// What the player does for a platform event; `None` for events it ignores.
pub fn command_for(event: MediaControlEvent) -> Option<MediaCommand> {
    let signed = |direction, amount: Duration| match direction {
        SeekDirection::Forward => amount.as_secs_f64(),
        SeekDirection::Backward => -amount.as_secs_f64(),
    };
    Some(match event {
        MediaControlEvent::Play => MediaCommand::Play,
        MediaControlEvent::Pause => MediaCommand::Pause,
        MediaControlEvent::Toggle => MediaCommand::Toggle,
        MediaControlEvent::Next => MediaCommand::Next,
        MediaControlEvent::Previous => MediaCommand::Previous,
        MediaControlEvent::Stop => MediaCommand::Stop,
        MediaControlEvent::Seek(direction) => MediaCommand::SeekBy(signed(direction, SEEK_STEP)),
        MediaControlEvent::FastForward => {
            MediaCommand::SeekBy(signed(SeekDirection::Forward, SEEK_STEP))
        }
        MediaControlEvent::Rewind => {
            MediaCommand::SeekBy(signed(SeekDirection::Backward, SEEK_STEP))
        }
        MediaControlEvent::SeekBy(direction, amount) => {
            MediaCommand::SeekBy(signed(direction, amount))
        }
        MediaControlEvent::SetPosition(MediaPosition(position)) => MediaCommand::Seek(position),
        MediaControlEvent::SetVolume(volume) if volume.is_finite() => {
            MediaCommand::SetVolume(volume.clamp(0.0, 1.0))
        }
        MediaControlEvent::SetShuffle(on) => MediaCommand::SetShuffle(on),
        MediaControlEvent::SetRepeat(repeat) => MediaCommand::SetRepeat(match repeat {
            souvlaki::Repeat::None => Repeat::Off,
            souvlaki::Repeat::Playlist => Repeat::All,
            souvlaki::Repeat::Track => Repeat::One,
        }),
        MediaControlEvent::SetVolume(_)
        | MediaControlEvent::SetRate(_)
        | MediaControlEvent::SetFullscreen(_)
        | MediaControlEvent::OpenUri(_)
        | MediaControlEvent::Raise
        | MediaControlEvent::Quit
        | MediaControlEvent::ChannelUp
        | MediaControlEvent::ChannelDown => return None,
    })
}

struct Souvlaki {
    controls: OsMediaControls,
    /// Declared after `controls` so it is destroyed after them.
    #[cfg(windows)]
    _window: hidden_window::HiddenWindow,
}

impl MediaControls for Souvlaki {
    fn set_now_playing(&mut self, now: &NowPlaying) {
        let metadata = MediaMetadata {
            title: Some(now.title.clone()),
            album_title: Some(now.album.clone()),
            // MPRIS reads only the list, macOS and Windows only the string.
            artist: Some(now.artist.clone()),
            artists: Some(vec![now.artist.clone()]),
            duration: now.duration,
            ..MediaMetadata::default()
        };
        if let Err(err) = self.controls.set_metadata(metadata) {
            tracing::debug!(?err, "could not update Now Playing");
        }
        if let Err(err) = self.controls.set_cover(now.cover.as_deref().map(cover)) {
            tracing::debug!(?err, "could not update the Now Playing cover");
        }
    }

    fn set_playback(&mut self, playback: Playback) {
        let playback = match playback {
            Playback::Stopped => MediaPlayback::Stopped,
            Playback::Paused(at) => MediaPlayback::Paused {
                progress: Some(MediaPosition(at)),
            },
            Playback::Playing(at) => MediaPlayback::Playing {
                progress: Some(MediaPosition(at)),
            },
        };
        if let Err(err) = self.controls.set_playback(playback) {
            tracing::debug!(?err, "could not update the playback state");
        }
    }

    fn set_volume(&mut self, _volume: f64) {
        // Only MPRIS has a volume to report back.
        #[cfg(target_os = "linux")]
        if let Err(err) = self.controls.set_volume(_volume) {
            tracing::debug!(?err, "could not update the volume");
        }
    }

    fn set_shuffle(&mut self, on: bool) {
        if let Err(err) = self.controls.set_shuffle(on) {
            tracing::debug!(?err, "could not update shuffle");
        }
    }

    fn set_repeat(&mut self, repeat: Repeat) {
        let repeat = match repeat {
            Repeat::Off => souvlaki::Repeat::None,
            Repeat::All => souvlaki::Repeat::Playlist,
            Repeat::One => souvlaki::Repeat::Track,
        };
        if let Err(err) = self.controls.set_repeat(repeat) {
            tracing::debug!(?err, "could not update repeat");
        }
    }
}

#[cfg(target_os = "linux")]
fn cover(path: &Path) -> Cover {
    use std::os::unix::ffi::OsStrExt;
    Cover::Url(crate::services::uri::file_uri(path.as_os_str().as_bytes()))
}

#[cfg(not(target_os = "linux"))]
fn cover(path: &Path) -> Cover {
    Cover::LocalFile(path.to_owned())
}

/// Windows' media controls belong to a window. This one is never shown, so
/// they don't depend on the app's window, which opens after the player.
#[cfg(windows)]
mod hidden_window {
    #![expect(unsafe_code, reason = "creating and destroying a Win32 window")]

    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::core::w;

    pub struct HiddenWindow(HWND);

    impl HiddenWindow {
        /// Must be called on the UI (main) thread, whose event loop pumps
        /// the window's messages.
        pub fn new() -> windows::core::Result<Self> {
            // SAFETY: plain FFI with valid arguments; the built-in STATIC class
            // needs no registration, and the handle is owned by the result.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("Lune"),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
            }?;
            Ok(Self(hwnd))
        }

        pub fn hwnd(&self) -> *mut std::ffi::c_void {
            self.0.0
        }
    }

    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateWindowExW on this thread and
            // is destroyed only here.
            if let Err(err) = unsafe { DestroyWindow(self.0) } {
                tracing::debug!(%err, "could not destroy the media controls window");
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/platform/media_controls_test.rs"]
mod tests;
