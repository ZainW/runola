#!/usr/bin/env bash
# Builds a release of this checkout and packs it for the machine it runs on. Nothing is
# uploaded anywhere.
#   Linux: dist/runola-linux-<arch>.tar.gz, holding the app, runola-cli, a desktop entry and an icon
#   macOS: dist/Runola.app, signed ad hoc, and dist/runola-macos-<arch>.dmg holding it
#
#   PROFILE=dev scripts/package.sh              # faster, unoptimised build
#   scripts/package.sh --no-default-features    # without the on-device engine; flags go to cargo
#
# Needs a Rust toolchain (rustup picks the version from rust-toolchain.toml), CMake and a C++
# compiler (`mise install` fetches CMake). Linux also needs the PipeWire, Opus, xkbcommon and
# Wayland development packages and clang; macOS needs the Xcode command-line tools.
set -euo pipefail
cd "$(dirname "$0")/.."

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) KEY="linux-x86_64" ;;
    Linux-aarch64 | Linux-arm64) KEY="linux-aarch64" ;;
    Darwin-arm64) KEY="macos-aarch64" ;;
    Darwin-x86_64) KEY="macos-x86_64" ;;
    *) echo "Runola builds on Linux and macOS, not $(uname -s) $(uname -m)." >&2; exit 1 ;;
esac
command -v cmake >/dev/null || { echo "CMake is needed: mise install (or brew install cmake)" >&2; exit 1; }

PROFILE="${PROFILE:-release}"
DIR="$PROFILE"
[[ "$PROFILE" == "dev" ]] && DIR="debug"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
mkdir -p dist

if [[ "$KEY" == linux-* ]]; then
    cargo build --locked --profile "$PROFILE" -p runola -p runola-cli "$@"
    ARCHIVE="dist/runola-$KEY.tar.gz"
    STAGE="dist/runola-$KEY"
    rm -rf "$STAGE"
    install -Dm 755 "target/$DIR/runola" "$STAGE/bin/runola"
    install -Dm 755 "target/$DIR/runola-cli" "$STAGE/bin/runola-cli"
    install -Dm 644 crates/runola/packaging/linux/com.zain.runola.desktop "$STAGE/share/applications/com.zain.runola.desktop"
    install -Dm 644 crates/runola/packaging/linux/com.zain.runola.svg "$STAGE/share/icons/hicolor/scalable/apps/com.zain.runola.svg"
    tar -C dist -czf "$ARCHIVE" "runola-$KEY"
else
    # Only the app: macOS lets a program record the microphone and system audio only if it is
    # a bundle whose Info.plist says why.
    cargo build --locked --profile "$PROFILE" -p runola "$@"
    APP="dist/Runola.app"
    rm -rf "$APP"
    mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
    # Record the SDK it was built with, so macOS doesn't run it in a compatibility mode.
    SDK_VERSION="$(xcrun --sdk macosx --show-sdk-version)"
    xcrun vtool -set-build-version macos 14.6 "$SDK_VERSION" -replace -output "$APP/Contents/MacOS/Runola" "target/$DIR/runola"
    cp crates/runola/packaging/macos/Info.plist "$APP/Contents/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" -c "Set :CFBundleVersion $VERSION" "$APP/Contents/Info.plist"
    # Starting at login (Settings, or `runola autostart on`) registers this agent with macOS.
    mkdir -p "$APP/Contents/Library/LaunchAgents"
    cp crates/runola/packaging/macos/com.zain.runola.agent.plist "$APP/Contents/Library/LaunchAgents/"

    # The icon, in every size macOS asks for, from one picture.
    ICONSET="$(mktemp -d)/AppIcon.iconset"
    mkdir -p "$ICONSET"
    for size in 16 32 128 256 512; do
        sips -z "$size" "$size" crates/runola/packaging/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
        sips -z "$((size * 2))" "$((size * 2))" crates/runola/packaging/macos/AppIcon.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

    # Ad hoc, for this Mac. The release signs it again with the Developer ID and notarizes it
    # (ZainW/macos-sign); the entitlements are the ones that signature will carry.
    codesign --force --timestamp=none --entitlements crates/runola/packaging/macos/Runola.entitlements --sign - "$APP"
    ARCHIVE="dist/runola-$KEY.dmg"
    scripts/make-dmg.sh "$APP" "$ARCHIVE"
fi
echo "Built $ARCHIVE ($VERSION)"
