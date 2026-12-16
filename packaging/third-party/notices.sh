#!/usr/bin/env bash
# Regenerates packaging/THIRD-PARTY-NOTICES.txt, which every package ships:
# the licenses of the crates compiled into the app (cargo-about), the Qt and
# Qt Bridge notices the LGPL-3.0 asks for (notices.hbs), and the GPL-3.0 text
# the LGPL-3.0 builds on. Run it after any change to Cargo.lock.
#
#     notices.sh           rewrite THIRD-PARTY-NOTICES.txt
#     notices.sh --check   fail if it is out of date with Cargo.lock
#
# cargo-about's output changes between its versions, so the version is
# pinned here (CI installs this one).
set -euo pipefail

CARGO_ABOUT_VERSION=0.9.3

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIR="$ROOT/packaging/third-party"
OUT="$ROOT/packaging/THIRD-PARTY-NOTICES.txt"

case "${1-}" in
    "" | --check) ;;
    *)
        echo "usage: $0 [--check]" >&2
        exit 2
        ;;
esac

installed="$(cargo about --version 2> /dev/null || true)"
if [[ "$installed" != "cargo-about $CARGO_ABOUT_VERSION" ]]; then
    echo "needs cargo-about $CARGO_ABOUT_VERSION (found: ${installed:-none}):" >&2
    echo "    cargo install --locked --features cli cargo-about --version $CARGO_ABOUT_VERSION" >&2
    exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Every platform's crates, so the offline run below finds them all.
cargo fetch --locked --manifest-path "$ROOT/crates/app/Cargo.toml"
# --frozen: licenses only from the downloaded crates. Online, cargo-about
# also fetches missing license files from GitHub, which can rate-limit CI
# and change the output. --fail: a crate whose license can't be read, or
# isn't accepted, is an error.
cargo about generate --frozen --fail \
    --config "$DIR/about.toml" \
    --manifest-path "$ROOT/crates/app/Cargo.toml" \
    --output-file "$WORK/notices.txt" \
    "$DIR/notices.hbs"
cat "$DIR/GPL-3.0-only.txt" >> "$WORK/notices.txt"
# Some crates' license files have CRLF endings, which Git turns into LF
# (.gitattributes), so the output must be LF too or --check never passes.
tr -d '\r' < "$WORK/notices.txt" > "$WORK/notices.lf"
mv "$WORK/notices.lf" "$WORK/notices.txt"

if [[ "${1-}" == --check ]]; then
    if ! diff -u "$OUT" "$WORK/notices.txt" > "$WORK/notices.diff"; then
        head -n 200 "$WORK/notices.diff" >&2
        echo "THIRD-PARTY-NOTICES.txt is out of date with Cargo.lock; run just notices" >&2
        exit 1
    fi
else
    cp "$WORK/notices.txt" "$OUT"
fi
