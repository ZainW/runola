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
editing the notes by hand.

Templates (`notes/templates.rs`) add instructions to the base prompt, whose rules (bold for
your own words, each point's times, an Action items section) hold for each. A meeting's choice is `template` in its
`meeting.json`; the default is `template` under `[notes]`.

## Apple Intelligence

Not built yet. On a Mac it would be a third provider, `Backend::AppleIntelligence` in
`notes.rs`, answering `complete(system, user)` through the Foundation Models framework (as
Hex's `apple_intelligence` module does), with its context size in `Writer::context` so long
transcripts are written in parts. `Config::notes_provider` would offer it before OpenCode when
nothing is set up, since nothing leaves the Mac.
