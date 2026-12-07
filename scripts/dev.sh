#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "Building tabmuxd daemon (release)..."
cargo build --release -p tabmuxd

echo "Starting tabmux in dev mode..."
exec npm run tauri dev
