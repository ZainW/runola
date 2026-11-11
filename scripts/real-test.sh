#!/usr/bin/env bash
# Runs the tests that need real audio: playback, then the app's end-to-end path (real PipeWire
# capture into a throwaway library, written up against local stand-ins for Soniox and the
# notes model). Nothing is audible: the tone plays
# into a temporary null sink, and that sink is what gets recorded.
set -euo pipefail
cd "$(dirname "$0")/.."

work="$PWD/target/runola-real-test"
rm -rf "$work"
mkdir -p "$work"
ffmpeg -v error -y -f lavfi -i "sine=frequency=440:duration=30" -af volume=4 -ac 2 -ar 48000 "$work/tone.wav"

sink=runola-real-test
module=$(pactl load-module module-null-sink sink_name="$sink" sink_properties=device.description="$sink")
player=""
cleanup() {
    [ -n "$player" ] && kill "$player" 2>/dev/null || true
    pactl unload-module "$module" || true
}
trap cleanup EXIT

sleep 0.5
# Playback first, while the sink is otherwise silent: what the recorder hears is the player.
PIPEWIRE_NODE="$sink" cargo test -p runola-core -- --ignored --nocapture a_recording_plays

# The target is a sink, so this cannot fall through to the speakers.
pw-play --target "$sink" "$work/tone.wav" &
player=$!
sleep 0.5

XDG_CONFIG_HOME="$work/runola-real-test-config" \
RUNOLA_LIBRARY="$work/library" \
PIPEWIRE_NODE="$sink" \
    cargo test -p runola -- --ignored --nocapture a_real_meeting

# The tray icon, where this desktop has a tray. It appears for about a second.
if busctl --user status org.kde.StatusNotifierWatcher >/dev/null 2>&1; then
    cargo test -p runola -- --ignored --nocapture the_desktop_tray
else
    echo "no tray on this desktop: skipping the tray test"
fi
