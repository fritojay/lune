#!/usr/bin/env bash
# Builds dist/Lune-<version>-x86_64.AppImage, a single executable file.
#
#     build-appimage.sh <version>
#
# Only the Release workflow runs this, in its Ubuntu container: the AppImage
# runs on distributions with the build machine's glibc or a newer one.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

VERSION="${1:?usage: build-appimage.sh <version>}"

APP_ID=io.github.fritojay.Lune

# The AppImage runtime, which mounts the image and starts the app. To update
# it, take the checksums from its GitHub release.
RUNTIME_VERSION=20251108
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# The libraries a desktop may not have. The rest of what Lune links is on
# every desktop, and has to match its drivers and sound server.
BUNDLED_LIBS=(libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1)
# The Ubuntu packages they come from, for their licenses.
BUNDLED_PACKAGES=(libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1)

SCRATCH="$(mktemp -d)"
trap 'rm -rf "$SCRATCH"' EXIT

curl --proto '=https' --tlsv1.2 -sSfL -o "$SCRATCH/runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION/runtime-x86_64"
echo "$RUNTIME_SHA256  $SCRATCH/runtime" | sha256sum --check --quiet

# Lune finds the bundled libraries by its rpath, not LD_LIBRARY_PATH, which the
# file manager and browser it opens would inherit. An rpath, unlike the newer
# runpath, also covers the libraries those libraries need.
# shellcheck disable=SC2016 # $ORIGIN is for the dynamic linker
cargo rustc --locked --release -p lune-app --bin lune -- \
    -C link-arg='-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib'
BINARY="${CARGO_TARGET_DIR:-$ROOT/target}/release/lune"

APPDIR="$SCRATCH/AppDir"
install -Dm755 "$BINARY" "$APPDIR/usr/bin/lune"
install -Dm644 "packaging/linux/$APP_ID.desktop" -t "$APPDIR/usr/share/applications"
install -Dm644 "packaging/linux/$APP_ID.metainfo.xml" -t "$APPDIR/usr/share/metainfo"
install -Dm644 packaging/icon/lune.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg"
install -Dm644 packaging/THIRD-PARTY-NOTICES.txt -t "$APPDIR/usr/share/licenses/$APP_ID"

LINKED="$(ldd "$BINARY")"
for lib in "${BUNDLED_LIBS[@]}"; do
    path="$(awk -v lib="$lib" '$1 == lib { print $3 }' <<< "$LINKED")"
    [ -f "$path" ] || {
        echo "Lune doesn't link $lib: update BUNDLED_LIBS" >&2
        exit 1
    }
    install -Dm644 "$path" "$APPDIR/usr/lib/$lib"
done
for package in "${BUNDLED_PACKAGES[@]}"; do
    install -Dm644 "/usr/share/doc/$package/copyright" "$APPDIR/usr/share/licenses/$package/copyright"
done

# What the runtime and desktop integration tools look for at the top.
ln -s usr/bin/lune "$APPDIR/AppRun"
ln -s "usr/share/applications/$APP_ID.desktop" "$APPDIR/$APP_ID.desktop"
ln -s "usr/share/icons/hicolor/scalable/apps/$APP_ID.svg" "$APPDIR/$APP_ID.svg"
ln -s "$APP_ID.svg" "$APPDIR/.DirIcon"

# An AppImage is the runtime followed by a squashfs image of the AppDir.
mksquashfs "$APPDIR" "$SCRATCH/image" -comp zstd -root-owned -noappend -quiet -no-progress
APPIMAGE="dist/Lune-$VERSION-x86_64.AppImage"
mkdir -p dist
cat "$SCRATCH/runtime" "$SCRATCH/image" > "$APPIMAGE"
chmod 755 "$APPIMAGE"

GLIBC="$(grep -aoh 'GLIBC_[0-9.]*[0-9]' "$APPDIR"/usr/bin/lune "$APPDIR"/usr/lib/* | sort -uV | tail -1)"
echo "Built: $ROOT/$APPIMAGE (needs $GLIBC or newer)"
