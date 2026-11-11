#!/usr/bin/env bash
# Builds "Runola.app", signs it ad hoc and puts it in ~/Applications (DEST=… to change),
# replacing any Runola.app there. Nothing is uploaded anywhere.
#   PROFILE=dev scripts/install-macos.sh    # faster, unoptimised build
#   scripts/install-macos.sh --no-default-features    # without the on-device engine, if it won't build
#
# Needs the Xcode command-line tools, a Rust toolchain (rustup picks the version from
# rust-toolchain.toml) and CMake (`brew install cmake`, or `mise install`).
#
# The app has to be a bundle: macOS only lets a program record the microphone and system audio
# if its Info.plist says why. Each rebuild is a new signature, so macOS asks for those
# permissions again.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "install-macos.sh is for macOS; on Linux use scripts/install-linux.sh." >&2
    exit 1
fi
command -v cmake >/dev/null || { echo "CMake is needed: brew install cmake" >&2; exit 1; }

PROFILE="${PROFILE:-release}"
DEST="${DEST:-$HOME/Applications}"
APP="dist/Runola.app"

cargo build --locked --profile "$PROFILE" -p runola "$@"
DIR="$PROFILE"
[[ "$PROFILE" == "dev" ]] && DIR="debug"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
# Record the SDK it was built with, so macOS doesn't run it in a compatibility mode.
SDK_VERSION="$(xcrun --sdk macosx --show-sdk-version)"
xcrun vtool -set-build-version macos 14.6 "$SDK_VERSION" -replace -output "$APP/Contents/MacOS/Runola" "target/$DIR/runola"
cp crates/runola/packaging/macos/Info.plist "$APP/Contents/Info.plist"

# The icon, in every size macOS asks for, from one picture.
ICONSET="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" crates/runola/packaging/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" crates/runola/packaging/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

codesign --force --timestamp=none --sign - "$APP"

mkdir -p "$DEST"
pkill -x Runola 2>/dev/null || true
rm -rf "$DEST/Runola.app"
ditto "$APP" "$DEST/Runola.app"
echo "Installed $DEST/Runola.app"
echo "To start and stop recording from a key (Shortcuts, Raycast, skhd…), run:"
echo "  \"$DEST/Runola.app/Contents/MacOS/Runola\" --toggle"
open "$DEST/Runola.app"
