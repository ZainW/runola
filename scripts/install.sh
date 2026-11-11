#!/usr/bin/env bash
# Builds whatever this checkout holds and installs it for this user. Nothing is downloaded
# from a release and nothing is uploaded: to install the latest from GitHub, `git pull` first.
#   Linux: the app, runola-cli, a desktop entry and an icon into ~/.local (PREFIX=… to change)
#   macOS: Runola.app into ~/Applications (DEST=… to change), replacing any Runola.app there
#
#   PROFILE=dev scripts/install.sh              # faster, unoptimised build
#   scripts/install.sh --no-default-features    # without the on-device engine, if it won't build
#
# What it needs is listed in scripts/package.sh, which does the building. To install a
# published release without building anything, use scripts/get.sh instead.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/package.sh "$@"

if [[ "$(uname -s)" == "Darwin" ]]; then
    # Each build is a new ad hoc signature, so macOS asks for the microphone and system audio
    # permissions again.
    DEST="${DEST:-$HOME/Applications}"
    mkdir -p "$DEST"
    pkill -x Runola 2>/dev/null || true
    rm -rf "$DEST/Runola.app"
    ditto dist/Runola.app "$DEST/Runola.app"
    echo "Installed $DEST/Runola.app"
    echo "To start and stop recording from a key (Shortcuts, Raycast, skhd…), run:"
    echo "  \"$DEST/Runola.app/Contents/MacOS/Runola\" --toggle"
    open "$DEST/Runola.app"
else
    PREFIX="${PREFIX:-$HOME/.local}"
    mkdir -p "$PREFIX"
    # Removed first: a program that is running can be replaced but not written over.
    rm -f "$PREFIX/bin/runola" "$PREFIX/bin/runola-cli"
    cp -R dist/runola-linux-*/. "$PREFIX/"
    command -v update-desktop-database >/dev/null && update-desktop-database "$PREFIX/share/applications" || true
    echo "Installed $PREFIX/bin/runola"
    pgrep -x runola >/dev/null && echo "Runola is running: quit it and start it again to use this build."
    case ":$PATH:" in
        *":$PREFIX/bin:"*) ;;
        *) echo "Add $PREFIX/bin to your PATH so 'runola --toggle' works from a key binding." ;;
    esac
    echo "To record from a key in Hyprland:  bind = SUPER SHIFT, R, exec, runola --toggle"
fi
