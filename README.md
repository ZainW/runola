<img src="assets/icon.svg" width="64" height="64" alt="">

# Runola

Created in [T3 Code](https://t3.codes).

A local-first meeting recorder: jot notes during a call, get finished notes after.

![Runola after a meeting](docs/screenshots/after-light.png)

## Layout

- `crates/runola-core`: capture, storage, transcription and notes. No UI.
- `crates/runola`: the app, drawn with Rune in the same design system as Mrow.
- `crates/runola-cli`: drives the core from a terminal.
- `docs/`: the UI direction and screenshots.

## Build

Linux needs the PipeWire and Opus development packages (`pipewire`, `opus` and `clang` on Arch),
and CMake with a C++ compiler for the on-device engine. `mise install` fetches CMake; to build
without that engine, pass `--no-default-features` for `runola-core`.

```sh
cargo build
cargo test
```

## Install

```sh
scripts/install-linux.sh    # release build into ~/.local, with a desktop entry and icon
```

## Where your audio goes

Transcription has two engines, chosen in Settings:

- **Soniox** (the default): each recording is uploaded when the call ends, transcribed, and
  deleted there. Fast, and it tells many speakers apart.
- **On this machine**: Parakeet for the words and Sortformer for the speakers, through
  transcribe.cpp. Nothing is uploaded. The first meeting downloads about 690 MB of models into
  `~/.local/share/runola/models`; after that a meeting transcribes many times faster than it
  ran. It tells at most four voices apart.

Either way your microphone is "You" and everyone else comes from the system audio. Notes are
written by a model of your choosing from text only: your notes and the transcript.

## The app

```sh
cargo run -p runola        # your library, recording for real
```

Add a Soniox key and a notes key in Settings (Ctrl+,) or through the environment variables below.
A meeting that fails to write up keeps its recording and can be retried.

### Without the window

A running Runola takes commands, so recording can be bound to a key in your compositor:

```sh
runola --toggle    # start recording, or stop and write up; starts Runola if it isn't running
runola --start     # also --stop, --show, --quit
```

```
# Hyprland
bind = SUPER SHIFT, R, exec, runola --toggle
```

Where the desktop has a tray, Runola puts an icon there (red while recording) with the same
commands, and closing the window leaves it running. It posts a notification when a meeting app
opens the microphone, with a Record button, and another when notes are ready.

Headless renders use made-up meetings and touch nothing on disk:

```sh
target/debug/runola --list-scenes
target/debug/runola --scene after --size 1240x820 --theme light --snap out.png
```

`scripts/real-test.sh` runs what unit tests can't: playback and capture through real PipeWire
(into a temporary null sink, so nothing is audible), the whole recording-to-notes path against
local stand-ins for Soniox and the notes model, the on-device engine on real speech, and the
tray icon.

## From a terminal

```sh
export SONIOX_API_KEY=…      # transcription
export OPENCODE_API_KEY=…    # notes, through OpenCode Zen by default

runola-cli record "Weekly sync"    # Ctrl-C to stop
runola-cli write-up weekly         # transcribe, then write the notes
runola-cli watch                   # report apps that open the microphone
```

Meetings are plain folders under `~/Documents/Runola`. Settings live in
`~/.config/runola/config.toml`:

```toml
[stt.soniox]
language_hints = ["en"]

[notes]
base_url = "https://opencode.ai/inference/openai/v1"
model = "glm-5.3"
```
