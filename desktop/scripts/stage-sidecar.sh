#!/usr/bin/env bash
# Stage the Rust engine as a Tauri sidecar (externalBin) for bundling.
# Tauri expects binaries/labui-engine-<target triple>[.exe].
set -euo pipefail
cd "$(dirname "$0")/.."
source "$HOME/.cargo/env" 2>/dev/null || true
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
EXT=""
case "$TRIPLE" in *windows*) EXT=".exe";; esac
(cd ../engine && cargo build --locked --release -p labui-engine)
mkdir -p binaries
cp "../engine/target/release/labui-engine$EXT" "binaries/labui-engine-$TRIPLE$EXT"
echo "staged binaries/labui-engine-$TRIPLE$EXT"
