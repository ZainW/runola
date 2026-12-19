#!/usr/bin/env bash
# Runs the tests that need a real desktop: sleep inhibition, playback, then the app's end-to-end path (real PipeWire
# capture into a throwaway library, written up against local stand-ins for Soniox and the
# notes model). Nothing is audible: the tone plays
# into a temporary null sink, and that sink is what gets recorded.
#   scripts/real-test.sh --release    # flags go to cargo; this tests the build that ships
set -euo pipefail
cd "$(dirname "$0")/.."

notifications() (
    mkdir -p target
    config=$(mktemp "$PWD/target/notify-bus.XXXXXX")
    trap 'rm -f "$config"' EXIT
    # No service directories: the private bus must never activate a real notification daemon.
    export RUNOLA_TEST_NOTIFY_BUS="unix:abstract=runola-notify-${config##*.}"
    cat > "$config" <<XML
<busconfig>
    <type>session</type>
    <listen>$RUNOLA_TEST_NOTIFY_BUS</listen>
    <auth>EXTERNAL</auth>
    <policy context="default">
        <allow send_destination="*"/>
        <allow receive_sender="*"/>
        <allow own="*"/>
    </policy>
</busconfig>
XML
    unset FLATPAK_ID
    dbus-run-session --config-file="$config" -- cargo test "$@" -p runola -- \
        --ignored --nocapture notifications_use_the_private_session
)

if [[ ${1:-} == --notifications-only ]]; then
    shift
    notifications "$@"
    exit
fi
notifications "$@"

# Requires a logind session allowed to acquire idle/sleep inhibitors.
cargo test "$@" -p runola-core -- --ignored --nocapture the_lock_is_held_while_recording_and_let_go_after

work="$PWD/target/runola-real-test"
rm -rf "$work"
mkdir -p "$work"
ffmpeg -v error -y -f lavfi -i "sine=frequency=440:duration=30" -af volume=4 -ac 2 -ar 48000 "$work/tone.wav"

sink=runola-real-test
module=$(pactl load-module module-null-sink sink_name="$sink" sink_properties=device.description="$sink")
player=""
mic_module=""
cleanup() {
    [ -n "$player" ] && kill "$player" 2>/dev/null || true
    [ -n "$mic_module" ] && pactl unload-module "$mic_module" 2>/dev/null || true
    pactl unload-module "$module" || true
}
trap cleanup EXIT

sleep 0.5
# Playback first, while the sink is otherwise silent: what the recorder hears is the player.
PIPEWIRE_NODE="$sink" cargo test "$@" -p runola-core -- --ignored --nocapture a_recording_plays

# The same player through cpal, which is the path macOS takes (here it reaches PipeWire by
# way of ALSA, and still lands in the silent sink).
PIPEWIRE_NODE="$sink" cargo test "$@" -p runola-core --features cpal-backend -- --ignored --nocapture a_recording_plays

# The target is a sink, so this cannot fall through to the speakers.
pw-play --target "$sink" "$work/tone.wav" &
player=$!
sleep 0.5

# Capture on its own, through both backends, from a stand-in microphone: the sink's monitor
# under a source's name, since cpal records only from sources. Nothing plays into it.
mic="$sink-mic"
mic_module=$(pactl load-module module-remap-source master="$sink.monitor" source_name="$mic" source_properties=device.description="$mic")
sleep 0.5
PIPEWIRE_NODE="$mic" cargo test "$@" -p runola-core -- --ignored --nocapture a_real_recording_hears
PIPEWIRE_NODE="$mic" cargo test "$@" -p runola-core --features cpal-backend -- --ignored --nocapture a_real_recording_hears

# The stand-in microphone goes away three seconds into a recording pinned to it.
cargo test "$@" -p runola-core --no-run
RUNOLA_TEST_MIC="$mic" cargo test "$@" -p runola-core -- --ignored --nocapture a_chosen_microphone_that_goes_away &
recording=$!
sleep 3
pactl unload-module "$mic_module"
mic_module=""
wait "$recording"

RUNOLA_KEYRING=off \
XDG_CONFIG_HOME="$work/runola-real-test-config" \
XDG_DATA_HOME="$work/runola-real-test-data" \
RUNOLA_LIBRARY="$work/library" \
PIPEWIRE_NODE="$sink" \
    cargo test "$@" -p runola -- --ignored --nocapture --test-threads=1 a_real_meeting

# The local engine on real speech. Needs its models (690 MB, fetched once into target/models)
# and transcribe.cpp's sample clips, converted to the format Runola records in.
samples="$PWD/target/samples"
checkout=$(ls -d "$HOME"/.cargo/git/checkouts/transcribe.cpp-*/* 2>/dev/null | head -1)
if [ -n "$checkout" ]; then
    mkdir -p "$samples"
    for clip in jfk multitalker-2spk-mix dots-full; do
        [ -f "$samples/$clip.ogg" ] || ffmpeg -v error -y -i "$checkout/samples/$clip.wav" -ar 48000 -ac 1 -c:a libopus -b:a 32k "$samples/$clip.ogg"
    done
    # A recording made elsewhere, to import: stereo AAC at 44.1 kHz, as a phone saves one.
    [ -f "$samples/multitalker-2spk-mix.m4a" ] || ffmpeg -v error -y -i "$checkout/samples/multitalker-2spk-mix.wav" -ar 44100 -ac 2 -c:a aac -b:a 96k "$samples/multitalker-2spk-mix.m4a"
    RUNOLA_MODELS="$PWD/target/models" RUNOLA_SAMPLES="$samples" \
        cargo test "$@" -p runola-core -- --ignored --nocapture real_speech a_call_is_written_up an_imported_recording \
        --skip real_speech_heard_live
    # The rough transcript: five minutes of speech heard in windows against the same speech
    # transcribed whole (what it costs, and what the window edges lose), one test at a time
    # since each measures the whole process.
    RUNOLA_MODELS="$PWD/target/models" RUNOLA_SAMPLES="$samples" \
        cargo test "$@" -p runola-core -- --ignored --nocapture real_speech_heard_live
    # Then during a real recording, with speech playing into the sink and a stand-in
    # microphone made of it, so both sides talk all the time.
    [ -n "$player" ] && kill "$player" 2>/dev/null || true
    mic_module=$(pactl load-module module-remap-source master="$sink.monitor" source_name="$mic" source_properties=device.description="$mic")
    pw-play --target "$sink" "$checkout/samples/dots-full.wav" &
    player=$!
    sleep 0.5
    RUNOLA_MODELS="$PWD/target/models" RUNOLA_TEST_MIC="$mic" PIPEWIRE_NODE="$sink" \
        cargo test "$@" -p runola-core -- --ignored --nocapture a_call_is_heard_live
    kill "$player" 2>/dev/null || true
    player=""
    pactl unload-module "$mic_module"
    mic_module=""
else
    echo "transcribe.cpp's samples aren't checked out: skipping the local engine tests"
fi

# The tray icon, where this desktop has a tray. It appears for about a second.
if busctl --user status org.kde.StatusNotifierWatcher >/dev/null 2>&1; then
    cargo test "$@" -p runola -- --ignored --nocapture the_desktop_tray
else
    echo "no tray on this desktop: skipping the tray test"
fi
