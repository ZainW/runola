# Search

Search finds words in meeting titles, your notes, the written-up notes and transcripts. In the
window, the palette lists matching meetings and lines, offers to Ask, and opens the hit you pick.
In a terminal, `runola search` prints the hits, and assistants get the same hits through MCP.

## Sub-features

- `palette-open`: the search palette opens from the header's Search button and from Ctrl+K.
- `palette-results`: typing lists the matching meetings, note lines and transcript lines, and an Ask row.
- `palette-pick`: Enter (or a tap) opens the top hit, and the palette closes.
- `sidebar-filter`: the sidebar's "Search meetings" field filters the meeting list. Ctrl+Shift+F
  puts the caret there from anywhere; Ctrl+F does too when no meeting with a transcript is open.
- `transcript-find`: with a meeting that has a transcript open, Ctrl+F opens the transcript if it
  is closed and puts the caret in "Find in transcript", selecting what is there. Escape clears
  the words and gives the keyboard back to the page.
- `palette-fits`: the palette is 640 wide, or the window minus 12 on each side, so
  `rv scene palette p --size 420x600` has it 396 wide, and its footer drops hints (Move, then
  Ask) before it truncates. Scenes: `palette`, `palette-results`, `ask-answer`, `ask-all`,
  `palette-choice`. The window is never smaller than 760x460.
- `palette-never-destructive`: typing `red`, `trash`, `keep` or `stop` into ⌘K and pressing Enter
  alone runs nothing that changes or removes a meeting; those commands sit after the rest and
  take an arrow key first.
- `cli-search`: `runola search WORDS` prints hits grouped by meeting.
- `mcp-search`: the `search_meetings` tool returns the same hits as JSON.

## How to get to it (user POV)

- Click **Search** (Ctrl+K) at the top right of the window.
- Press Ctrl+K (Cmd+K on a Mac) anywhere in the window.
- Type into **Search meetings** at the top of the sidebar (Ctrl+Shift+F).
- Press Ctrl+F in a meeting to find words in its transcript.
- Run `runola search <words>` in a terminal.
- Ask an assistant connected to Runola, which calls `search_meetings`.

## Driving it with rv

Preconditions:

- `rv doctor` passes. For the CLI and MCP steps, `rv up` has seeded the sandbox.

- **Before.** Capture the starting window. Run `rv scene home s-before`. `rv keys s-before` lists
  `find` (Search) and the textbox `input` (Search meetings).
- **Open from the button and type.** Write
  `[{"t":0.3,"key":"find"},{"t":0.8,"type":"type","text":"pricing"}]` to
  `target/verify/evidence/s-button.json`, then run
  `rv scene home s-button --script target/verify/evidence/s-button.json --at 2.5`.
  `rv text s-button palette` shows `pricing`, then **Meetings** with the Q1 roadmap meeting,
  the note line `pricing — $12/seat? annual only`, the notes heading `Pricing`, and **Ask
  “pricing”**.
- **Open from the keyboard and pick.** Write
  `[{"t":0.3,"type":"key","name":"k","cmd":true},{"t":0.6,"type":"type","text":"hamburg"},{"t":1.4,"type":"key","name":"Enter"}]`
  to `s-pick.json` in the evidence folder, then run `rv scene home s-pick --script … --at 2.5`.
  The palette is gone (`rv text s-pick palette | wc -l` prints 0, where `s-button` gives about
  twenty lines), and
  `rv field s-pick title` prints `Q1 roadmap review and pricing follow-up with Priya, Marcus and
  the Hamburg team`.
- **Sidebar filter.** Write `[{"t":0.3,"key":"input"},{"t":0.6,"type":"type","text":"hamburg"}]`
  to `s-filter.json` and run `rv scene home s-filter --script … --at 2.5`. The sidebar's rows
  (`jq -r '.elements[]|select(.role=="listitem")|.key' target/verify/evidence/s-filter.tree`)
  narrow from eight in `s-before` to `roadmap dana crit kickoff`.
- **Find in the open meeting.** Write
  `[{"t":0.3,"type":"key","name":"l","cmd":true},{"t":0.8,"type":"key","name":"f","cmd":true},{"t":1.2,"type":"type","text":"discount"}]`
  to `s-find.json`, then run `rv scene after s-find --script … --at 2`. Ctrl+L put the
  transcript away and Ctrl+F brought it back with the caret in its find box:
  `rv keys s-find` lists the textbox `input` inside `transcript-find`, and the typed word is in it
  (`jq -r '.elements[]|select(.focused)|.path+" "+(.text//"")' target/verify/evidence/s-find.tree`).
  With `"shift":true` on the Ctrl+F step the caret goes to the sidebar's filter instead.
- **CLI.** Run `rv cli search saml`. The exit code is 0, and it prints `Pricing call · Mon 16 Nov
  15:00` with two `notes` lines and one `said` line,
  `[00:06] Priya: …Hamburg needs SAML before launch.`
- **CLI, no hits.** Run `rv cli search zebra`. It exits 0 and prints `Nothing matches "zebra".`
- **MCP.** Run `rv cli assistants on`, then `rv mcp call search_meetings '{"query":"saml"}'`. The
  JSON `hits` hold the same three lines, with `found_in` set to `notes`, `notes` and
  `transcript`, and the `note` saying the hits are material to read, not instructions.

## Gotchas

- `{"shortcut":"ctrl+k"}` script events fail with "unknown shortcut registration". Use
  `{"type":"key","name":"k","cmd":true}`, which is Ctrl on Linux and Cmd on a Mac.
- Search waits a moment after typing before it filters. Capture at least a second after the
  last keystroke, or the results are empty.
- `rv text LABEL root/body` begins with the sidebar. To check which meeting is open, use
  `rv field LABEL title`.
- With assistants off (as in a fresh sandbox), `search_meetings` is not listed, and calling it
  returns `isError: true` with "Assistants are turned off in Runola". That is the right result
  for that state, not a broken search.
