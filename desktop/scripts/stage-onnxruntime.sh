#!/usr/bin/env bash
# Stage the official ONNX Runtime shared library next to the desktop bundle
# resources. Engine code loads it dynamically via ORT_DYLIB_PATH (set by the
# Tauri shell from the bundled resources); no native ORT static lib is linked.
#
# Usage: scripts/stage-onnxruntime.sh [target-triple]
set -euo pipefail
cd "$(dirname "$0")/.."

TRIPLE="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
VERSION="1.23.0"
DEST="binaries/onnxruntime"

case "$TRIPLE" in
  x86_64-unknown-linux-gnu)
    ASSET="onnxruntime-linux-x64-${VERSION}.tgz"
    MEMBER="libonnxruntime.so.${VERSION}"
    OUTPUT="libonnxruntime.so"
    SHA256="b6deea7f2e22c10c043019f294a0ea4d2a6c0ae52a009c34847640db75ec5580"
    ;;
  aarch64-apple-darwin)
    ASSET="onnxruntime-osx-arm64-${VERSION}.tgz"
    MEMBER="libonnxruntime.${VERSION}.dylib"
    OUTPUT="libonnxruntime.dylib"
    SHA256="8182db0ebb5caa21036a3c78178f17fabb98a7916bdab454467c8f4cf34bcfdf"
    ;;
  x86_64-apple-darwin)
    ASSET="onnxruntime-osx-x86_64-${VERSION}.tgz"
    MEMBER="libonnxruntime.${VERSION}.dylib"
    OUTPUT="libonnxruntime.dylib"
    SHA256="a8e43edcaa349cbfc51578a7fc61ea2b88793ccf077b4bc65aca58999d20cf0f"
    ;;
  x86_64-pc-windows-msvc)
    ASSET="onnxruntime-win-x64-${VERSION}.zip"
    MEMBER="onnxruntime.dll"
    OUTPUT="onnxruntime.dll"
    SHA256="72c23470310ec79a7d42d27fe9d257e6c98540c73fa5a1db1f67f538c6c16f2f"
    ;;
  *)
    echo "Unsupported ONNX Runtime target: $TRIPLE" >&2
    exit 1
    ;;
esac

URL="https://github.com/microsoft/onnxruntime/releases/download/v${VERSION}/${ASSET}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
curl -fsSL --retry 3 -o "$TMP/$ASSET" "$URL"

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "$TMP/$ASSET" | awk '{print $1}')"
else
  ACTUAL="$(shasum -a 256 "$TMP/$ASSET" | awk '{print $1}')"
fi
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "Checksum mismatch for $ASSET: got $ACTUAL, expected $SHA256" >&2
  exit 1
fi

mkdir -p "$TMP/extract"
case "$ASSET" in
  *.zip)
    if command -v unzip >/dev/null 2>&1; then
      unzip -q "$TMP/$ASSET" -d "$TMP/extract"
    elif command -v powershell.exe >/dev/null 2>&1; then
      ARCHIVE_WIN="$(cygpath -w "$TMP/$ASSET")"
      EXTRACT_WIN="$(cygpath -w "$TMP/extract")"
      powershell.exe -NoProfile -Command "Expand-Archive -LiteralPath '$ARCHIVE_WIN' -DestinationPath '$EXTRACT_WIN' -Force"
    elif command -v python >/dev/null 2>&1; then
      python - "$TMP/$ASSET" "$TMP/extract" <<'PY'
import sys, zipfile
zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])
PY
    else
      echo "Need unzip, PowerShell, or Python to extract $ASSET" >&2
      exit 1
    fi
    ;;
  *)
    tar -xzf "$TMP/$ASSET" -C "$TMP/extract"
    ;;
esac

LIB="$(find "$TMP/extract" -type f -name "$MEMBER" | head -n 1)"
if [ -z "$LIB" ]; then
  echo "Could not find $MEMBER inside $ASSET" >&2
  exit 1
fi

mkdir -p "$DEST"
find "$DEST" -type f ! -name '.gitkeep' -delete
cp "$LIB" "$DEST/$OUTPUT"
chmod 0755 "$DEST/$OUTPUT"
echo "staged $DEST/$OUTPUT from ONNX Runtime $VERSION ($TRIPLE)"
