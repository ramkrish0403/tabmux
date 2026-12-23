#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "Building the phone page and the tabmuxd daemon (release)..."
npm run build:phone
cargo build --release -p tabmuxd

TARGET_TRIPLE="$(rustc -vV | awk '/host:/ { print $2 }')"
mkdir -p src-tauri/binaries
cp target/release/tabmuxd "src-tauri/binaries/tabmuxd-${TARGET_TRIPLE}"

echo "Starting tabmux in dev mode..."
exec npm run tauri dev
