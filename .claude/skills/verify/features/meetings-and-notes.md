# Meetings and notes

A finished meeting has a title, the notes Runola wrote up, the notes you jotted, a transcript
with named speakers, and action items. The user opens it from the sidebar to read it, copies the
notes, edits them, renames the meeting and names speakers. The same reading and renaming works
from the terminal.

## Sub-features

- `open-meeting`: tapping a sidebar row opens that meeting's page.
- `read-notes`: the page shows the written-up notes, the **My notes** tab and the transcript.
- `edit-notes`: **Edit** (Ctrl+E) opens the written-up notes for editing.
- `cli-list-show`: `runola list` and `runola show` print meetings, notes and transcripts.
- `retitle`: `runola title` (or MCP `retitle_meeting`) renames a meeting and its folder.
- `speaker-name`: `runola speaker` (or MCP `rename_speaker`) names a speaker throughout the transcript.
- `keep-recording`: **Keep This Recording** in the More menu (a separator after Notes For…), or
  "Keep this recording" / "Let this recording expire" in ⌘K. Scene `kept-recording` has it kept
  with a 30-day setting, so the facts row shows a "Recording kept" chip; under Forever there is
  no chip, and the menu says "Recordings are kept forever now". `rv scene kept-recording k
  --script <[{"t":0.3,"key":"more"}]>` shows the checked item.
- `stop-write-up`: ⌘K "Stop writing up" in scene `working`, reached by an arrow key and Enter,
  never by Enter alone. The write-up's own **Stop** button is `stop-write-up`.
- `shortcuts-sheet`: `?` (or ⌘K "Keyboard shortcuts") opens scene `shortcuts`; **Done**
  (`shortcuts-done`) or Escape closes it. It lists every key, from one table.
- `find-keys`: Ctrl+F in a meeting with a transcript goes to **Find in transcript** (key
  `transcript-find`), and Ctrl+Shift+F to the sidebar's filter.
- `palette-choice`: ⌘K "Notes for…" shows its choices as palette rows (scene `palette-choice`).
- `todo`: `runola todo` lists open action items from every meeting's notes.

## How to get to it (user POV)

- Click a meeting in the sidebar, or open it from the search palette.
- On the meeting page, click **Edit** (Ctrl+E), **Copy notes**, **Notes** / **My notes**, or **Transcript**.
- Click a speaker chip under the title to name a speaker.
- In a terminal: `runola list`, `runola show <meeting>`, `runola title <meeting> <title>`,
  `runola speaker <meeting> <id> <name>`, `runola todo`.

## Driving it with rv

Preconditions:

- `rv doctor` passes, and `rv up` has seeded a fresh sandbox (`rv down && rv up` if an earlier
  recipe retitled something).

- **Open a meeting.** Write `[{"t":0.3,"key":"kickoff"}]` to
  `target/verify/evidence/m-open.json` and run
  `rv scene home m-open --script target/verify/evidence/m-open.json --at 1.5`.
  `rv field m-open title` prints `Hamburg pilot kickoff`, and the PNG shows its page.
- **Read a finished meeting.** Run `rv scene after m-after`. `rv keys m-after` lists `edit-notes`
  (Edit), `copy` (Copy notes), `folder` (Show in folder), the transcript's `Go to MM:SS` buttons
  and a `guess-3` chip (Call Speaker 3 Jonas). `rv text m-after enhanced` shows the **Pricing**
  and **Hamburg pilot** sections.
- **The More menu, with the pointer.** Run `rv scene menu-more m-more`: the menu hangs under
  the More button, and `rv keys m-more` lists its rows as `menuitem` (`menu-item-rename`,
  `menu-item-copy-notes`…). To pick one, write
  `[{"t":0.3,"key":"more"},{"t":0.8,"key":"menu-item-copy-notes"}]` to `m-pick.json` in the
  evidence folder and run `rv scene after m-pick --script target/verify/evidence/m-pick.json
  --at 2`. `rv text m-pick toast` prints `Notes copied`, and no `menuitem` is left.
- **The More menu, with the keyboard.** Tab reaches More on the eighteenth press in the
  `after` scene (check with a capture: the tree marks one element `focused`). Follow those
  with `{"type":"key","name":"Enter"}`, `ArrowDown` and `Enter` again, 0.2 s apart, and
  capture a second after the last: the toast says `Notes copied` and `more` is focused
  again. With `Escape` in place of the last two keys there is no toast, no `menuitem`, and
  `more` is focused.
- **List and show.** Run `rv cli list`. It prints three rows, newest first: `Weekly sync`,
  `Design crit`, `Pricing call`, each marked `notes ready`. Run
  `rv cli show "Pricing call" --notes`. It prints `## Pricing` with `**Twelve dollars per seat**`
  and `## Action items` with two items.
- **Retitle.** Run `rv cli title "Pricing call" Pricing review`. It prints
  `2026-11-16 15.00 Pricing review`. Check in a second view: `rv cli list` shows
  `Pricing review`, `ls target/verify/sandbox/library` shows the renamed folder, and
  `jq .title "target/verify/sandbox/library/2026-11-16 15.00 Pricing review/meeting.json"`
  prints `"Pricing review"`.
- **Name a speaker.** Run `rv cli speaker "Pricing review" s1 Priya Raman`. It prints
  `s1 is now Priya Raman` and suggests `rewrite-notes`. `rv cli show "Pricing review"
  --transcript` shows `[00:06] Priya Raman: …`, and `rv cli list` marks that meeting
  `notes predate names`.
- **Action items.** Run `rv cli todo`. It prints four open items under their meetings, including
  `[ ] Me: confirm the margin with finance by Thursday` under Pricing call.
- **Retitle through MCP.** Run `rv cli assistants on`, `rv cli assistants access read,edit`, then
  `rv mcp call retitle_meeting '{"meeting":"Design crit","title":"Design review"}'`. It returns
  the new `folder` and `title`, and `rv cli list` shows `Design review`.

## Gotchas

- Retitling renames the folder. Afterwards the old title no longer finds the meeting: use the
  new one, `last`, or the id.
- Naming a speaker leaves the written notes using the old name until `rewrite-notes`, which
  needs a notes model key the sandbox doesn't have. Expect `notes predate names`, not a failure.
- The scenes' meetings (`fixtures.rs`) are not the sandbox's. A scene can't show a CLI change,
  and the CLI can't see scene meetings.
- `Show in folder` and `Copy notes` reach the desktop (file manager, clipboard). In a scene, check
  for the toast or state change in the tree rather than for a file manager window.
