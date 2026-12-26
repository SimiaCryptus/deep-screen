#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
echo "Building Deep Screen Web UI (dist-server/)..."
npm --prefix "$ROOT_DIR" ci
npm --prefix "$ROOT_DIR" run build:server

echo "Building native dscr binary with embedded Web UI..."
cargo build --manifest-path "$ROOT_DIR/Cargo.toml" --release --bin dscr

INSTALL_DIR="${DSCR_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$INSTALL_DIR"
cp "$ROOT_DIR/target/release/dscr" "$INSTALL_DIR/dscr"
chmod +x "$INSTALL_DIR/dscr"
echo "Installed dscr to $INSTALL_DIR/dscr"
