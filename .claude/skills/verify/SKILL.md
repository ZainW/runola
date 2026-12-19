---
name: verify
description: Drive Runola (the Rune desktop meeting recorder, its `runola` CLI and its MCP server) the way a user does and capture proof. Headless scenes with scripted clicks and typing for the window, and a sandboxed library for the CLI and MCP. Use it to confirm a change works in the real app, to reproduce "I click X and nothing happens", or before saying any UI, CLI or assistant behaviour is fixed.
---

# Verify Runola

Runola has three surfaces. All three run from this checkout's debug build:

| Surface | What the user touches | How an agent drives it |
| --- | --- | --- |
| Window (primary) | The Rune app: sidebar, meeting page, search palette, Settings | Headless **scenes**: made-up meetings, input replayed from a JSON script, then a PNG and an element tree |
| CLI | `runola <command>` (`runola-cli` is the same binary minus the window) | `rv cli …` against a **sandbox** library seeded with three meetings |
| MCP | What Claude Code, Cursor and others call | `rv mcp …`: JSON-RPC over stdio, in the same sandbox |

The agent's shell has no display (`WAYLAND_DISPLAY` is unset), so the real window can't open
here, and `runola` with no flags refuses to start. Do not point it at the user's Wayland socket:
that window would land on the user's desktop and could fight their running Runola for the
microphone. Headless scenes are how this skill drives the window. They run the real view, input
and app state code, but on made-up meetings (`crates/runola/src/fixtures.rs`). They never touch
the disk, the engine or audio. To prove behaviour against real files, use the CLI or MCP in the
sandbox, or `scripts/real-test.sh` for capture and playback (see
[features/recording.md](features/recording.md)). macOS-only paths (menu bar item, login item,
Core Audio) need the user's Mac: say so instead of claiming them.

Everything goes through one helper, `.claude/skills/verify/scripts/rv` (run from the repo root;
`rv help` lists it). The examples below use `rv` for that path.

## Launch

```sh
.claude/skills/verify/scripts/rv build    # cargo build -p runola -p runola-cli, plus the seed helper
.claude/skills/verify/scripts/rv up       # sandbox at target/verify/sandbox, seeded
```

A fresh checkout's first build takes about two minutes, and later builds are incremental. It needs
CMake (`mise install`) for the local transcription engine; `.cargo/config.toml` already turns off
the system BLAS that breaks its link step on this machine.

`rv up` makes `target/verify/sandbox/{home,config,state,data,cache,run,library}` and runs
`crates/runola-cli/examples/seed.rs`, which writes three finished meetings: **Pricing call**
(Mon 16 Nov 15:00), **Design crit** (Tue 17 Nov 10:30) and **Weekly sync** (Wed 18 Nov 09:00).
Each has notes, a short transcript (three lines in Pricing call, two in the others) with speaker `s1` named Priya, and action items. It
prints `seeded 3 meetings in …`. That line, followed by `rv doctor` passing, means the sandbox
is ready. Every sandboxed command runs under `env -i` with `HOME`, every `XDG_*` folder,
`RUNOLA_LIBRARY` and `RUNOLA_KEYRING=off` pointed into the sandbox. It cannot read the user's
meetings, settings or keyring, or reach their running Runola through the control socket
(`$XDG_RUNTIME_DIR/runola/runola.sock`). The fresh sandbox has **assistants off** and no API keys, just
as a new user does.

Headless scenes need no sandbox and no launch. Each `rv scene` is its own process, which draws,
replays its script, writes its files and exits within about a second. `rv` still runs them under
the sandbox environment.

`rv up` refuses if a sandbox already exists, since another agent may be driving it. For a second
run alongside, give it its own folder: `VERIFY_DIR=$PWD/target/verify-2 rv up` (set `VERIFY_DIR`
on every `rv` call of that run).

## Doctor

```sh
rv doctor
```

Read-only. It checks that the three binaries exist, that the app is newer than every `.rs` file
under `crates/` (otherwise you are driving stale code: `rv build`), that `runola-cli --version`
matches `Cargo.toml`, and that the CLI reads the sandbox library and sees its meetings. It exits
non-zero on any `fix` line. Run it first, and again whenever a result looks wrong.

## Drive

### The window: headless scenes

```sh
rv scene SCENE LABEL [--script FILE.json] [--at SECONDS] [--theme dark] [--size WxH]
```

This writes `LABEL.png` (at 2x) and `LABEL.tree` (JSON: every element's `path`, `key`, `role`,
`label`, `text`, `rect` in points, `focused`, `opacity`) into the evidence folder, and prints the
PNG's path. The defaults are 1240x820 and the light theme. `--at` is the moment captured; put it
after the script's last event plus any animation (about a second). `target/debug/runola
--list-scenes` lists the scenes. Start from the one nearest the state the user describes: `home`,
`after` (a finished meeting), `during` (recording), `settings`, `settings-assistants`,
`palette`, `onboarding`, and so on.

Read a tree with:

```sh
rv keys LABEL               # role, key and label of every control: what you can tap
rv text LABEL [PATH-REGEX]  # the text drawn, e.g. rv text LABEL palette
rv field LABEL KEY          # one element's text, e.g. rv field LABEL title (the open meeting)
```

A script is a JSON array of events, timed in seconds:

```json
[
  {"t": 0.3, "key": "find"},
  {"t": 0.8, "type": "type", "text": "pricing"},
  {"t": 1.6, "type": "key", "name": "Enter"},
  {"t": 2.0, "type": "key", "name": "k", "cmd": true},
  {"t": 2.5, "x": 825, "y": 212}
]
```

- `{"key": K}` taps the centre of the element with that key. Prefer keys, found with `rv keys` on
  a capture of the starting scene. Stable ones include `find`, `new-meeting`, `import-recording`,
  `settings`, `home-start`, `stop`, `pad` (your notes), `title`, `edit-notes`, `copy`,
  `transcript-toggle`, the meeting rows (`roadmap`, `kickoff`, `crit`…), the Settings tabs
  `settings-nav-<Name>` and the switches (`assistants-on`, `access-edit`…).
- `{"x":…, "y":…}` taps a point, in points. Use it only to reproduce exactly where the user
  clicked. A tap on a switch's knob can behave differently from one on its row's centre, and
  the knob is what the user hits.
- `"type": "type"` types into the focused field. `"type": "key"` presses a named key (`Enter`,
  `Escape`, `Tab`, `ArrowDown`…). Add `"cmd": true` for the app's Ctrl/Cmd shortcuts: Ctrl+K
  search, Ctrl+N new meeting, Ctrl+E edit notes. Don't use `{"shortcut": …}` events: they need a
  registered global shortcut and die with "unknown shortcut registration".
- Also available: `"type": "drag"` with `dx`/`dy`, `"type": "wheel"`, `{"paste": "text"}`, and
  `"button": "secondary"` for a right click.
- A menu (More, a picker in Settings) is drawn in the window on Linux, so drive it as the
  user does: tap the control, then tap a row by its key, `menu-item-<id>` (`rv keys` lists
  them as `menuitem`), or press `ArrowDown`, `Enter`, `Escape`. Don't use
  `{"type": "menu-pick"}` or `"menu-cancel"`: they answer Rune's queue directly and skip the
  drawn menu, so the action runs but the menu stays on screen and nothing about the menu
  itself is proved. The scenes `menu-more`, `menu-model` and `menu-template` start with one
  open. On a Mac these are native menus, which no scene shows.

Rune's own complaints about the run print as lines starting `rune:` (for example "an item has an
empty id"). `rv scene` keeps them on screen. When a tap seems to do nothing, read them first.

### The CLI

```sh
rv cli list
rv cli show "Pricing call" --notes
rv cli title "Pricing call" Pricing review
```

This runs `runola-cli` in the sandbox, and each call and its output (with its exit code) is added
to `session.log`. A meeting can be named as `last`, by its id, by its folder name, or by part of
the folder name. Commands that need things the sandbox doesn't have, and what happens:

- `record`, `microphones`, `setup`: no PipeWire in the sandbox, so they fail with
  "connecting to PipeWire … Creation failed". `start` and `toggle` try to start the app and fail
  with "Runola couldn't start here … It needs a desktop session". Use the scenes, or
  `scripts/real-test.sh`.
- `ask`, `rewrite-notes`: these need the notes model, and the sandbox has no key ("The notes
  model needs an API key…"). Don't paste the user's real keys in.
- `transcribe`, `import`: **don't run them in the sandbox.** They first download the local
  models (about 880 MB) into it, and only then fail, since the seeded meetings have no audio
  ("both tracks are silent"). `write-up` on a seeded meeting has nothing left to do and prints
  its notes. `scripts/real-test.sh` covers transcription and the write-up against local
  stand-ins.
- `stop` says "Runola isn't running". `open` tries to start the app, which can't open a window
  here ("It needs a desktop session").
- `cli install`, `autostart`, `assistants connect`: these write into the sandbox's `HOME` and
  `XDG_CONFIG_HOME`, never the real ones. On a Mac, `autostart` is a real login item: don't run
  it there.

### MCP

```sh
rv cli assistants on                        # off in a fresh sandbox, as for a new user
rv cli assistants access read,edit          # what assistants may do; read is the default
rv mcp list                                 # tool names and their arguments
rv mcp call search_meetings '{"query":"saml"}'
rv mcp call retitle_meeting '{"meeting":"Design crit","title":"Design review"}'
```

`rv mcp` initializes a session, makes one request and prints the result's text, with
`isError: true` first when the tool refused. The tools listed depend on access: `read` gives
`runola_status`, `list_meetings`, `list_action_items`, `search_meetings`, `read_meeting` and
`read_transcript`. `list_action_items` lists the action items from finished notes with their
ticks. `edit` adds `rename_speaker` and `retitle_meeting`, `write_up` adds `write_up_meeting`
and `rewrite_notes`, and `record` adds the recording tools. Every call, including refused ones,
shows up in `rv cli assistants log`.

## Evidence

Everything goes to `target/verify/evidence/` (or `$VERIFY_DIR/evidence/`), which survives
`rv down`:

- `LABEL.png` and `LABEL.tree` for each scene. Keep the script next to them as `LABEL.json`.
- `session.log`: every `rv cli`, `rv mcp` and `rv scene` call, with its output and exit code.

Proof standards:

- **Drive the user's path.** Tap the control the user taps, use the key or shortcut they use, or
  type the command they type. Don't set state by editing files or calling internals. The seed
  helper is the one exception, and it only sets up the starting state.
- **Capture before and after.** Snap the starting scene (no script) as well as the scripted end
  state, and diff the trees (`diff <(rv text before) <(rv text after)`). Switches carry no on/off
  state in the tree. Prove a toggle by the text that changes with it, such as "Off. Nothing can
  reach your meetings." under `assistants-on`.
- **Check side effects in a second view.** After a CLI or MCP change, read it back another way:
  `rv cli list` or `rv cli show`, and the files themselves (the meeting's folder name,
  `meeting.json`, `notes.md`, `enhanced.md`, `transcript.json` under
  `target/verify/sandbox/library/`). Do this before `rv down`, since the sandbox goes with it;
  copy what matters into the evidence folder.
- **Name what a scene can't prove.** A scene proves the window's behaviour on made-up data. If
  the change also touches the engine, storage or audio, prove that part through the CLI, MCP or
  `scripts/real-test.sh`. Otherwise report it as unverified and say what would cover it.
- **No stand-ins beyond the existing ones.** The made-up meetings in scenes and the local Soniox
  and notes-model stand-ins in `scripts/real-test.sh` are the only mocks. Never put real API keys
  into the sandbox.

## Cleanup

```sh
rv down     # removes target/verify/sandbox (or $VERIFY_DIR/sandbox); keeps the evidence
```

Scenes exit by themselves, and no server runs, so there is nothing to kill. If you started
anything else (a `runola service` in the sandbox, say), stop it by the PID you got when you
started it, never with `pkill runola`, which would kill the user's own Runola. Remove old
evidence by hand (`rm -r target/verify/evidence`) only when the user no longer needs it.

## Helpers

- `.claude/skills/verify/scripts/rv`: every command above. Run `rv help` for the list.
- `crates/runola-cli/examples/seed.rs`: the seeded library. Run it with
  `target/debug/examples/seed <empty folder>`. It refuses a folder that already has meetings.
- `scripts/real-test.sh`: real PipeWire capture, playback and the end-to-end write-up, recorded
  silently from a temporary null sink. It needs the desktop session's PipeWire and runs outside
  the sandbox. Ask before running it: it takes minutes and loads PipeWire modules.

The feature map, one recipe per feature, is in [features/README.md](features/README.md).
