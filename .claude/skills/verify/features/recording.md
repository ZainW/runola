# Recording

The user starts a recording from the home page, the New meeting button, a hotkey, the tray or
the menu bar, and jots notes in the pad while the meeting runs. **Stop and write notes** ends the
recording, and the meeting moves to "Writing notes…" until the write-up is done. Capture records
the microphone and the system audio as two tracks.

## Sub-features

- `start`: **Start recording** on the home page opens a live meeting with a pad, meters and a timer.
- `pad`: what the user types in **Your notes** during the call is kept as their notes.
- `stop`: **Stop and write notes** (or the small **Stop recording**) ends it, and the meeting shows "Writing notes…".
- `real-capture`: real PipeWire capture of both tracks, playback, and the end-to-end write-up.
- `cli-record`: `runola record`, `start`, `stop` and `toggle` from a terminal or a hotkey.

## How to get to it (user POV)

- **Start recording** on the home page, or **New meeting** (Ctrl+N) in the sidebar.
- A compositor hotkey running `runola --toggle`, the Linux tray, or the macOS menu bar item.
- Runola's offer to record when a meeting app opens the microphone.
- `runola record`, `runola start`, `runola stop`, `runola toggle`.

## Driving it with rv

Preconditions:

- `rv doctor` passes. The scene steps need no sandbox and record nothing.

- **Before.** Run `rv scene home r-before`. `rv keys r-before` lists `home-start` (Start
  recording) and `new-meeting`.
- **Start and jot.** Write
  `[{"t":0.3,"key":"home-start"},{"t":1.0,"key":"pad"},{"t":1.2,"type":"type","text":"pricing is 12 per seat"}]`
  to `target/verify/evidence/r-start.json` and run
  `rv scene home r-start --script target/verify/evidence/r-start.json --at 3`.
  `rv keys r-start` lists `stop` (Stop and write notes), `stop-small` (Stop recording),
  `recording` and the textbox `pad`. `rv field r-start pad` prints `pricing is 12 per seat`.
- **Stop.** Write `[{"t":0.3,"key":"stop"}]` to `r-stop.json` in the evidence folder and run
  `rv scene during r-stop --script … --at 2`. `stop` is gone from `rv keys r-stop`, and
  `rv text r-stop card` lists the Q1 roadmap meeting as `now · 14 min · Writing notes…`.
- **Other recording states.** These scenes show states that can't be reached by input alone:
  `live` (rough live transcript), `no-mic`, `interrupted`, `working`, `failed`, `notes-failed`
  and `offer` (the offer to record).
- **Real capture.** This can't be done in the sandbox: `rv cli record` fails with
  `connecting to PipeWire (is it running?): Creation failed`. With the user's OK, run
  `scripts/real-test.sh` from the desktop session. It records silently from a temporary null
  sink, tests both capture backends and the playback, then writes up a real meeting against local
  stand-ins. Its exit code and output are the proof. Copy the output into the evidence folder.

## Gotchas

- A scene's recording is made up. It proves the window's start/stop flow and the pad, not that
  audio was captured. Name real capture as unverified unless `scripts/real-test.sh` ran.
- This Linux box has no microphone plugged in. Never `pw-play --target` a source or a virtual
  source: the stream falls back to the default sink and plays out loud. `scripts/real-test.sh`
  only plays into its null sink.
- macOS capture (Core Audio, the system audio permission, the menu bar item) runs only on the
  user's Mac. Type-check with `scripts/check-macos.sh` and ask the user to try it. Don't run
  audio on the Mac over ssh: it plays out loud.
- The real app is single-instance through its control socket. `runola --toggle` outside the
  sandbox would start or stop the **user's** recording. Only run hotkey commands with
  `rv cli`, where no Runola answers.
