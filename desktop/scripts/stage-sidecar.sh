#!/usr/bin/env bash
# Stage the Rust engine as a Tauri sidecar (externalBin) for bundling.
# Tauri expects binaries/labui-engine-<target triple>[.exe].
set -euxo pipefail
exec 2>&1
cd "$(dirname "$0")/.."
if [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
EXT=""
case "$TRIPLE" in *windows*) EXT=".exe";; esac
echo "stage-sidecar: pwd=$(pwd) triple=$TRIPLE cargo=$(command -v cargo || true)"
(cd ../engine && cargo build --locked --release -p labui-engine)
mkdir -p binaries
cp "../engine/target/release/labui-engine$EXT" "binaries/labui-engine-$TRIPLE$EXT"
echo "staged binaries/labui-engine-$TRIPLE$EXT"
