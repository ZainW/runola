# Assistants

Runola lets assistants like Claude Code, Cursor and Codex read meetings through its MCP server,
and do more only if the user allows it. Settings → Assistants has the master switch, what
assistants may do, and the connected clients. `runola assistants` does the same from a terminal,
and the MCP server lists only the tools the current access allows.

## Sub-features

- `master-switch`: **Let assistants use Runola** turns every assistant on or off at once.
- `access`: the switches **Read meetings**, **Name speakers and retitle meetings**, **Write
  meetings up**, and **Start and stop recordings**.
- `clients`: Connect and Disconnect for Claude Code, Codex, Cursor and others.
- `cli-assistants`: `runola assistants on|off|access|status|log|connect|disconnect`.
- `mcp-gate`: the MCP server's tool list and refusals follow the switch and access.
- `log`: every tool call, including refusals, is logged without the meeting's contents.

## How to get to it (user POV)

- Settings (the sidebar's gear, Ctrl+,), then **Assistants**.
- `runola assistants …` in a terminal.
- An assistant connected to Runola runs `runola mcp`.

## Driving it with rv

Preconditions:

- `rv doctor` passes. For the CLI and MCP steps, `rv up` has seeded a fresh sandbox, which has
  assistants off.

- **Before, in the window.** Run `rv scene settings-assistants a-before`. `rv keys a-before`
  lists the switch `assistants-on`, the access switches `access-read`, `access-edit`,
  `access-write_up` and `access-record`, and the buttons `claude-code-disconnect`,
  `codex-connect` and `cursor-connect`. `rv text a-before settings-page` includes `Turning this
  off stops every assistant at once; they stay connected.` and `On this computer`.
- **Turn assistants off.** Write `[{"t":0.3,"key":"assistants-on"}]` to
  `target/verify/evidence/a-off.json` and run
  `rv scene settings-assistants a-off --script target/verify/evidence/a-off.json --at 1.5`.
  `diff <(rv text a-before settings-page) <(rv text a-off settings-page)` shows the line
  becoming `Off. Nothing can reach your meetings.`, and the client and access rows disappearing.
- **Refused while off.** In the sandbox, run `rv mcp list`. It lists only `runola_status`. Then
  `rv mcp call search_meetings '{"query":"saml"}'` prints `isError: true` and `Assistants are
  turned off in Runola…`.
- **Turn on from the CLI.** Run `rv cli assistants on`. It says assistants are on, and none is
  connected. `rv mcp list` now lists `runola_status`, `list_meetings`, `list_action_items`,
  `search_meetings`, `read_meeting` and `read_transcript`; `list_action_items` lists the action
  items from finished notes with whether each is ticked.
- **Widen access.** Run `rv cli assistants access read,edit,write_up,record`. It prints `+` lines
  for each allowance and `- can't delete meetings, hear audio, see file paths or read your keys,
  ever`. `rv mcp list` adds `rename_speaker`, `retitle_meeting`, `write_up_meeting`,
  `rewrite_notes`, `recording_status`, `start_recording` and `stop_recording`.
- **Log.** Run `rv cli assistants log`. It has a row per call, client `verify`, with the tool,
  and the meeting folder or the refusal. It never includes meeting text.

## Gotchas

- Switches have no checked state in the tree. Prove a toggle by the text that changes with it.
- The `settings-assistants` scene starts with Claude Code connected and assistants **on**. The
  sandbox starts with assistants **off**. Don't mix the two baselines.
- Tap the switch the way the user does. On 2026-11-18, a tap on the row's centre worked while a
  tap on the knob did nothing (rune-kit's `Switch` took the press). When reproducing a report,
  tap the reported point with `{"x":…, "y":…}`, taken from the element's `rect` in the tree.
- `rv cli assistants connect` writes the sandbox's client configs under its `HOME`, which is
  harmless. Never run it, or `runola assistants connect`, outside the sandbox: it edits the
  user's real Claude Code, Cursor and Codex settings.
- `--access` on `runola mcp` can only narrow what Settings allows, never widen it.
