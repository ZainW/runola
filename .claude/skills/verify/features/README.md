# Runola verification map

This folder is the maintained source for verifying what a Runola user can do. Read this index
before driving the app, then use the matching feature file as the recipe. Commands use `rv`,
short for `.claude/skills/verify/scripts/rv` run from the repo root (see `../SKILL.md`).

## Baseline preconditions

- `rv build` has run since the last source change, and `rv doctor` reports no `fix` line.
- For CLI and MCP journeys: `rv up` has seeded the sandbox with **Pricing call**, **Design
  crit** and **Weekly sync**, each with notes, a transcript with `s1` named Priya, and action
  items. Assistants are off.
- For window journeys: no sandbox needed. Scenes start from made-up meetings. The `home` scene
  lists **Q1 roadmap review and pricing follow-up…** (key `roadmap`), **1:1 Dana** (`dana`),
  **Design crit: onboarding empty states** (`crit`), **Hamburg pilot kickoff** (`kickoff`),
  **Retro: checkout incident** (`retro`), **Standup** (`standup`) and others.
- Never drive the user's own Runola, library or settings. Every `rv` command is sandboxed.

## Driving conventions

- Start each recipe from the baseline. A recipe that changes the sandbox says so. Run `rv down`
  and `rv up` before a recipe that needs the seed untouched.
- Find controls with `rv keys LABEL` on a capture of the starting scene, and tap them by `key`.
  Use coordinates only to reproduce where a user clicked.
- Keep commands and quoted names exactly as written.
- Save each script as `target/verify/evidence/LABEL.json` next to its capture.

## Proof and skip reporting

- Window proof: a capture of the starting scene and of the scripted end state (PNG and tree),
  plus the tree lines that changed.
- CLI and MCP proof: the `session.log` entries (command, output, exit code), plus a second read
  of any change, from another command or from the files in `target/verify/sandbox/library/`.
- A scene proves the window on made-up data only. Report engine, storage and audio behaviour
  through the CLI, MCP or `scripts/real-test.sh`, or name it as unverified.
- Report a path you couldn't drive (no display, no microphone, macOS only) with the command you
  tried and what was missing. Don't count it as verified through another path.

## Feature entry contract

Each feature file starts with an H1 title and a paragraph on what the user sees. Then come
exactly four H2 sections, in this order: `Sub-features` (short IDs, one line each), `How to get
to it (user POV)` (every entry point), `Driving it with rv` (starting with `Preconditions:`,
then labelled bullets, each pairing a user action with an exact command and the result to
observe), and `Gotchas`.

## Features

- [Search](./search.md): the Ctrl+K palette, the sidebar filter, `runola search`, and the MCP
  `search_meetings` tool.
- [Meetings and notes](./meetings-and-notes.md): opening a meeting, reading its notes and
  transcript, retitling it, naming speakers, and action items.
- [Assistants](./assistants.md): the Settings → Assistants switch and access, `runola
  assistants`, and what the MCP server allows.
- [Recording](./recording.md): starting and stopping from the window, jotting notes while
  recording, and the real capture tests.
