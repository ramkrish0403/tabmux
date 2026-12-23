#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

TARGET_TRIPLE="$(rustc -vV | awk '/host:/ { print $2 }')"

echo "1/3 Building the phone page and the tabmuxd release binary..."
npm run build:phone
cargo build --release -p tabmuxd

echo "2/3 Staging tabmuxd sidecar for $TARGET_TRIPLE..."
mkdir -p src-tauri/binaries
cp target/release/tabmuxd "src-tauri/binaries/tabmuxd-${TARGET_TRIPLE}"

echo "3/3 Building Tauri desktop bundle..."
exec npm run tauri build
