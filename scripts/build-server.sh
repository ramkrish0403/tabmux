#!/usr/bin/env bash
# Builds the package for servers: one file, `tabmux`, that needs nothing from the system it
# runs on. Prints where the archive is.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

ARCH="$(uname -m)"
TARGET="$ARCH-unknown-linux-musl"
rustup target add "$TARGET" >&2
npm run build:phone >&2
cargo build --release -p tabmuxd --target "$TARGET" >&2

FOLDER="target/$TARGET/release/server"
mkdir -p "$FOLDER"
cp "target/$TARGET/release/tabmuxd" "$FOLDER/tabmux"
"$FOLDER/tabmux" --version >&2
# `tabmux update` looks for this name.
ARCHIVE="target/$TARGET/release/tabmux-server-linux-$ARCH.tar.gz"
tar -czf "$ARCHIVE" --owner=0 --group=0 -C "$FOLDER" tabmux
echo "$ARCHIVE"
