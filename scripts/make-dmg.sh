#!/usr/bin/env bash
# Packs an app into a disk image that opens to the app beside an Applications shortcut, to drag
# it across. macOS only.
#   scripts/make-dmg.sh dist/Runola.app dist/runola-macos-aarch64.dmg
# The release signs the app before this and the image after it (ZainW/macos-sign).
set -euo pipefail

APP="${1:?usage: make-dmg.sh <App.app> <out.dmg>}"
OUT="${2:?usage: make-dmg.sh <App.app> <out.dmg>}"
NAME="$(basename "$APP" .app)"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/$NAME.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$OUT"
hdiutil create -quiet -volname "$NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$OUT"
echo "Built $OUT"
