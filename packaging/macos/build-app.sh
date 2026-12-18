#!/usr/bin/env bash
# Builds dist/Lune.app (Apple Silicon only, ad-hoc signed) and
# dist/Lune-<version>.dmg.
#
# Needs an Apple Silicon Mac with the Xcode command line tools (DEVELOPMENT.md).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || {
    echo "build-app.sh builds the Apple Silicon app on an Apple Silicon Mac" >&2
    exit 1
}

SCRATCH="$(mktemp -d)"
trap 'rm -rf "$SCRATCH"' EXIT

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
DIST="$ROOT/dist"
APP="$DIST/Lune.app"

VERSION="$(packaging/check-version.py)"

# The oldest macOS Lune supports, which the binary and Info.plist both name.
MIN_MACOS=13.0
export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"

echo "Lune $VERSION, macOS $MIN_MACOS+"

TARGET=aarch64-apple-darwin
cargo build --locked --release -p lune-app --bin lune --target "$TARGET"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET_DIR/$TARGET/release/lune" "$APP/Contents/MacOS/lune"
# macOS takes only numbers here, so 2.0.0-rc.1 shows as 2.0.0.
sed -e "s/@VERSION@/${VERSION%%-*}/g" -e "s/@MIN_MACOS@/$MIN_MACOS/g" \
    packaging/macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
cp packaging/THIRD-PARTY-NOTICES.txt "$APP/Contents/Resources/"

# Icon: every size macOS asks for, from the 1024 px render of the SVG.
ICONSET="$SCRATCH/lune.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" packaging/icon/lune-1024.png \
        --out "$ICONSET/icon_${size}x${size}.png" > /dev/null
    double=$((size * 2))
    sips -z "$double" "$double" packaging/icon/lune-1024.png \
        --out "$ICONSET/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/lune.icns"

# Ad-hoc signature (no notarization): last, since every step above
# changes the bundle. The binary is the bundle's only code.
codesign --force --sign - "$APP"
codesign --verify --strict "$APP"

STAGING="$SCRATCH/dmg"
mkdir "$STAGING"
cp -R "$APP" "$STAGING/"
ln -s /Applications "$STAGING/Applications"
DMG="$DIST/Lune-$VERSION.dmg"
rm -f "$DMG"
hdiutil create -volname "Lune" -srcfolder "$STAGING" -format UDZO -ov "$DMG" > /dev/null

echo "Built:"
echo "  $APP"
echo "  $DMG"
