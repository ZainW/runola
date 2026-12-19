# Recording

The user starts a recording from the home page, the New meeting button, a hotkey, the tray or
the menu bar, and jots notes in the pad while the meeting runs. **Stop and write notes** ends the
recording, and the meeting moves to "Writing notes…" until the write-up is done. Capture records
the microphone and the system audio as two tracks.

## Sub-features

- `start`: **Start recording** on the home page opens a live meeting with a pad, meters and a timer.
- `pad`: what the user types in **Your notes** during the call is kept as their notes.
- `mark-moment`: **Mark moment** (Ctrl+Shift+M) writes the time so far, `[13:32] `, at the start of
  a new line of the pad and leaves the caret after it. In My notes afterwards, such a line shows
  the time in front, and pressing it goes to that moment in the transcript.
- `mark-scenes`: scene `marking` is the pad with a marker, `marked` is My notes afterwards with
  markers (`rv keys marked` lists `mine-1-at`, "Go to 13:32"; a time past the recording's end
  stays text). Ctrl+Shift+M does nothing with a menu, a sheet, the palette, the title or the
  filter holding the keyboard: with `during`, right-click `roadmap` first and the pad is unchanged.
- `notes-unsaved`: scene `notes-unsaved` shows the amber line "Your notes couldn't be saved:
  …" above the meeting's header, with **Try again**, **Copy notes** and **Discard…**
  (`rv keys notes-unsaved` lists them). `notes-unsaved-trying` is a try under way,
  `notes-unsaved-gone` the meeting whose folder is gone (**Save as a new meeting** in place of
  Try again), `home-unsaved` the row Home shows for notes recovered at launch, and
  `confirm-unsaved-trash` the question before trashing a meeting that has them. Recording
  something new is never held up by another meeting's unsaved notes. The real thing needs a
  folder that stops taking writes, which the unit tests in `crates/runola/src/app.rs` make
  (search them for `unsaved`); a scene can't.
- `spellcheck`: off until Settings → Experimental → **Spellcheck in your notes** (scene
  `pad-spelling` has it on). Markers show only with a dictionary: run the scene with
  `DICPATH=<folder with en_US.aff and en_US.dic>`. Without one there are no markers and no error.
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

## System audio on the Mac

macOS records system audio from a Core Audio tap on everything every app plays
(`crates/runola-core/src/capture/tap.rs`), not from the default output. Tapping the output
recorded nothing through a Bluetooth headset or AirPods (a microphone as well as an output),
or once a call moved to another output. Keep it that way. Three checks cover it:

- **CI, every pull request.** The `macos` job runs
  `the_system_audio_tap_and_its_device_are_made_and_taken_down`. It makes the tap, waits for
  its device to be listed (Core Audio lists a new device a moment later), checks it is an input,
  and checks it is gone afterwards. CI can't open it: macOS asks there for a permission nobody
  gives, stalls ten minutes and fails with "Unknown property". So this proves the plumbing, not
  the stream or the sound.
- **Anywhere.** `system_audio_that_never_arrives_is_said_to_be_refused_until_it_comes` checks
  the "macOS isn't letting Runola hear system audio" notice: it appears 5 seconds into a
  recording whose tap has sent nothing, and goes once audio comes. On Linux, run it with
  `cargo test -p runola-core --lib --no-default-features --features cpal-backend capture::platform`.
- **The real thing, on the user's Mac.** Ask first: it plays a quiet tone out loud for three
  seconds. From Terminal on the Mac (not over ssh, where macOS hands the tap nothing), in a
  checkout with `mise install` done for CMake:

  ```sh
  cargo test -p runola-core --no-default-features --lib -- --ignored --nocapture the_mac_records_what_another_app_plays
  ```

  `afplay` plays the tone from another process, since Runola leaves its own playback out.
  The test passes when the system audio track heard it. Terminal needs the microphone and
  System Settings → Privacy & Security → Screen & System Audio Recording. Without the latter it
  fails on the refusal notice, which is the notice working. To check a headset, run it with
  AirPods connected as the output.

Over ssh to the Mac, the plumbing test above runs and passes, but don't treat silence there as
a bug.

## Gotchas

- A scene's recording is made up. It proves the window's start/stop flow and the pad, not that
  audio was captured. Name real capture as unverified unless `scripts/real-test.sh` ran.
- This Linux box has no microphone plugged in. Never `pw-play --target` a source or a virtual
  source: the stream falls back to the default sink and plays out loud. `scripts/real-test.sh`
  only plays into its null sink.
- macOS capture (Core Audio, the system audio permission, the menu bar item) runs only on the
  user's Mac. Type-check with `scripts/check-macos.sh`, and for system audio use the checks in
  "System audio on the Mac" above. Don't run
  audio on the Mac over ssh: it plays out loud.
- The real app is single-instance through its control socket. `runola --toggle` outside the
  sandbox would start or stop the **user's** recording. Only run hotkey commands with
  `rv cli`, where no Runola answers.
