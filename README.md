<img src="assets/icon.svg" width="64" height="64" alt="">

# Runola

Created in [T3 Code](https://t3.codes).

A local-first meeting recorder: jot notes during a call, get finished notes after.

![Runola after a meeting](docs/screenshots/after-light.png)

## Layout

- `crates/runola-core`: capture, storage, transcription and notes. No UI.
- `crates/runola`: the app, drawn with Rune in the same design system as Mrow.
- `crates/runola-cli`: the command line and the MCP server, which the app runs as `runola <command>`.
- `docs/`: the UI direction and screenshots.
- `web/`: the website and download page, at <https://runola.wania.app>.

## Build

Linux needs the PipeWire and Opus development packages (`pipewire`, `opus` and `clang` on Arch),
and CMake with a C++ compiler for the on-device engine. `mise install` fetches CMake; to build
without that engine, pass `--no-default-features` for `runola-core`.

```sh
cargo build
cargo test
```

## Install

From a checkout, on Linux or macOS 27 or later:

```sh
scripts/install.sh    # builds what this checkout holds and installs it
```

That is a release build of whatever is checked out, so `git pull` first for the latest. On
Linux it puts the app, `runola-cli`, a desktop entry and an icon into `~/.local`; on macOS it
builds `Runola.app`, signs it ad hoc and puts it in `~/Applications`. macOS needs CMake first
(`brew install cmake`, or `mise install`).

On a Mac the first recording asks for the microphone and for system audio recording. Runola
has to run as the app bundle for macOS to ask at all, so use the script rather than `cargo run`.
If system audio isn't allowed, only your side is recorded, and after five seconds the recording
says so and where to turn it on: System Settings → Privacy & Security → Screen & System Audio
Recording, then quit and reopen Runola.
The menu bar item has the same commands as the Linux tray. Runola offers to record when a
meeting app opens the microphone. On macOS the first offer asks to send notifications. On
Linux the offer uses your desktop’s notification service. Press **Record** to start recording or
click the notification itself to open Runola.

### Without building

`scripts/get.sh` installs the latest published release instead, checked against its SHA-256.
The website serves it:

```sh
curl -fsSL https://runola.wania.app/install.sh | bash
```

It downloads from https://runola.wania.app/releases/, the website's copy of the latest
release, so it works while the repository is private.

### Updates

An installed release keeps itself up to date: a little after it starts, and every few hours
after, it looks for a newer version on the website, downloads it in the background, and offers
**Restart to Update** in the sidebar, the tray or menu bar menu, and Settings → Updates (which
also has Check Now, and the switch to stop looking by itself). It never restarts mid-recording.
`runola update` does the same from a terminal (`--check` only says whether there's one).

Each version's manifest is signed by the release workflow, and Runola checks it against the
public key it was built with (`crates/runola-core/update-key.hex`) before trusting the archive's
checksum. A build from a checkout (`scripts/install.sh`, `cargo run`) doesn't update itself:
`git pull` and install again.

## Releasing

`scripts/release.sh` starts the Release workflow on GitHub Actions (`patch` by default, or
`minor`, `major`, or an exact version). It builds macOS (Apple silicon) and Linux (x86_64) with
`scripts/package.sh`, and only if both pass does it bump the version, tag, and publish the
archives with a `latest.json` on GitHub. Then `scripts/mirror-release.sh` copies them into the
`runola-releases` R2 bucket, which the website serves at `/releases/` and `get.sh` installs
from. It runs on your machine, with your `gh` and `wrangler` logins, because the repository has
no Cloudflare token. Nothing runs on push or merge.

Last, `scripts/site-release.sh` deploys the website from the new tag, then has Claude Code
(`claude -p`) read what changed since the previous release and check the site's copy and this
README against it. If anything is out of date it opens a pull request with the fixes; once that
is merged, `scripts/site-release.sh --deploy-master` puts it live. Without `claude` installed,
or with `SITE_COPY=0`, it only deploys. After a deploy, `scripts/site-smoke.sh` checks that
every page in the sitemap, the installer, the social card, `robots.txt`, `/assistants.md` and
every release-note image answer 200 with the right content type.

The Mac app is signed with a Developer ID, notarized and stapled by the private action
[`ZainW/macos-sign`](https://github.com/ZainW/macos-sign), with the same certificate as Mdow. It
reads five repository secrets: `CSC_LINK` (the `.p12`, base64), `CSC_KEY_PASSWORD`, `APPLE_ID`,
`APPLE_APP_SPECIFIC_PASSWORD` and `APPLE_TEAM_ID`, and a release fails without them. Its
`bin/sign.sh` signs a local build on a Mac the same way.

The Mac download is `runola-macos-aarch64.dmg`, for Apple silicon only: the release checks
every executable in it is arm64. The app is signed and notarized first, then
`scripts/make-dmg.sh` packs it beside an Applications shortcut, and the disk image is signed and
notarized too. Linux is a `.tar.gz`.

Update signing: the publish job signs `latest.json` with the Ed25519 key in the
`UPDATE_SIGNING_KEY` repository secret, and refuses to publish if it doesn't match
`crates/runola-core/update-key.hex`. `scripts/mirror-release.sh` copies the signed manifest and
its `.sig` beside the archives on the website, where installed copies read them. To rotate the
key, ship a release built with the new public key while the old secret is still in place, then
swap the secret; changing one without the other strands every installed copy.

## What is recorded

Two tracks, kept apart so Runola knows you from everyone else:

- **Me**: one microphone, chosen in Settings (or the system's default). If the chosen one is
  unplugged, the default is used and the meeting says so.
- **Everyone else**: whatever the computer plays, on any output. On Linux that is the default
  output's monitor in PipeWire; on macOS it is a system audio tap.

`runola microphones` lists the microphones and their ids.

### Importing a recording

A recording made elsewhere (a Zoom or Meet download, a voice memo, the sound of a video) can
become a meeting too: **Import recording…** under New meeting (Ctrl+O, ⌘O on a Mac), a file
dropped on the window, or `runola import <file> [--title …] [--template …]`. It reads M4A, MP3,
WAV, FLAC, Ogg, Opus, WebM, MP4 and MOV, in Rust, with no ffmpeg. The sound is copied into the
meeting's folder as one track; the file itself is never changed or moved. The meeting is named
from the file name, starts when the file says it was made (or else when it was last changed),
and is then written up like any other. With no microphone of yours in it, the speakers are told
apart but nobody is "Me". A file that can't be read leaves nothing in the library. Dropping a
file doesn't work under Wayland yet: the windowing library doesn't report file drags there.

## Where your audio goes

Transcription has two engines. A walkthrough on first launch asks which (Settings →
Transcription runs it again):

- **On this computer** (the default): Sortformer for the speakers and, for the words, Parakeet
  (25 European languages), Cohere Transcribe 2 (14 languages, the fewest mistakes, about three
  times slower than Parakeet) or Cohere Transcribe 2 Nano (the same 14 languages, the smallest and
  fastest), through transcribe.cpp. All three find the language by themselves; with the Cohere
  models you can also pick it. Nothing is uploaded. The first meeting downloads the models into
  your data folder (`~/.local/share/runola/models`, or
  `~/Library/Application Support/runola/models` on macOS): about 880 MB with Parakeet, 670 MB
  with Nano, 2.5 GB with Transcribe 2. It tells at most four voices apart.
- **Soniox**: each recording is uploaded when the call ends, transcribed, and deleted there.
  Fast, and it tells many speakers apart. It is used only once chosen and given a key.

Either way your microphone is "Me" and everyone else comes from the system audio.

With the engine on this computer, Settings → Transcription can also show a rough transcript
during the call, heard by Parakeet in short pieces. It is only shown, never saved or sent: the
transcript made after the call replaces it, and the notes are written from that one.

## Who writes the notes

Notes are written from text only, your notes and the transcript, by one of these, chosen in
the first-run walkthrough, in Settings → Notes, or with `runola setup`:

- **A plan you already pay for**: ChatGPT, Claude, Cursor or GitHub Copilot, through that plan's
  own app (Codex, Claude Code, Cursor's agent, Copilot CLI), signed in as you always sign in.
  Runola runs the app with no tools, in an empty folder of its own, and reads the answer; it never
  sees a password or token. The walkthrough finds the apps installed here, checks you're signed
  in, picks a plan you're signed in to ahead of OpenCode, recommends a model for notes (the plan's everyday model for ChatGPT, Sonnet for Claude,
  Grok 4.7 at medium effort for Cursor, Auto for Copilot), and can try it. It counts toward your
  plan's usage.
- **OpenCode on this computer**: the OpenCode you already run, with any model it is signed in
  to. Runola never starts it; it finds the running one and asks it. With nothing else set up
  and OpenCode running, this is the default, and needs no key.
- **LM Studio** or **Ollama**: a model server on this computer, so nothing leaves it. No key.
  Settings lists the models it has, and warns when one reads too little for a long meeting.
- **OpenCode Zen**, **OpenCode Go**, or any other OpenAI-compatible endpoint, with a key.

A transcript longer than the model reads is written up in parts, then put together. Notes can
be written for a kind of meeting (1:1, standup, interview, customer call, lecture), in Settings
for all meetings, from a meeting's More menu for one, or with `runola write-up --template
standup`. Your own kinds are Markdown files in `~/.config/runola/templates/`, whose text is
added to the instructions. More in [docs/notes.md](docs/notes.md).

## The app

```sh
cargo run -p runola        # your library, recording for real
```

The first launch walks through choosing where meetings are kept, the transcription engine and
who writes the notes; change them in Settings (Ctrl+,), or use the environment variables below.
A meeting that fails to write up keeps its recording and can be retried. ⌘K (Ctrl+K on Linux)
finds meetings, runs commands and asks the notes model about them.
The window comes back at the size you left it, with the sidebar and transcript as they were
and the meeting you had open. Menus are drawn in the window on Linux.

⇧⌘M (Ctrl+Shift+M) while recording marks the moment in your notes, `[13:32] `, to come back to.
The notes are written with what was said around it in mind, and afterwards the time in My notes
goes to that moment in the transcript. ⌘F (Ctrl+F) finds words in the transcript of the meeting
you are reading, or filters the list when no meeting with a transcript is open; ⇧⌘F always
filters the list. `?`, or **Keyboard shortcuts** in ⌘K, lists every key.

A write-up can be stopped, from the Stop button on the meeting's page or from ⌘K. The recording
is kept, and so are the notes you had: stopping **Write up again** leaves them as they were.

If a recording runs into trouble while Runola isn't in front (the disk fills, the microphone is
unplugged, the call isn't heard), it posts a notification.

Notes you typed that the disk won't take are kept on the page, with the reason and a **Try
again** button, until they can be saved. Settings → Experimental also has **Spellcheck in your
notes**, off by default: it marks misspelt words in the notepad during a call, in the language of
your system, with the system's dictionaries (hunspell on Linux, so one must be installed).

Recordings are kept forever unless Settings → Recording (or `runola setup --keep-audio 30d`)
says 90, 30 or 7 days. After that the running Runola deletes a meeting's audio and keeps its
transcript, notes and details; it checks when it starts and every few hours. Audio is never
deleted from a meeting not yet written up, one whose write-up failed, one being recorded or
worked on, one kept from assistants, or one whose recording is kept: **Keep This Recording** in
the meeting's More menu, or `runola keep <meeting>` (`runola keep <meeting> --off` lets it follow
the setting again). A kept recording shows a "Recording kept" chip on its page when a period is
set. An imported one counts from when it was imported. Older versions of Runola don't know about a per-meeting keep and can drop
it when they rewrite the meeting.
Settings asks before a shorter time deletes anything, and shows how much room the meetings
folder takes. The same page turns off the offer to record when a call starts
(`runola setup --offer-to-record off`).

### Action items and people

Both pages are experimental, and off until turned on in Settings → Experimental, one switch
each. With action items off, a meeting's notes show their Action items section as plain notes,
and People leaves out open items. `runola todo` works either way.

Above the meetings in the sidebar, **Action items** collects the `## Action items` section of
every meeting's notes, open ones first, newest meeting first, with a box to tick each off (the
same box is in the meeting's notes). Ticks are kept beside the notes in `action-items.json`, and
follow their item by its words when the notes are written again. **Mine** keeps the ones for
"Me", "You" or your name; **Copy open items** copies them as a Markdown checklist.

**People** lists everyone you named in a meeting, each with their meetings and open action
items. Renaming someone there renames them in every meeting they were in, after saying how many;
renaming "Dana" to "Dana K." puts the two together. Only names count: voices aren't matched
across meetings. A tick, a rename or a move to the trash can be undone from the message that
says it was done (or ⌘Z / Ctrl+Z while it shows).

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

`scripts/check-macos.sh` type-checks the macOS build from Linux.

### Benchmarks

`crates/runola-cli/examples/bench.rs` makes a library of 600 hour-long meetings in a temporary
folder and times the core, the command line and an MCP session against it:

```sh
cargo build --release -p runola -p runola-cli --bins
cargo run --release -p runola-cli --example bench -- --meetings 600
```

`--make <dir>` only writes the library, to time the window's first search against it:
`RUNOLA_LIBRARY=<dir> cargo test --release -p runola -- --ignored --nocapture first_search`.

`scripts/real-test.sh` runs what unit tests can't: playback and capture through real PipeWire
(into a temporary null sink, so nothing is audible), the whole recording-to-notes path against
local stand-ins for Soniox and the notes model, the on-device engine on real speech, and the
tray icon.

## From a terminal

The app is also the command line: `runola <command>`. `runola help` lists the commands, and
`runola setup` walks through setting up in a terminal.

```sh
runola record "Weekly sync"    # Ctrl-C stops; the notes follow
runola import ~/Downloads/zoom_0.mp4  # a recording made elsewhere, written up the same way
runola show                    # the latest meeting's notes and transcript
runola search pricing          # titles, notes and what was said
runola todo                    # open action items from every meeting (--all, --done, --mine)
runola ask "what did we agree on pricing?"  # the notes model answers, citing meetings
runola export last -o notes.md # notes as Markdown (--format txt|json, --transcript)
runola export last --clean      # a recap to paste: plain text, no times, no bold, no transcript
runola speaker last s1 Priya   # name a voice
runola keep last               # keep this recording, whatever Settings says (--off lets it go)
runola trash last              # asks first, then moves the meeting to the system trash
runola doctor                  # check everything, and say how to fix what won't work
runola doctor --json           # the same checks as JSON, for scripts
```

A meeting is `last`, its id, its folder name, or part of the folder name. Reading commands
take `--json`. `runola trash <meeting>` asks first and moves the meeting to the system trash;
`--yes` skips the question, and it refuses a meeting being recorded, edited, played or written
up. `runola keep <meeting>` keeps a recording whatever Settings says (`--off` lets it follow
Settings again). While Runola runs, recording and writing up happen in it, so the window shows
them; on a machine with no desktop, `runola record` records by itself. Keys come from
`runola keys set soniox` (typed or piped, never an argument) or the environment, which wins:

```sh
export SONIOX_API_KEY=…      # transcription
export OPENCODE_API_KEY=…    # notes, through OpenCode Zen or Go
```

Saved keys go in the system keyring (the Secret Service on Linux, the Keychain on macOS), never
the settings file. Keys an older Runola left in the file move there the first time it is read.
Where there is no keyring (a headless Linux box, or `RUNOLA_KEYRING=off`) they stay in the
settings file, which only you can read, and `runola doctor` says so.

`runola-cli` is the old name for the same commands and goes away in the next release.

### In the background

Settings → Command line (or `runola autostart on`) starts Runola at login with no window,
so hotkeys and assistants always find it. `runola cli install` links `runola` into
`~/.local/bin` where the installer hasn't. Both are off unless you turn them on.

## Assistants

Claude Code, Claude Desktop, Codex, Cursor, VS Code and OpenCode can read your meetings
through Runola's MCP server, `runola mcp`. It runs on this computer over stdin and stdout: no
port, no account, no server in between. It is off until you turn it on:

```sh
runola assistants connect          # finds the assistants here, shows the change, asks first
runola assistants access read,edit # what they may do: read, edit, write_up, record
runola assistants log              # what they did: tools and meetings, never the contents
runola assistants off              # stop them all at once
```

Or Settings → Assistants. Connected assistants may only read until you allow more, and never
delete, hear audio, see file paths or read keys. They can search meetings, read notes and
transcripts, and list action items with who owns each and whether it is ticked off. Recording by
an assistant only happens through the running Runola, which shows who started it. *Keep from
Assistants* in a meeting's More menu (`runola hide`) leaves it out of everything they see. The
design is in
[docs/assistants-and-cli.md](docs/assistants-and-cli.md).

Meetings are plain folders under `~/Documents/Runola`, or the folder chosen on first launch or
in Settings → Recording. Settings live in
`~/.config/runola/config.toml`:

```toml
[capture]
keep_audio = "30d"                     # or "forever" (the default), "90d", "7d"

[stt.soniox]
language_hints = ["en"]

[notes]
provider = "endpoint"                  # or "opencode": the OpenCode running here; or "plan",
                                       # with plan = "chatgpt" | "claude" | "cursor" | "copilot"
                                       # and plan_model = "sonnet", say
base_url = "http://localhost:1234/v1"  # LM Studio; Ollama is http://localhost:11434/v1
model = "qwen3-8b"
template = "standup"
```
