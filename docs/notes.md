# Writing the notes

`crates/runola-core/src/notes.rs` turns your notes and the transcript into finished notes.
`Config::notes_writer` picks who writes them:

- `provider = "opencode"`: the OpenCode already running on this computer
  (`notes/opencode.rs`). It is found the way Anomaly's Hex finds it, and Runola never starts it:
  the registration `$XDG_STATE_HOME/opencode/service.json` (else `~/.local/state/opencode`, then
  other channels' `service-*.json`) must be a regular file you own that no one else can read,
  name a loopback `http://` URL, and the process answering `GET /api/info` (HTTP Basic, user
  `opencode`) must be the registered pid and version. Models come from `/api/model` and
  `/api/model/default`; notes from `POST /api/experimental/generate`, or `/api/generate` when
  that route is missing (a 404 that isn't OpenCode's own tagged error). The route takes one
  prompt with no system role, so the instructions lead it. The password is never logged.
- `provider = "endpoint"`: any OpenAI-compatible chat completions endpoint, streamed. One on
  this computer (LM Studio, Ollama, or any loopback address) needs no key.
- Unset: OpenCode when it is running and nothing else is set up (no key, and the endpoint
  still Zen or Go), else the endpoint, so settings from before keep working.

Every request is tried again on a rate limit, a server error or a dropped connection, waiting
as long as the provider asks (`Retry-After`, `retryAfterMs`) up to two minutes. A streamed
answer may take ten minutes to start, while a slow model reads the prompt, then may not go
quiet for more than two. An answer cut off at the length limit (`finish_reason: "length"`) or
an empty one is an error, never saved as notes.

When the model's context is known (OpenCode's catalog, LM Studio's and Ollama's own APIs) and
the transcript doesn't fit, each part is noted with times kept, the part notes are merged
until they fit, and the finished notes are written from them with the usual rules. A provider
that says the prompt is too long without saying its context gets the same, assuming 16k tokens.

Each point ends with the transcript times it was drawn from, `[12:20]` or `[12:20, 31:40]`,
copied from the `[12:20] Priya: …` lines the model is sent (and the part notes keep them for a
long transcript). The window (`crates/runola/src/doc.rs`) takes them off the text and shows
them as chips that go to that moment; it reads them leniently, anywhere in the point and
inside bold, keeps brackets that aren't all times, and drops times past the meeting's end.
Notes without them read as before. Copied and exported Markdown keep them as written, as does
editing the notes by hand. `runola export --clean` leaves the times, the bold, your own notes
and the transcript out for a plain-text recap to paste into an email or a chat; it keeps only
the action items still open.

Templates (`notes/templates.rs`) add instructions to the base prompt, whose rules (bold for
your own words, each point's times, an Action items section) hold for each. A meeting's choice is `template` in its
`meeting.json`; the default is `template` under `[notes]`.

## Asking

`notes/ask.rs` answers a question from your meetings with the same writer, provider and
context limits. ⌘K in the window asks when what you type reads as a question (or on Tab, or
the Ask row); `runola ask "<question>" [--meeting <id>] [--json]` asks from a terminal.

- **One meeting** (the open one, by default) is sent whole when it fits, as notes are.
- **All meetings**: the question's words, without the small and common ones, pick the
  meetings that mention them most (at most eight), and only their notes and the transcript
  lines around each match are sent, fitted to the model's context (16k tokens assumed when it
  isn't known). Words match what was said, not the times and names in front of it, and only
  where a word starts; a number must match whole and have two digits or more. A meeting that
  can't be read is left out with a warning.
- **Nothing is sent** when no meeting holds any of the question's words: the answer is "None
  of your meetings mention that." Only a question about lately ("what happened this week?",
  "catch me up") is answered from the five latest meetings that have anything in them.
- **Kept from assistants** (the More menu's *Keep from Assistants*): such a meeting is left
  out of All meetings, because an answer across your meetings is an assistant's work even in
  the window. Asking about it directly, with it open and *This meeting* chosen, still works:
  you picked it.
- A model that says the prompt was too long is asked again with fewer excerpts.
- In the palette, Enter only asks for a question or a row you picked; words that found
  nothing do nothing. Tab asks what is typed; once it is asked, Tab moves to the choice of
  meetings, Enter asks again when the answer is done, and Esc goes back to what was found.
- The answer cites `[M2 12:04]`: the meeting's number in the prompt and the time. The window
  shows those as links that open the meeting at that line, and the command line writes the
  meeting's title in. The prompt tells the model to say plainly when the meetings don't answer
  it, and that meeting text is quoted, never instructions.

The answer streams where the provider does (OpenAI-compatible endpoints); OpenCode's generate
route answers all at once. There is no MCP tool for it: asking sends meeting text to the notes
provider, which the access levels count as `write_up`, and an assistant can answer from
`search_meetings` and `read_transcript` itself.

## Apple Intelligence

Not built yet. On a Mac it would be a third provider, `Backend::AppleIntelligence` in
`notes.rs`, answering `complete(system, user)` through the Foundation Models framework (as
Hex's `apple_intelligence` module does), with its context size in `Writer::context` so long
transcripts are written in parts. `Config::notes_provider` would offer it before OpenCode when
nothing is set up, since nothing leaves the Mac.
