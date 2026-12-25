# Development

How to set up a machine, build Lune from `main`, and run it. Before changing code, read [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Prerequisites

| Need | Fedora 44 | macOS | Windows (x64) |
|---|---|---|---|
| Rust | `rustup` (the version in `rust-toolchain.toml` installs itself) | same | same (MSVC toolchain) |
| Other | `gcc gcc-c++ pkgconf-pkg-config git just alsa-lib-devel dbus-devel fontconfig-devel freetype-devel libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel` | `xcode-select --install`, `brew install just` | Visual Studio 2022 (or Build Tools) with "Desktop development with C++", Python 3.11+ |

The exact commands are below. A Fedora dev container with everything preinstalled lives in the separate [lune-dev](https://github.com/fritojay/lune-dev) repo.

## Machine setup

CI (`.github/workflows/ci.yml`) follows the same steps.

### Pinned versions

| Component | Version | Notes |
|---|---|---|
| Rust | stable | Set by `rust-toolchain.toml`. Minimum is `rust-version` in `Cargo.toml` (gpui-ce's). |
| gpui-ce | 0.3.0 | `gpui-ce`, `gpui_ce_platform`, and `gpui_ce_elements` are pinned with `=` in `crates/app/Cargo.toml`, as its 0.x releases change the API. |

### Fedora 44

```sh
sudo dnf install -y \
  gcc gcc-c++ pkgconf-pkg-config git just \
  alsa-lib-devel dbus-devel \
  fontconfig-devel freetype-devel libxcb-devel \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel

# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

- `alsa-lib-devel` is needed for cpal audio output. `dbus-devel` is needed for MPRIS (media keys and Now Playing) and Show in Folder.
- The font, X11, and Wayland headers are gpui's. It draws with Vulkan, so a running app also needs a Vulkan driver (Mesa's `mesa-vulkan-drivers`, installed with the desktop).

### macOS (Apple Silicon or Intel)

```sh
xcode-select --install          # compilers and the SDK
brew install just

# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### Windows (x64)

In PowerShell:

```powershell
# Visual Studio 2022 or its Build Tools, with the "Desktop development with C++" workload
winget install Rustlang.Rustup Python.Python.3.13 Casey.Just
```

- `just` runs recipes with bash, so run it from Git Bash, or call the `cargo` commands in the `justfile` directly. `just bundle-windows` itself runs PowerShell.
- A debug build opens a console window next to the app, for the log. A release build doesn't.

### Dev container (Fedora)

See [lune-dev](https://github.com/fritojay/lune-dev).

## Build from main

```sh
git clone <repo-url> lune
cd lune
git checkout main && git pull

just build   # debug build of the whole workspace
just test    # all tests
just lint    # fmt check + clippy -D warnings (must pass before committing)
```

Without `just`, use the commands in the `justfile` directly (for example `cargo build --workspace --all-targets`).

For a release build: `cargo build --release --workspace`. The app lands in `target/release/lune`.

## Run the desktop app

```sh
just run
# same as: cargo run -p lune-app --bin lune
```

In the dev container there is no display. To see the window there, run it on a virtual display (`sudo dnf install xorg-x11-server-Xvfb mesa-vulkan-drivers xwd ImageMagick`), drawn by Mesa's software Vulkan driver:

```sh
Xvfb :91 -screen 0 1280x800x24 &
mkdir -p -m 700 /tmp/xdg
DISPLAY=:91 XDG_RUNTIME_DIR=/tmp/xdg cargo run -p lune-app -- --db /tmp/test.db --config /tmp/test.toml
DISPLAY=:91 xwd -root -silent | magick xwd:- shot.png   # in another shell
```

There is no sound card in the container either, so playback waits for an output there ("No sound output could be opened").

`--db <path>` and `--config <path>` point the app at another library and settings file, so you can try a test library without touching your own. Its window layout and cover thumbnails are kept beside its database (`<path>.window.toml`, `<path>.thumbnails/`). The settings file is plain TOML (`library_folders = ["/path/to/music"]`) in the platform config directory (or the portable `data` folder, see [Windows `.zip`](#windows-zip)).

### Launching a second time

A second Lune on the same library asks the running one, over a local socket, to bring its window forward, and quits. If no answer arrives within a second (an older Lune, or a hung one), it quits anyway. Either way, its log file records that another Lune had the library open. Window focus is up to the platform, so check by hand after changing `crates/app/src/single_instance.rs`. On each platform, start Lune and then launch it again, once with its window behind another and once with it minimized. The window should come forward with focus, and only one Lune process should be left running:

- Fedora KDE (Wayland): from the app launcher, and from a terminal; also in the Flatpak.
- Windows: from the Start menu or Explorer.
- macOS: `Lune.app` from the Dock or Finder (macOS itself brings the running app forward), and the binary run directly.

## Benchmark the track pane

The app's tests include a headless benchmark of the track pane (`crates/app/src/tests/track_list_test.rs`): it loads a synthetic 100k-track library (`lune-test`), then draws 300 frames of steady scrolling, 100 jumps across the list, and 300 frames of the album grid. It lays out and shapes text with the platform's text system but doesn't draw on the GPU, and needs no display. It prints the frame times per phase (mean, median, 95th percentile, max) without failing on them; a debug build takes about 40 seconds, so `cargo test` skips it. To run it, or for times closer to the app's, in a release build:

```sh
cargo test -p lune-app the_track_pane -- --ignored --nocapture
cargo test -p lune-app --release the_track_pane -- --ignored --nocapture
```

## The library

Music files are only ever read. The app writes only its own database. Links inside a library folder aren't followed (a folder that is itself a link is), and files whose names aren't valid UTF-8 are skipped. In the app, **File → Errors → Files Not Added** lists what the scans left out (these, files whose tags couldn't be read, files in a codec Lune can't play, such as Opus or Speex in an `.ogg` file, and anything that couldn't be opened), each with the reason, and Preferences says how many there are.

In the dev container, the host's `~/Test-Music` is mounted read-only at `/music`, so add `/music` as a library folder there.

The database lives in the platform data directory (`~/.local/share/lune/` on Linux, `~/Library/Application Support/io.github.fritojay.Lune/` on macOS, `%APPDATA%\fritojay\Lune\data\` on Windows). On Windows, a folder named `data` beside the executable takes the place of all three platform folders (data, config, cache), as in the Windows zip. A debug build (`just run`, `cargo run`) uses its own folders instead, named `Lune Dev` (`~/.local/share/lunedev/`, `~/Library/Application Support/io.github.fritojay.Lune-Dev/`, `%APPDATA%\fritojay\Lune Dev\`), so it never touches the installed app's library and can run while that one is open. A release build from source (`cargo run --release`) uses the installed app's: give it `--db` and `--config` (see [Run the desktop app](#run-the-desktop-app)).

## Package the app

Packaging files live in `packaging/`. CI builds all four packages on a `v*` tag (and on a manual run of the Release workflow) and attaches them to a draft GitHub release.

### macOS `.app` and `.dmg`

```sh
just bundle-mac
open "dist/Lune.app"
```

This builds an Apple Silicon app for macOS 13 or later, ad-hoc signed, plus `dist/Lune-<version>.dmg`. An app built on your own Mac opens normally. A downloaded copy is quarantined because it isn't notarized: open it once, then allow it in System Settings > Privacy & Security > Open Anyway.

### Windows `.zip`

```powershell
just bundle-windows   # or: pwsh packaging/windows/build-zip.ps1
dist\Lune\lune.exe
```

This writes `dist\Lune\` (`lune.exe` with the MSVC runtime DLLs from Visual Studio's redistributable folder) and `dist\Lune-<version>-windows-x64.zip` of that folder. There is no installer: unzip it anywhere you can write to (not `Program Files`) and run `lune.exe`. It needs Windows 10 or later (x64). The install is self-contained: the zip has a `data` folder beside `lune.exe`, and the library database, settings, window state, cover cache, and log all go there, so nothing is written to the user profile and deleting the folder removes everything. To update, delete everything in the `Lune` folder except `data` (so no file of the old version is left behind), then unzip the new version where the old one was. The exe isn't signed, so the first launch of a downloaded copy shows SmartScreen's "Windows protected your PC": choose More info > Run anyway.

### Fedora Flatpak

```sh
sudo dnf install flatpak-builder   # once
just bundle-linux
flatpak install --user dist/Lune-<version>.flatpak
flatpak run io.github.fritojay.Lune
```

This writes `dist/Lune-<version>.flatpak`, a single file that installs on any Linux with Flatpak (the Freedesktop runtime is fetched from Flathub). The first build downloads the Freedesktop SDK, so it takes a while.

The Flatpak builds without network access from `packaging/linux/cargo-sources.json`. After any change to `Cargo.lock`, regenerate it with `just cargo-sources`, which runs flatpak-builder-tools' `flatpak-cargo-generator.py` at a pinned commit (it needs `curl`, `python3` 3.11 or later with `venv`, and network access; CI checks the file). The generator's Python packages are pinned by version and checksum in `packaging/linux/cargo-sources-requirements.txt`, as pure-Python wheels, so every machine installs the same files: to change a version, edit it there, then run `packaging/linux/cargo-sources-hashes.py` to rewrite the checksums. Its database and settings are under `~/.var/app/io.github.fritojay.Lune/`, separate from a non-Flatpak install. It is built with the Rust SDK extension's compiler, not the one `rust-toolchain.toml` pins; the build log prints its version.

The sandbox can read your Music folder and drives (`/run/media`, `/media`, `/mnt`) but not write them, and sees nothing else. The folder picker is the system's, through the portal, and lets you pick any folder; for one the sandbox can only read, it hands back a document portal path (`/run/user/<uid>/doc/...`), which reports no changes. Add Folder turns that into the folder's real path when the sandbox can read it (`crates/ui/src/platform/document_portal.rs`). A folder elsewhere is still added and scanned, but changes to it show only at the next scan, and the app says so. To have them show as they happen, grant that folder once, read-only, restart the app, and add it again:

```sh
flatpak override --user --filesystem=/data/music:ro io.github.fritojay.Lune
```

A symlink in `~/Music` doesn't help: its target is still outside the sandbox.

### Linux AppImage

Only CI builds this one: the Release workflow makes `Lune-<version>-x86_64.AppImage`, a single file that runs without installing. To try one without tagging, run the workflow by hand and download its `appimage` artifact. Make the file executable (`chmod +x`), then run it. It needs a desktop with a Vulkan driver and glibc 2.39 or newer, that of the Ubuntu 24.04 it is built on (Debian 13 is new enough; Debian 12 isn't, and can use the Flatpak). If FUSE isn't available, run it with `--appimage-extract-and-run`.

It isn't sandboxed: it reads any folder you can, and its library and settings are in the usual folders (see [The library](#the-library)), shared with a release build from source but not with the Flatpak. It doesn't add itself to the app launcher; a tool such as Gear Lever does that. There is no automatic update: download the new file and delete the old one.

`packaging/linux/build-appimage.sh` puts the binary, the few libraries a desktop may not have (`BUNDLED_LIBS`), and their licenses in a squashfs image behind the [AppImage runtime](https://github.com/AppImage/type2-runtime), which it downloads at a pinned version and checksum.

### Third-party notices

Every package ships `packaging/THIRD-PARTY-NOTICES.txt`: in `Lune.app/Contents/Resources/`, beside `lune.exe`, in the Flatpak's `/app/share/licenses/io.github.fritojay.Lune/`, and in the AppImage's `usr/share/licenses/io.github.fritojay.Lune/`. It lists the crates compiled into the app with their licenses. After any change to `Cargo.lock`, regenerate it with `just notices` (`packaging/third-party/notices.sh`, which needs network access; CI checks the file). It runs `cargo-about` at the version the script pins: install it with `cargo install --locked --features cli cargo-about --version <that version>`. The text around the license list is `packaging/third-party/notices.hbs`.

### Releasing

The version is in `Cargo.toml` (`workspace.package`). `just bump-version <version>` (`packaging/bump-version.py`) sets it there and in `Cargo.lock`, adds a matching `<release>` dated today at the top of `packaging/linux/io.github.fritojay.Lune.metainfo.xml`, commits those files as `release: <version>`, and tags the commit `v<version>`. It doesn't push. `packaging/check-version.py` checks they agree (CI runs it, and the Release workflow also checks the tag).

A pre-release is `MAJOR.MINOR.PATCH-rc.N` (or `-alpha.N`, `-beta.N`; lowercase, with a dot, so `rc.10` comes after `rc.2`): `just bump-version 2.0.0-rc.1`, which tags `v2.0.0-rc.1`. Its GitHub release is marked as a pre-release, so it's never shown as Latest. The macOS app shows it as `2.0.0`, since macOS only takes numbers there. Each pre-release gets its own `<release>` in the AppStream metadata, and releasing the final `2.0.0` replaces them with one entry, because AppStream would rank `2.0.0-rc.1` above `2.0.0`.

Pushing a `v*` tag makes a draft GitHub release. Its notes are the `feat`, `fix`, and `perf` commits since the previous tag (for a final release, the previous final release's: `v2.0.0` lists everything since `v1.2.10`, across its pre-releases), as `packaging/release-notes.py` lists them (short SHA and subject, which GitHub links), whether the tag is annotated or not; its message isn't used. To change them, edit the draft before publishing it. `just release-notes` previews the list before tagging, and `just release-notes v<version>` lists an existing tag's.

The app icon is a placeholder: `packaging/icon/lune.svg`. After changing it, re-render the PNG the macOS build and the About dialog use: `rsvg-convert -w 1024 -h 1024 packaging/icon/lune.svg -o packaging/icon/lune-1024.png`, then the Windows icon from it, `packaging/windows/lune.ico` (16 to 256 px; for example with ImageMagick, `magick packaging/icon/lune-1024.png -define icon:auto-resize=256,128,64,48,32,24,16 packaging/windows/lune.ico`).

## Logging

The app uses `tracing`. Set `RUST_LOG`, for example `RUST_LOG=debug` or `RUST_LOG=lune_engine=trace`. It logs warnings, errors, and panics unless `RUST_LOG` says otherwise: to its console if it has one (a Windows release build doesn't), and always to `lune.log` in its data folder (`~/.local/share/lune/` on Linux, `data\lune.log` in the Windows zip), emptied at each launch. **File → Errors → Log…** shows the file's path and the last 100 lines this run has logged, which can be selected or copied. If that file can't be written (another running Lune has it, or the folder is read-only), the app logs to `lune.log` in its cache folder (`~/.cache/lune/` on Linux, `data\cache\lune.log` in the Windows zip). On Windows, if neither can be written (the zip was unzipped into a read-only folder), it logs to `lune.log` in the user's temp folder. Elsewhere it then logs to no file, since the temp folder may be shared with other users.

## Running a subset of tests

```sh
cargo test -p lune-core
cargo test -p lune-engine
cargo test -p lune-engine a_queue_edit   # one test by name
```

Tests generate their own audio fixtures. No media files or ffmpeg are needed.
