#!/usr/bin/env bash
# Builds Runola and installs it for this user: the app, the command-line tool, a desktop entry
# and an icon, into ~/.local (PREFIX=… to change). Nothing is uploaded anywhere.
#
# Needs a Rust toolchain, CMake and a C++ compiler (`mise install` fetches CMake), and the
# PipeWire, Opus, xkbcommon and Wayland development packages.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "install-linux.sh is for Linux." >&2
    exit 1
fi

PREFIX="${PREFIX:-$HOME/.local}"
cargo build --release --locked -p runola -p runola-cli

install -Dm 755 target/release/runola "$PREFIX/bin/runola"
install -Dm 755 target/release/runola-cli "$PREFIX/bin/runola-cli"
install -Dm 644 crates/runola/packaging/linux/com.zain.runola.desktop "$PREFIX/share/applications/com.zain.runola.desktop"
install -Dm 644 crates/runola/packaging/linux/com.zain.runola.svg "$PREFIX/share/icons/hicolor/scalable/apps/com.zain.runola.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$PREFIX/share/applications" || true

echo "Installed $PREFIX/bin/runola"
case ":$PATH:" in
    *":$PREFIX/bin:"*) ;;
    *) echo "Add $PREFIX/bin to your PATH so 'runola --toggle' works from a key binding." ;;
esac
echo "To record from a key in Hyprland:  bind = SUPER SHIFT, R, exec, runola --toggle"
