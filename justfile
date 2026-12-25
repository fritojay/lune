set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# Build the whole workspace (debug)
build:
    cargo build --locked --workspace --all-targets

# Run all tests
test:
    cargo test --locked --workspace --all-features

# Launch the desktop app (extra args are passed through)
run *args:
    cargo run --locked -p lune-app --bin lune -- {{args}}

# Check formatting and run clippy with warnings as errors
lint:
    cargo fmt --all --check
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

# Format all code
fmt:
    cargo fmt --all

# Build dist/Lune.app and the .dmg (on an Apple Silicon Mac)
bundle-mac:
    packaging/macos/build-app.sh

# Build dist/Lune and the portable .zip (on x64 Windows, in PowerShell)
[windows]
bundle-windows:
    pwsh -NoProfile -File packaging/windows/build-zip.ps1

# Set the release version (e.g. `just bump-version 0.1.2` or `2.0.0-rc.1`), commit it, and tag it
bump-version version:
    packaging/bump-version.py {{version}}
    git commit -m "release: {{version}}" -- Cargo.toml Cargo.lock packaging/linux/io.github.fritojay.Lune.metainfo.xml
    git tag -a "v{{version}}" -m "release: {{version}}"

# Print release notes from the commits since the last release tag (or before the tag given)
release-notes *tag:
    @packaging/release-notes.py {{tag}}

# Regenerate packaging/linux/cargo-sources.json after a Cargo.lock change
cargo-sources:
    packaging/linux/cargo-sources.sh

# Regenerate packaging/THIRD-PARTY-NOTICES.txt after a Cargo.lock change
notices:
    packaging/third-party/notices.sh

# Build the dist/*.flatpak bundle (on Linux with flatpak-builder)
bundle-linux:
    packaging/linux/build-flatpak.sh
