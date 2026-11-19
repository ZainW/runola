#!/usr/bin/env bash
# Makes the small recordings the import tests read, one per format Runola imports, into
# crates/runola-core/tests/media. They are checked in; this is only for making them again.
# Each is two seconds of a stereo tone at 44.1 kHz (one second of mono at 16 kHz for the
# uncompressed ones, to keep them small), the MP4 and WebM ones stamped with a
# creation time, as Zoom, Meet and phones stamp theirs.
set -euo pipefail
cd "$(dirname "$0")/.."
out=crates/runola-core/tests/media
mkdir -p "$out"
tone=(-f lavfi -i "aevalsrc=0.25*sin(2*PI*330*t)|0.25*sin(2*PI*550*t):s=44100:d=2")
short=(-f lavfi -i "aevalsrc=0.25*sin(2*PI*330*t):s=16000:d=1")
when=2026-11-10T14:02:03Z
ff() { ffmpeg -v error -y "$@"; }
ff "${tone[@]}" -c:a aac -b:a 48k -metadata creation_time="$when" "$out/tone.m4a"
ff "${tone[@]}" -c:a libmp3lame -b:a 48k "$out/tone.mp3"
ff "${short[@]}" -c:a flac "$out/tone.flac"
ff "${tone[@]}" -c:a libvorbis -q:a 0 "$out/tone.ogg"
ff "${tone[@]}" -c:a libopus -b:a 24k "$out/tone.opus"
ff "${tone[@]}" -c:a libopus -b:a 24k -metadata creation_time="$when" "$out/tone.webm"
ff "${tone[@]}" -c:a aac -b:a 48k -f adts "$out/tone.aac"
ff "${short[@]}" -c:a pcm_s16be "$out/tone.aiff"
ff "${short[@]}" -c:a pcm_s16le "$out/tone.wav"
# Video with sound, as Zoom and screen recorders save it: the picture is skipped.
ff -f lavfi -i "color=c=black:s=64x64:d=2:r=10" "${tone[@]}" -c:v libx264 -preset ultrafast -c:a aac -b:a 48k -shortest -metadata creation_time="$when" "$out/tone.mp4"
ff -f lavfi -i "color=c=black:s=64x64:d=2:r=10" "${tone[@]}" -c:v libx264 -preset ultrafast -c:a aac -b:a 48k -shortest -metadata creation_time="$when" "$out/tone.mov"
# A video with no sound at all.
ff -f lavfi -i "color=c=black:s=64x64:d=1:r=10" -c:v libx264 -preset ultrafast "$out/picture-only.mp4"
ls -la "$out"
