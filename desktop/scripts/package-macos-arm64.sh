#!/usr/bin/env bash
# Package the unsigned Apple silicon preview. Do not replace a Developer ID signature.
set -euo pipefail
app=${1:?Expected a LabUI.app path}
output=${2:?Expected a new DMG path}
test "$(uname -s)" = Darwin
test "$(uname -m)" = arm64
test ! -e "$output"
test "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" = com.labui.desktop
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/LabUI.app"
bundle="$stage/LabUI.app"
engine="$bundle/Contents/MacOS/labui-engine"
runtime="$bundle/Contents/Resources/onnxruntime/libonnxruntime.dylib"
for bin in "$engine" "$runtime" "$bundle/Contents/MacOS/labui-desktop"; do
  lipo "$bin" -verify_arch arm64
done
for item in "$engine" "$runtime" "$bundle"; do
  info=$(codesign -dv --verbose=4 "$item" 2>&1 || true)
  if grep -q '^Authority=' <<<"$info"; then
    codesign --verify --strict "$item"
    if [[ "$item" = "$bundle" ]]; then
      echo "Use the distribution signing workflow for a signed application" >&2
      exit 1
    fi
  else
    codesign --force --sign - --timestamp=none "$item"
  fi
  codesign --verify --strict --verbose=2 "$item"
done
codesign --verify --deep --strict --verbose=2 "$bundle"
test -s "$bundle/Contents/_CodeSignature/CodeResources"
ln -s /Applications "$stage/Applications"
hdiutil create -volname LabUI -srcfolder "$stage" -fs HFS+ -format UDZO "$output"
hdiutil verify "$output"
shasum -a 256 "$output"
