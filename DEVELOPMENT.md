# Development

How to set up a machine, build Lune from `main`, and run it. Before changing code, read [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Prerequisites

| Need | Fedora 44 | macOS | Windows (x64) |
|---|---|---|---|
| Rust | `rustup` (the version in `rust-toolchain.toml` installs itself) | same | same (MSVC toolchain) |
| Qt 6.11 | `qt6-qtbase-devel qt6-qtbase-private-devel qt6-qtdeclarative-devel qt6-qtsvg-devel` | `aqt install-qt mac desktop 6.11.2 clang_64 -O ~/Qt` | `aqt install-qt windows desktop 6.10.3 win64_msvc2022_64 -O C:\Qt` |
| `QMAKE` env var | `/usr/bin/qmake6` | `$HOME/Qt/6.11.2/macos/bin/qmake` | `C:\Qt\6.10.3\msvc2022_64\bin\qmake.exe` |
| Other | `gcc gcc-c++ lld pkgconf-pkg-config git just alsa-lib-devel dbus-devel` | `xcode-select --install`, `brew install just aqtinstall` | Visual Studio 2022 (or Build Tools) with "Desktop development with C++", Python 3.11+, `pip install aqtinstall==3.3.0` |

Do not use Homebrew's `qt` on macOS. The exact commands are below. A Fedora dev container with everything preinstalled lives in the separate [lune-dev](https://github.com/fritojay/lune-dev) repo.

Check that Qt is found:

```sh
"$QMAKE" -query QT_VERSION   # must print 6.11.x
```

## Machine setup

CI (`.github/workflows/ci.yml`) follows the same steps.

### Pinned versions

| Component | Version | Notes |
|---|---|---|
| Qt | **6.11.2** (Windows: **6.10.3**) | The **minor** version (6.11) must match on Linux and macOS. Windows stays on 6.10 because aqtinstall 3.3.0 can't find Qt 6.11+ for Windows (Qt changed its download layout; the fix is merged upstream but not yet released). CI checks the exact version. |
| Rust | stable | Set by `rust-toolchain.toml`. Minimum is `rust-version` in `Cargo.toml`. |
| CXX-Qt | 0.10.0 | `cxx-qt`, `cxx-qt-lib`, `cxx-qt-build` are pinned with `=` in the root `Cargo.toml`. |
| Qt Bridge | 0.4.1 | `qtbridge` is pinned with `=`. It builds on CXX-Qt 0.10, needs Qt 6.10 or newer with the private QML headers (see [Fedora Flatpak](#fedora-flatpak) for what that means for the Flatpak), and links Qt's QuickTest module. |
| aqtinstall (macOS, Windows) | 3.3.0 | Installs the official Qt binaries. |

Why not Homebrew's `qt` on macOS: Homebrew ships only the newest Qt (6.12 at the time of writing), has no `qt@6.11`, and `brew upgrade` can change it without warning. Fedora 44 ships 6.11. Using aqtinstall on macOS lets us pin the same version on both platforms.

### How CXX-Qt finds Qt

CXX-Qt's build script runs `qmake -query` to find Qt's headers and libraries. It uses the **`QMAKE` environment variable** if it is set, and otherwise the first `qmake` on `PATH`. Always set `QMAKE` explicitly so the wrong Qt never gets picked up:

```sh
"$QMAKE" -query QT_VERSION   # must print 6.11.x
```

If you change `QMAKE`, run `cargo clean -p lune-app` so the build script runs again.

### Fedora 44

```sh
sudo dnf install -y \
  gcc gcc-c++ lld pkgconf-pkg-config git just \
  qt6-qtbase-devel qt6-qtbase-private-devel qt6-qtdeclarative-devel qt6-qtsvg-devel \
  alsa-lib-devel dbus-devel

# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Point CXX-Qt at the system Qt (add to ~/.bashrc)
export QMAKE=/usr/bin/qmake6
"$QMAKE" -query QT_VERSION   # expect 6.11.x
```

- `qmake6` must resolve to `/usr/bin/qmake6` from `qt6-qtbase-devel`. Do not use a Qt installed by other means.
- `lld` is used by CXX-Qt to link Qt's static initializers reliably. Without it, the build prints "Neither mold, lld, nor gold linkers were found".
- `alsa-lib-devel` is needed for cpal audio output. `dbus-devel` is needed for MPRIS (media keys and Now Playing).

### macOS (Apple Silicon or Intel)

```sh
xcode-select --install          # compilers and the SDK
brew install just aqtinstall    # do NOT install Homebrew's `qt` (or keep it off PATH)

# Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Qt 6.11.2, official binaries (universal arm64 + x86_64)
aqt install-qt mac desktop 6.11.2 clang_64 -O ~/Qt

# Point CXX-Qt at it (add to ~/.zshrc)
export QMAKE="$HOME/Qt/6.11.2/macos/bin/qmake"
"$QMAKE" -query QT_VERSION      # expect 6.11.2
```

- The base install includes `qtbase`, `qtdeclarative` (QML/Quick), `qtsvg`, and `qttools` (including `macdeployqt`, used by `just bundle-mac`).
- If Homebrew's `qt` is also installed, `QMAKE` must still point at `~/Qt/6.11.2/macos/bin/qmake`.
- The binary gets an rpath to `~/Qt/6.11.2/macos/lib`, so `just run` works without `DYLD_FRAMEWORK_PATH`.

### Windows (x64)

In PowerShell:

```powershell
# Visual Studio 2022 or its Build Tools, with the "Desktop development with C++" workload
winget install Rustlang.Rustup Python.Python.3.13 Casey.Just
pip install aqtinstall==3.3.0

# Qt 6.10.3, official MSVC binaries (not 6.11: see Pinned versions)
aqt install-qt windows desktop 6.10.3 win64_msvc2022_64 -O C:\Qt

# Point CXX-Qt at it, and put Qt's DLLs on PATH for `just run` (set both permanently in System Properties)
$env:QMAKE = 'C:\Qt\6.10.3\msvc2022_64\bin\qmake.exe'
$env:PATH = "C:\Qt\6.10.3\msvc2022_64\bin;$env:PATH"
& $env:QMAKE -query QT_VERSION   # expect 6.10.3
```

- The base install includes `windeployqt`, used by `just bundle-windows`.
- `just` runs recipes with bash, so run it from Git Bash, or call the `cargo` commands in the `justfile` directly. `just bundle-windows` itself runs PowerShell.
- A debug build opens a console window next to the app, for the log. A release build doesn't.

### Dev container (Fedora)

See [lune-dev](https://github.com/fritojay/lune-dev).

### QML language server (optional)

`crates/app/.qmlls.ini` tells `qmlls` where CXX-Qt puts the generated QML modules. It depends on your machine's target directory, so it isn't committed (it's in `.gitignore`). Create it if you want QML completion in your editor:

```ini
[General]
buildDir="<your cargo target dir>/cxxqt/qml_modules"
no-cmake-calls=true
```

In the dev container, the target dir is `/home/dev/target`.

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

For a release build: `cargo build --release --workspace`. Binaries land in `target/release/` (`lune-cli`, `lune`).

## Run the desktop app

```sh
just run
# same as: cargo run -p lune-app --bin lune
```

In the dev container there is no display, so `QT_QPA_PLATFORM=offscreen` is set and no window appears. A clean exit means the QML loaded. Run on a host to see the window. There is no sound card in the container either, so playback is disabled there ("No audio output").

`--db <path>` and `--config <path>` point the app at another library and settings file, so you can try a test library without touching your own. Its window layout and cover thumbnails are kept beside its database (`<path>.window.toml`, `<path>.thumbnails/`). The settings file is plain TOML (`library_folders = ["/path/to/music"]`) in the platform config directory (or the portable `data` folder, see [Windows `.zip`](#windows-zip)).

When stderr is not a terminal, Qt on Fedora sends its messages (including QML errors) to journald. Set `QT_FORCE_STDERR_LOGGING=1` to see them.

### Launching a second time

A second Lune on the same library asks the running one, over a local socket, to bring its window forward, and quits. If no answer arrives within a second (an older Lune, or a hung one), it quits anyway. Either way, its log file records that another Lune had the library open. Window focus is up to the platform, so check by hand after changing `platform/single_instance.*` or its bridge, `qml/single_instance.rs`. On each platform, start Lune and then launch it again, once with its window behind another and once with it minimized. The window should come forward with focus, and only one Lune process should be left running:

- Fedora KDE (Wayland): from the app launcher, and from a terminal; also in the Flatpak.
- Windows: from the Start menu or Explorer.
- macOS: `Lune.app` from the Dock or Finder (macOS itself brings the running app forward), and the binary run directly.

### The gpui-ce app (in evaluation)

`crates/gpui` is a second front end, on [gpui-ce](https://github.com/gpui-ce/gpui-ce), over the same `lune-ui` crate as the Qt app. It has the Qt app's window and dialogs: the menu bar (native on macOS, drawn in the window elsewhere), the panes, the album list and grid, the queue, the now-playing bar, right-click menus, playlists with drag-to-reorder, the keyboard shortcuts, and the Preferences, Properties, Errors, Keyboard Shortcuts, and About dialogs. What it still lacks is tracked in the `lune-8c1` bead. It is its own Cargo workspace with its own `Cargo.lock`, so its crates stay out of the release build, the Flatpak sources, and the third-party notices, and `just`, CI, and the packages don't build it. It needs Rust 1.95 or later, and on Linux the X11 and Wayland headers (on Fedora, `libxkbcommon-x11-devel`, `libxkbcommon-devel`, and `wayland-devel`). It takes the same `--db` and `--config` options:

```sh
cd crates/gpui
cargo run -- --db /tmp/test.db --config /tmp/test.toml
```

To see its window in the dev container, run it on a virtual display (`sudo dnf install xorg-x11-server-Xvfb xwd ImageMagick`), with Mesa's software Vulkan driver:

```sh
Xvfb :91 -screen 0 1280x800x24 &
mkdir -p -m 700 /tmp/xdg
DISPLAY=:91 XDG_RUNTIME_DIR=/tmp/xdg VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.$(uname -m).json cargo run
DISPLAY=:91 xwd -root -silent | magick xwd:- shot.png   # in another shell
```

Its tests include a headless benchmark of the track pane (`src/tests/track_list_test.rs`): it loads a synthetic 100k-track library (`lune-test`), then draws 300 frames of steady scrolling, 100 jumps across the list, and 300 frames of the album grid. It lays out and shapes text with the platform's text system but doesn't draw on the GPU, and needs no display. It prints the frame times per phase (mean, median, 95th percentile, max) without failing on them; a debug build takes about 40 seconds, so `cargo test` skips it. To run it, or for times closer to the app's, in a release build:

```sh
cd crates/gpui
cargo test the_track_pane -- --ignored --nocapture
cargo test --release the_track_pane -- --ignored --nocapture
```

## Benchmark the track list

Generate a fake 100k-track library (no media files; the DB must be new or empty, and not open in the app), then run the app's bench mode against it on a real display:

```sh
cargo run --release -p lune-cli --features synthetic -- gen-library /tmp/lune-bench.db --tracks 100000
cargo run --release -p lune-app --bin lune -- --db /tmp/lune-bench.db --bench
```

`--bench` scrolls the list for about 20 seconds (steady scrolling, fast flicks, then jumps like dragging the scroll bar), then the album grid for 5, prints the time to the first frame and to the filled list, frame-time statistics per phase, and memory, then quits. Don't touch the window while it runs. A "dropped" frame is one longer than 1.5 refresh intervals.

## The library

Music files are only ever read. The app writes only its own database. Links inside a library folder aren't followed (a folder that is itself a link is), and files whose names aren't valid UTF-8 are skipped. In the app, **File → Errors → Files Not Added** lists what the scans left out (these, files whose tags couldn't be read, files in a codec Lune can't play, such as Opus or Speex in an `.ogg` file, and anything that couldn't be opened), each with the reason, and Preferences says how many there are.

In the dev container, the host's `~/Test-Music` is mounted read-only at `/music`, so add `/music` as a library folder there.

The database lives in the platform data directory (`~/.local/share/lune/` on Linux, `~/Library/Application Support/io.github.fritojay.Lune/` on macOS, `%APPDATA%\fritojay\Lune\data\` on Windows). On Windows, a folder named `data` beside the executable takes the place of all three platform folders (data, config, cache), as in the Windows zip. A debug build (`just run`, `cargo run`) uses its own folders instead, named `Lune Dev` (`~/.local/share/lunedev/`, `~/Library/Application Support/io.github.fritojay.Lune-Dev/`, `%APPDATA%\fritojay\Lune Dev\`), so it never touches the installed app's library and can run while that one is open. A release build from source (`cargo run --release`) uses the installed app's: give it `--db` and `--config` (see [Run the desktop app](#run-the-desktop-app)).

## Package the app

Packaging files live in `packaging/`. CI builds all three packages on a `v*` tag (and on a manual run of the Release workflow) and attaches them to a draft GitHub release.

### macOS `.app` and `.dmg`

```sh
just bundle-mac
open "dist/Lune.app"
```

This builds an Apple Silicon app with Qt bundled by `macdeployqt`, ad-hoc signed, plus `dist/Lune-<version>.dmg`. `QMAKE` must point at Qt 6.11 (see [Machine setup](#machine-setup)). An app built on your own Mac opens normally. A downloaded copy is quarantined because it isn't notarized: open it once, then allow it in System Settings > Privacy & Security > Open Anyway.

### Windows `.zip`

```powershell
just bundle-windows   # or: pwsh packaging/windows/build-zip.ps1
dist\Lune\lune.exe
```

This writes `dist\Lune\` (`lune.exe` with the Qt DLLs, plugins, and QML modules from `windeployqt`, and the MSVC runtime DLLs from Visual Studio's redistributable folder) and `dist\Lune-<version>-windows-x64.zip` of that folder. There is no installer: unzip it anywhere you can write to (not `Program Files`) and run `lune.exe`. It needs Windows 10 or later (x64). The install is self-contained: the zip has a `data` folder beside `lune.exe`, and the library database, settings, window state, cover cache, and log all go there, so nothing is written to the user profile and deleting the folder removes everything. To update, delete everything in the `Lune` folder except `data` (so no DLL or plugin of the old version is left behind), then unzip the new version where the old one was. The exe isn't signed, so the first launch of a downloaded copy shows SmartScreen's "Windows protected your PC": choose More info > Run anyway.

### Fedora Flatpak

```sh
sudo dnf install flatpak-builder   # once
just bundle-linux
flatpak install --user dist/Lune-<version>.flatpak
flatpak run io.github.fritojay.Lune
```

This writes `dist/Lune-<version>.flatpak`, a single file that installs on any Linux with Flatpak (the KDE runtime is fetched from Flathub). The first build downloads the KDE SDK, so it takes a while.

The Flatpak is the only package that doesn't ship its own Qt: it uses the KDE runtime's, which Flathub updates to new Qt 6.11.x releases without a rebuild of Lune. Qt Bridge uses Qt's private headers (`QQmlData`, `QDynamicMetaObjectData`, `QMetaObjectBuilder`), which Qt may change even in a patch release. From 6.5 to 6.12 none of those changes broke what Qt Bridge uses, so this is unlikely, but nothing guarantees it. So when the runtime picks up a new Qt release, build the Flatpak against it (`just bundle-linux`, or run the Release workflow) and check that it starts and plays; if it doesn't, release a rebuild. Changing `runtime-version` to a new minor version always changes these headers: update `qtbridge` to a version that supports that Qt at the same time.

The Flatpak builds without network access from `packaging/linux/cargo-sources.json`. After any change to `Cargo.lock`, regenerate it with `just cargo-sources`, which runs flatpak-builder-tools' `flatpak-cargo-generator.py` at a pinned commit (it needs `curl`, `python3` 3.11 or later with `venv`, and network access; CI checks the file). The generator's Python packages are pinned by version and checksum in `packaging/linux/cargo-sources-requirements.txt`, as pure-Python wheels, so every machine installs the same files: to change a version, edit it there, then run `packaging/linux/cargo-sources-hashes.py` to rewrite the checksums. Its database and settings are under `~/.var/app/io.github.fritojay.Lune/`, separate from a non-Flatpak install. It is built with the Rust SDK extension's compiler, not the one `rust-toolchain.toml` pins; the build log prints its version.

The sandbox can read your Music folder and drives (`/run/media`, `/media`, `/mnt`) but not write them, and sees nothing else. The folder picker is Qt's own (not the system one) and shows only those places. To add music stored elsewhere, grant that folder once, read-only, then restart the app:

```sh
flatpak override --user --filesystem=/data/music:ro io.github.fritojay.Lune
```

A symlink in `~/Music` doesn't help: its target is still outside the sandbox.

### Third-party notices

Every package ships `packaging/THIRD-PARTY-NOTICES.txt`: in `Lune.app/Contents/Resources/`, beside `lune.exe`, and in the Flatpak's `/app/share/licenses/io.github.fritojay.Lune/`. It lists the crates compiled into the app with their licenses, says where to get Qt's and Qt Bridge's source and how to relink with a modified Qt Bridge (the LGPL-3.0 asks for this), and ends with the GPL-3.0 text the LGPL-3.0 builds on. After any change to `Cargo.lock`, regenerate it with `just notices` (`packaging/third-party/notices.sh`, which needs network access; CI checks the file). It runs `cargo-about` at the version the script pins: install it with `cargo install --locked --features cli cargo-about --version <that version>`. The text around the license list is `packaging/third-party/notices.hbs`.

### Releasing

The version is in `Cargo.toml` (`workspace.package`). `just bump-version <version>` (`packaging/bump-version.py`) sets it there and in `Cargo.lock`, and adds a matching `<release>` dated today at the top of `packaging/linux/io.github.fritojay.Lune.metainfo.xml`; then commit and tag `v<version>`. `packaging/check-version.py` checks they agree (CI runs it, and the Release workflow also checks the tag).

A pre-release is `MAJOR.MINOR.PATCH-rc.N` (or `-alpha.N`, `-beta.N`; lowercase, with a dot, so `rc.10` comes after `rc.2`): `just bump-version 2.0.0-rc.1`, then tag `v2.0.0-rc.1`. Its GitHub release is marked as a pre-release, so it's never shown as Latest. The macOS app shows it as `2.0.0`, since macOS only takes numbers there. Each pre-release gets its own `<release>` in the AppStream metadata, and releasing the final `2.0.0` replaces them with one entry, because AppStream would rank `2.0.0-rc.1` above `2.0.0`.

Pushing a `v*` tag makes a draft GitHub release. Its notes are the `feat`, `fix`, and `perf` commits since the previous tag (for a final release, the previous final release's: `v2.0.0` lists everything since `v1.2.10`, across its pre-releases), as `packaging/release-notes.py` lists them (short SHA and subject, which GitHub links), whether the tag is annotated or not; its message isn't used. To change them, edit the draft before publishing it. `just release-notes` previews the list before tagging, and `just release-notes v<version>` lists an existing tag's.

The app icon is a placeholder: `packaging/icon/lune.svg`. After changing it, re-render the PNG the macOS build and the About dialog use: `rsvg-convert -w 1024 -h 1024 packaging/icon/lune.svg -o packaging/icon/lune-1024.png`, then the Windows icon from it, `packaging/windows/lune.ico` (16 to 256 px; for example with ImageMagick, `magick packaging/icon/lune-1024.png -define icon:auto-resize=256,128,64,48,32,24,16 packaging/windows/lune.ico`).

## Logging

Both binaries use `tracing`. Set `RUST_LOG`, for example `RUST_LOG=debug` or `RUST_LOG=lune_engine=trace`. `lune-cli` defaults to `warn` and logs to stderr. The app logs warnings, errors, and panics unless `RUST_LOG` says otherwise, and Qt's own messages the same way, under the `qt` target with their Qt category (`RUST_LOG=qt=debug` shows Qt's debug messages and QML's `console.log`): to its console if it has one (a Windows release build doesn't), and always to `lune.log` in its data folder (`~/.local/share/lune/` on Linux, `data\lune.log` in the Windows zip), emptied at each launch. **File → Errors → Log…** shows the file's path and the last 100 lines this run has logged, which can be selected or copied. If that file can't be written (another running Lune has it, or the folder is read-only), the app logs to `lune.log` in its cache folder (`~/.cache/lune/` on Linux, `data\cache\lune.log` in the Windows zip). On Windows, if neither can be written (the zip was unzipped into a read-only folder), it logs to `lune.log` in the user's temp folder. Elsewhere it then logs to no file, since the temp folder may be shared with other users.

## Running a subset of tests

```sh
cargo test -p lune-core
cargo test -p lune-engine
cargo test -p lune-engine a_queue_edit   # one test by name
```

Tests generate their own audio fixtures. No media files or ffmpeg are needed.

## Troubleshooting

- **Wrong Qt version linked**: check `"$QMAKE" -query QT_VERSION`, then `cargo clean -p lune-app`.
- **`failed to load QML: qrc:/...`**: the QML module did not compile into the binary. Check the warnings from `build.rs` (`cargo build -vv -p lune-app`).
- **"could not find the Qt platform plugin"** on Linux: install `qt6-qtbase-gui` (pulled in by `qt6-qtbase-devel`), or set `QT_QPA_PLATFORM=offscreen` for headless runs.
