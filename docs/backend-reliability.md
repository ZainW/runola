# How the backend stays correct under pressure

What `runola-core` and `runola-cli` do when several Runolas work at once, when a process dies
half-way, when a disk stalls, and when an assistant or a service misbehaves. Each section says
what is guaranteed, how, and what isn't. Measurements are in
[`benchmarks/results.md`](benchmarks/results.md).

## Saving files

Every file Runola replaces (`meeting.json`, `notes.md`, `enhanced.md`, `transcript.json`, the
partial transcripts, the settings, the Soniox journal, model stamps) goes through
`fsx::write_atomic`:

1. a temporary file of its own beside the target, hidden and named for the process and moment,
   created with `O_EXCL` (private from creation for the settings and the journal);
2. the whole contents written and flushed with `fsync`;
3. renamed over the target, and the folder flushed so the rename survives a power cut.

A save that returns `Ok` has reached the disk. If flushing the folder fails, the save is an error
that says the file was replaced but may not survive a power cut: the rename has already
happened, so readers see the new version. Only a file system that says it doesn't flush folders
(`EINVAL`, `ENOTSUP`: some network and FUSE ones) is let through, since a rename there is as
durable as it can be; any other error (`EIO` above all, or a folder that can't be opened) is
reported. A downloaded model whose folder can't be flushed is an error the same way, and gets no
stamp, so the next use checks it in full. Tests inject the errors (`fsx::tests::FAIL_DIR_SYNC`).

Two writers at once each have their own temporary file, so the last rename wins whole; before,
both used `notes.tmp` and one rename failed or published the other's half-written file (564 of
800 overlapping saves failed in the audit's reproduction; 0 now). A crash leaves at worst a
hidden `.<name>.<pid>-<n>-<nanos>.runola-tmp`, which the next write-up of that meeting sweeps
once it is ten minutes old and the process named in it is gone: a slow write by a Runola that is
still running is left alone. (A process id reused by an unrelated process keeps a leftover until
that one ends too, which only costs disk.) Meeting files keep ordinary permissions, so the folder stays
readable without Runola.

The cost is the flush: about 0.7 ms per small save on btrfs, against 0.02 ms without it. That is
deliberate.

`meeting.json` changes still go through `Meeting::modify` under the meeting's `meta` lock, so
concurrent changes (a rename here, a status there) both land.

## Notes edited while new ones are written

A write-up or "write the notes again" notes the version of `enhanced.md` (a hash) before asking
the model, and saves its answer with `set_enhanced_unless_changed` under the meeting's `notes`
lock. If the file changed meanwhile (edited in Runola, which takes the same lock, or in another
editor), the edit stays, the model's notes go to `enhanced.new.md` beside it, and the write-up
fails with a lasting `store::Edited` error that says so. Nothing is overwritten silently in
either direction the backend controls.

Not covered: the window's editor saving over notes a write-up has just replaced. That needs the
window to pass the version it loaded; the window code wasn't changed here.

## A write-up stopped half-way

Each step saves its file first and records it in `meeting.json` second. A crash in between left
a transcript or notes on disk that the status didn't know about, and before, a meeting stuck
`Transcribed` with notes on disk resumed for ever. Now every write-up, rewrite and re-transcribe
first calls `Meeting::reconcile` under the meeting's claim: the status follows the files
(`Recorded`/`Transcribed`/`Enhanced`), the engine is filled in from the transcript, and
temporary files a crash left are swept. Tests inject the crash (`store::FAIL_NEXT_MODIFY`) and
check the retry pays for nothing twice.

Claims (one Runola works on a meeting at a time) now cover the gaps they didn't:

- stopping a recording holds the recording's claim until the notes and the recording's details
  are saved, then the write-up claims it;
- writing up again (`pipeline::write_up_again`, used by the command line and assistants) clears
  and writes up under one claim;
- moving a meeting to the trash takes its claim, so nothing here or elsewhere writes into the
  folder as it moves.

The window's own "write it up again" still calls `forget_write_up` and then `write_up`, with a
moment between: another Runola could start on the cleared meeting, and the window then reports it
as being written up elsewhere. Closing that needs the window to call one operation.

## How much heavy work runs at once

The per-meeting claim stops two Runolas working on the same meeting, not on different ones. The
window, the command line and every assistant's MCP server are separate processes, and each could
start local transcription of a different meeting, gigabytes each.

`jobs::admit` hands out slots, as lock files in the private runtime folder, held for the whole
job and let go however it ends (a crash included):

| kind | slots | what takes one |
|---|---|---|
| local | 1 | on-device transcription (Parakeet and Sortformer); notes from a model served on this computer (any loopback endpoint: Ollama, LM Studio) |
| cloud | 2 | a meeting sent to Soniox (both tracks at once, so at most 4 transcriptions); notes from a provider elsewhere, OpenCode included (it passes the work on) |

A job waiting for a slot can be cancelled. Progress is reported as before: a queued job shows
the step it is waiting to do. With no private runtime folder the slots hold within the process.
A loopback endpoint that is really a proxy to a cloud model is treated as local, which only
costs waiting.

Model downloads have their own lock per model: one Runola downloads, the rest wait and find it
there.

## Models on disk

A downloaded model is checked against its SHA-256 once and a stamp beside it records the file's
size, change time and inode then. `models::ensure` trusts a model whose stamp matches without
reading it; a missing or stale stamp (copied in by hand, or changed since) means one full check,
and a wrong file is removed and fetched again. A model the engine can't load loses its stamp, so
the next write-up checks it. Downloads stream to a temporary file of their own, are checked for
length and hash, flushed, and renamed into place; what a killed download left is swept under the
model's lock.

## Search

The quick look that skips meetings without the words (`search::might_contain`) now does to the
raw bytes what the real search does to the text: it takes out `**` bold markers before comparing,
case ignored. It says "maybe" whenever bytes could hide letters: a needle with characters JSON
escapes, a JSON file with `\u` or `\/` escapes, the two letters that lower into ASCII from outside
it, and any needle that isn't ASCII. Before, `ship **Friday**` wasn't found by "ship friday". A
test checks every substring of awkward lines (bold runs, escapes, non-ASCII) is found by both.

`find_in` reads each file once and parses only meetings that may match. Files without bold (every
transcript) are scanned in place.

## Soniox

- **What is created is written down first.** The upload's file id and the transcription's id are
  noted in `soniox-pending.json` in Runola's private state folder (ids, Soniox's address, the
  process id and time: never audio or keys) as soon as Soniox acknowledges them, and taken off once
  deleted (or Soniox says they are gone). A deletion that fails, or a run cut off by a crash, is
  deleted the next time Soniox is used and when the window starts. Ids another running Runola is
  still using are left to it. Runola stops trying after 30 days; it assumes nothing about how long
  Soniox keeps them.
- **The transcript is kept before anything is deleted.** `Soniox::transcribe_track` returns the
  transcript as soon as it is fetched; the transcription and the upload are deleted by
  `Engine::release`, which `stt::transcribe` calls only after that track's (or that part's)
  transcript is saved in the meeting's folder. A deletion that hangs, fails, or is cut off by a
  crash can't lose a transcript already paid for: it stays noted in the journal and is retried.
  Each deletion is one try of 30 s at most. A `Soniox` dropped with deletions still owed (its
  caller never kept the transcript) leaves them in the journal without waiting on Soniox; with no
  journal there is nowhere to leave them, so it deletes them then. A transcription that fails
  has nothing to keep, and what it made is deleted at once.
- **Cleaning up earlier runs doesn't hold up the next.** Before a transcription, what earlier runs
  left is deleted for 45 s at most (then one deletion's 30 s more); the rest is left for the
  next pass, so a long backlog can't keep the requested work waiting.
- **A journal that can't be read is kept, not emptied.** One that can't be understood is never
  taken as empty: cleaning up deletes nothing on its say-so, and the next change sets it aside
  whole as `soniox-pending.unreadable-<time>.json`, with a warning, before starting a new one.
- **A create that may have arrived is not repeated.** Soniox's API reference describes no
  idempotency key, so a request that creates something (upload, start a transcription) is
  repeated only when it certainly didn't arrive: no connection was made, or Soniox answered 408,
  429 or 503. After a dropped connection mid-request, 500, 502 or 504, it isn't: the write-up
  fails as one that may pass (`Unreachable`). The write-up tried again later starts from the
  beginning, so if Soniox did take the lost request, there are then two: the one Runola never
  heard about can't be known to it or deleted by it.
- **Each request has its own deadline**: 30 s for starts and deletions; an upload may take as
  long as it keeps moving (60 s without progress ends it), 5 minutes for its answer to begin and
  30 s for the rest of the answer once its headers are in (before, a server that sent headers
  and then nothing held the write-up for ever); fetching a transcript may take 15 minutes, 60 s
  without progress ends it. The whole wait for a transcription (an hour) is enforced on every
  turn: each check gets 30 s or what is left of the hour, whichever is less, so no answer is
  taken after the deadline, and pauses never run past it. Cancelling stops between requests and
  while waiting, and deletes what was made; a request in progress runs to its own deadline.
- **Uploads stream from disk**: the multipart head, the file, the tail, with the length said up
  front, the file opened afresh for each try. A 128 MB track used to take 257 MB of memory to send;
  now about 2 MB.

## Long meetings

- **Tracks longer than Soniox takes** (290 minutes) are cut into parts as before; now each part's
  transcript is kept as it is done (`mic.part2.partial.json`), keyed by a SHA-256 over the
  engine's identity, how it was asked, the audio's fingerprint and how the track was cut, each
  field length-prefixed under a versioned domain. A failure on part 3 of 3 costs only part 3 next
  time. The whole track's partial carries the identity and fingerprint too. All of them go when
  the transcript is saved or the write-up is started over.
- **What a kept transcript was made from is checked in full.** The fingerprint is the track's size
  and the SHA-256 of every byte, so an edit anywhere in it, the same size or not, is seen (an
  earlier version hashed only the first and last megabyte). Recordings are Ogg Opus, about 15 MB
  an hour: about 6.5 ms for an hour's track, 32 ms for five hours, page cache hot (see the
  benchmarks). A track that can't be read to fingerprint it is transcribed afresh, and nothing is
  kept or reused for it. Partials from before the fingerprint was noted are never reused.
- **The engine's identity is everything that changes what it hears**, apart from its name in the
  transcript: for Soniox the model, the language hints and the API address; on this machine the
  recogniser's and diarizer's names and hashes. Changing the hints after a partial failure
  transcribes again instead of reusing what the old hints heard. Keys are never part of it.
- **Transcripts longer than the notes model reads** are written up in parts as before; now each
  part's notes (and each merge) are kept in `.notes-parts.json`, keyed by a SHA-256 over who
  answers (the endpoint's address and model, or OpenCode and the model asked of it; never a key),
  the instructions and exactly what was sent, length-prefixed under a versioned domain, until the
  finished notes are saved. The same model name at another endpoint is asked afresh.
- **Sizing** counts everything sent with a part (the instructions, your notes, the wrapping), and
  says so plainly if your own notes leave too little room for any transcript instead of sending
  parts that can't fit. Token counts are estimates (a third of the characters, erring high); when
  a model says a part was still too long, the parts are made a third smaller and tried again, up
  to three times. A model that says the whole transcript was too long when the estimate said it
  fit gets parts sized from a third less than its stated context.

Local transcription still holds a whole track's 16 kHz audio (about 230 MB an hour) and
diarizes the track in one run, which is how Sortformer keeps speakers apart; cutting it would
number voices afresh in every piece. Its memory was measured before (see the comment on
`a_long_track` in `stt/local.rs`) and wasn't re-measured here: it needs the models.

## Limits

| where | limit | past it |
|---|---|---|
| capture → encoder | 1024 chunks queued (10–20 s of both tracks, a few MB), buffers reused | new audio is dropped and counted; the gap becomes silence when audio resumes, so both tracks keep time; "Saving the audio fell behind…" is among the recording's problems |
| MCP message | 4 MB per line | the line is read past without being kept, and answered with a parse error; the next message is read normally |
| MCP calls | 8 answered at once, 64 waiting | the call is answered at once with error -32000 (busy), and reading goes on, so cancellations, pings and the end of the session are still seen while every worker is busy |
| MCP request ids | one call in flight per id | a request reusing the id of a call in flight is answered with error -32600, leaving that call, its cancellation and its answer alone |
| MCP cancellations | only for calls in flight | a cancellation for a call that isn't running is ignored (before, it was kept for ever and could swallow a later call with that id) |
| notes stream | 1 MB per line, 4 MB per answer, 16 lines in hand | the answer is refused as broken; a stalled reader thread ends at the read timeout |

Capture callbacks never block: the PipeWire callback fills a reused buffer and hands it over with
`try_send`; cpal's realtime callback still only writes its ring buffer.

An MCP call that writes a meeting up runs in the server when the window isn't open; cancelling the
call stops it where stopping is clean (waiting for a slot, between requests, waiting on Soniox, or
between lines of a notes endpoint's streamed answer), keeping what was done. A request already
sent runs to its own deadline: notes from the OpenCode running here are one request that can't be
stopped part-way (15 minutes at most), and a Soniox upload runs until it finishes or stalls. When the window is open, the write-up is the window's:
cancelling, or assistants being turned off, only stops the assistant waiting. Either way, before
any of the meeting goes back, the settings are read again: if assistants were turned off, the
meeting was kept from assistants, or reading isn't allowed now, the answer says it was written up
and nothing more.

## Settings and keys

`Config::load` keeps what was read from the file apart from what was resolved from the keyring:
moving a key that is still in the file into the keyring rewrites the file with that key cleared,
never with another key the keyring supplied (before, a notes key only in the keyring was written
into the file when the Soniox key was moved). The whole move, from reading the file again to
putting the key in the keyring and writing the file back, holds the settings lock that every
save and `Config::update` holds, so a key saved meanwhile can't be overwritten by the older one
being moved (before, the keyring was written outside the lock, and that lost the new key). A
test holds the move inside the keyring and checks that an update waits for it.

`Config::update` reads, changes and saves under that lock, so changes saved from two places at
once both land; `runola keys set`, `runola assistants` and `runola setup` use it (setup asks its
questions with no lock held and saves each answer, alone, into the settings as they are then).

A key cleared in the settings that the keyring refuses to delete is an error, since it would
otherwise come back the next time the settings are read. So is one the keyring was seen to hold
under the lock, that it then can neither delete nor say is gone (locked meanwhile, say): its state
is unknown, and the save doesn't claim otherwise. A keyring that can't be reached at all, before
or now, is taken as none, as on a computer without one (`RUNOLA_KEYRING=off` says so outright):
nothing in it could be read back either, so nothing comes back from it while that lasts. One that
is locked for the whole save and later unlocked could still hold a key cleared meanwhile; Runola
can't tell that apart from a computer with no keyring.

The explicit `runola keys clear` command uses a separate locked operation that requires
confirmation of deletion or absence, even when the keyring was inaccessible from the start.
It leaves the settings file intact on failure and preserves unrelated settings and keys on
success. With `RUNOLA_KEYRING=off`, it clears only the file; it makes no attempt to access the
disabled keyring.

The window's settings screens still read and save separately (the window code wasn't changed
here); their saves are atomic and locked, but a change made elsewhere in between can be
overwritten.

## Checks

`.github/workflows/ci.yml` runs on every pull request and push to master, and `release.yml` calls
it before building: format, clippy with warnings as errors, and the backend tests on Linux
(PipeWire, the cpal path, and the local engine's own tests with transcribe.cpp built from source)
and on macOS. Tests that need real models, audio or devices stay ignored; `scripts/real-test.sh`
runs them by hand. The window crate isn't built there.
