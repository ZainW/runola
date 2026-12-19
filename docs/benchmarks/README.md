# Benchmarks

## Window, processes and audio (Linux)

```sh
scripts/perf.sh --out target/before.json
# Make the change, then:
scripts/perf.sh --out target/after.json
scripts/perf.sh --compare target/before.json target/after.json
```

Allow about 20 minutes plus a release build on the machine in [results.md](results.md#release-baseline-2026-12-18).
`--only window backend size` takes about five minutes. Other groups: `recording` (window
fixture), `capture` (real encoder), `pipeline`, `attribution`. Default: five runs, `target/perf.json`.
`--runs 1` checks the setup. Use Python 3.10+, GNU strip, ffmpeg, the normal build tools and
a working offscreen wgpu adapter. No display is needed. Each Runola process gets a temporary
HOME, XDG folders and library, with the keyring off. The script stops on failed checks.
Rune's frame hooks and Linux process counters supply the timings and memory figures directly;
no Strobe installation or background service is needed.

For the extra round-two cases run `scripts/perf.sh --only details --out target/details.json`
on Linux with glibc and a C compiler. This group is opt-in so a default run still has the
same rows as the baseline. It includes:

- The `first_search` test on 600 one-hour meetings. Linux `rchar` counts logical bytes,
  including cache hits. CPU sums all child threads. Separately, `latency` times a cold
  `pricing` query through opening its top match on the standard library with a two-hour
  newest meeting. It excludes debounce, rendering and the delay until the next frame.
  `sequence` uses that same library to measure logical reads per prefix. Compare its
  ordered-hit SHA256 on stderr across builds, including places, snippets and highlights.
- A sweep through all 600 pages, then Home and reopening the most recent 20 in reverse.
  Source, display and document counters are string capacities, excluding container overhead.
- Home, full live level history, the palette with the 30-command catalogue (normal availability
  rules apply), and a 40-row pop-up. Timings use 120 rebuilds after 30 warmups. Each scene
  runs again with `perf-calls.c` preloaded **only in the isolated test**. It counts successful
  `malloc`, `calloc` and `realloc` calls and requested bytes on the frame thread between
  consecutive frame markers. This includes runtime overhead and excludes worker threads,
  direct mappings and aligned allocations. It doesn't measure retained memory.

**Launch means the first complete frame.** Prefer the real window, timed from spawn
to its first buffered Wayland commit. See [the private Sway comparison](launch.md)
for commands, cache conditions, blocking-service tests and the loader profile. The
next DMA-BUF commit measures GPU takeover separately. Without a compositor, use the
`CPU painter` row when present. The older `start 600 pixels ms` and `fonts start 600
pixels ms` keys still compare directly; the table labels them **headless, waits for
GPU**. They include readback and are not the window launch number.

`scripts/perf.sh --only launch` alternates the normal and font-free headless builds of
the first frame, then the pipeline cache on and off. With `Xvfb` on PATH it also starts
a private X11 display to compare Rune's automatic and CPU-only startup. These timestamps
start inside the test, unlike the spawn-to-pixels timer.

Launch has two numbers and they are different things. **First pixels** is when anything of
the real window is on screen. **First complete frame** is when everything is. On Linux Rune
paints a window's first frame on the CPU before a GPU exists, and that frame is the whole
window, so in a window the two are one moment; the GPU takes the window over later without
changing a pixel anyone can see. The headless harness has no window and waits for the GPU,
which is what `fonts start 600 pixels ms` times. `CPU painter start 600 pixels ms` times the
same test with `RUNE_CPU_FIRST=only`: the frame a window shows first, through a one-pixel
readback, with no GPU made. Neither is a time on a monitor. `X11 … first CPU frame ms` is
that frame in a real X11 window, and `X11 … GPU takes over ms` the hand-over, where the
display lets a GPU present (Xvfb doesn't).

For packet timings apply `git apply docs/benchmarks/import-timing.patch` in a clean checkout,
then run `scripts/perf.sh --only pipeline`. The example emits `stages` followed by seconds
of thread CPU for decode/mix, conversion and peak/encode, then elapsed seconds for the final
track sync. Undo with `git apply -R docs/benchmarks/import-timing.patch` before other runs.
For a separate correctness run use `RUNOLA_PERF_COMPARE=1 scripts/perf.sh --only pipeline`.
It emits the digest of the whole timed transcript on stderr. The extra write happens
after transcription but still counts toward child wall time and peak RSS.

- Each row gives N, median and min–max across runs. Compare like machines and matching groups.
  Overlapping ranges or a change no larger than either spread count as **within noise**.
  Check `runs[].load` (uptime before each trial) and alternate builds to check a close result.
- **Start**: fresh process, warm files and GPU disk cache. From spawn through Rune's first
  offscreen submission and a blocking one-pixel readback, including test startup, `Engine::open`,
  summaries, fonts and GPU setup. No compositor, scanout, tray or updater. Only the ignored
  release test enables `rune/tooling`. Rune never sends a headless presentation timestamp.
- **Frames**: 1240×820 at 1×, 600 meetings, newest two hours. CPU wall time through wgpu
  submission, excluding later GPU completion, pacing and PNG encoding. Update includes input,
  poll, view, layout and paint; text overlaps those stages. Don't add nested times. A zero
  means Rune reused work. Static pages force rebuilds; idle windows don't draw at that rate.
  Per run: nearest-rank p50/p95/p99, worst and counts above each budget. The worst catches
  a single delayed search that p99 can miss. Wheels: 120 events over two virtual seconds.
  Typing: `pilot`, 80 ms apart, including the debounce. Playback advances every frame;
  recording runs for 60 wall seconds at 10 Hz. Both simulate audio in the view.
- **Attribution** replays that same minute without waiting between frames to check the effect
  of pacing. In another process it times filtering and sorting 1,800 action items (two warmups,
  median of nine), then counts the bytes held in both transcript representations after `pilot`.
- **Memory**: `/proc/self/smaps_rollup` MiB at frame boundaries, including mapped libraries
  and driver memory. PSS divides shared pages among processes. On glibc ≥2.33 `mallinfo2`
  samples arena bytes in use plus malloc mappings, including allocator caches, without
  per-allocation hooks. Samples briefly lock arenas. Compare within each process: open 20,
  then search 20 and clear; separately close both overlays 10 and 20 times using fixture
  device settings. A high-water mark alone doesn't prove a leak.
- **Backend** keeps `bench`'s inner medians on 600 one-hour meetings (3–9 core passes, seven
  CLI processes or MCP requests). The historical “read every meeting in full” row includes
  serial name guessing, unlike the current window. Separate process peaks
  use Linux `getrusage` from a small launcher. MCP lists, searches and checks all 1,200 lines.
  **Pipeline** imports an hour of stereo AAC tone to mono Opus, then writes it up against
  the real-test loopback services (two returned lines; peak includes the server buffering the
  upload). Speech uses five minutes of looped two-speaker audio and local Parakeet + Sortformer
  copies only if installed. RTF = wall seconds / 300. No model downloads.
- **Capture** runs up to five independent five-minute private PipeWire graphs together, with
  WirePlumber's policy-only profile, a silent virtual mic and a null sink playing a tone.
  It needs `pipewire`, `wireplumber`, `pw-cli`, `pw-dump`, `pw-play`. Only the recorder is
  sampled: CPU as a percentage of one core and median resident memory at 1 Hz after the first
  second. **Size** reports both the files `package.sh` actually copies and stripped copies.

## Backend audit

Before-and-after measurements for the backend audit fixes described in
[`../backend-reliability.md`](../backend-reliability.md). The side-by-side tables are in
[`results.md`](results.md); every raw measurement is in [`raw/`](raw), one JSON object per line,
with the source SHA, the machine, the run number and the exact command.

## What is measured

All of it runs without the window, the `runola` binary, real meetings, keys, devices or paid
services: temporary libraries, and servers on loopback playing Soniox and the notes provider.

| scenario | harness | what it shows |
|---|---|---|
| library | `backend_bench library` | listing, lookups and search on 600 hour-long synthetic meetings (79 MB, the same generator as `runola-cli/examples/bench.rs`), 15 measured runs after 2 warm-ups, page cache hot |
| save | `backend_bench save` | `set_notes` latency, throughput and failures: 1 thread × 300 small saves, 1 × 100 saves of 256 KB, 8 threads × 100 saves of 90 KB at once (the audit's reproduction), on btrfs, so `fsync` costs what it costs |
| upload | `backend_bench upload` | peak memory sending a 128 MB track to a Soniox stand-in that keeps none of it |
| sse | `backend_bench sse` | peak memory and outcome when a notes stream sends one 64 MB line |
| scheduler | `backend_bench scheduler`, `after_only local-slots` | how many transcriptions reach Soniox at once when 6 write-ups start together in one process, or 3 in each of 3 processes; how many local jobs overlap across 3 processes |
| fingerprint | `after_only fingerprint` | what fingerprinting a 15 MB (an hour) and a 72 MB (five hours) track costs, and whether a same-size edit in the middle is seen; the first-and-last-megabyte hash it replaced is measured beside it |
| mcp | `mcp_limits calls/line/cancels` | threads for 300 concurrent search calls; memory for one 64 MB message; memory for 200,000 cancellations of calls never made |
| audio | `capture::bench_slow_sink` (ignored test) | peak memory when the disk stalls for 3 s while 120 s of two tracks arrive at 50× real time |

Run counts differ by scenario: the library scenario ran **3 times**, each run reporting the median
of its own 15 passes; every other scenario ran **5 times**, each in a fresh process (fingerprint
runs, too, report the median of 15 passes). Tables give the median across runs with the lowest
and highest run beside it.

Peak memory is sampled: a thread reads the process's resident size every millisecond, so a peak
shorter than that can be missed. The figures are the highest seen, not a proven maximum.

`after_only` holds what has no counterpart at the baseline (it had no slots and no fingerprint),
so `backend_bench.rs` and `mcp_limits.rs` build at 866eb73 unchanged.

## Raw data

| file | source | what |
|---|---|---|
| [`raw/baseline-866eb73.jsonl`](raw/baseline-866eb73.jsonl) | 866eb73 with the measurement patch | the before figures |
| [`raw/after-5543ea8.jsonl`](raw/after-5543ea8.jsonl) | 5543ea8 | an earlier head of this branch, kept as it was measured |
| [`raw/after-801e0f9.jsonl`](raw/after-801e0f9.jsonl) | 801e0f9 | the after figures: the final code, every scenario |

[`results.md`](results.md) compares the first and the last.

The later review fix to `runola keys clear` adds confirmation of keyring deletion. It does
not change any measured path; the benchmark figures remain tied to 801e0f9 rather than
being relabeled as measurements of a later commit.

## How it was run

Nothing in it touches HOME, your settings, keys or meetings: the script turns the keyring off,
unsets the key and library variables, points `XDG_CONFIG_HOME`, `XDG_DATA_HOME`,
`XDG_CACHE_HOME`, `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `TMPDIR` under `$BENCH_DIR`, and gives
every scenario its library explicitly.

```sh
# After: this branch, clean tree
scripts/bench-backend.sh docs/benchmarks/raw/after-<sha>.jsonl after-<sha>

# Before: 866eb73 in a clone of its own, with this branch's harness copied in. These files build
# there as they are: backend_bench.rs and mcp_limits.rs use nothing 866eb73 lacks (neither needs
# tiny_http in runola-cli), and the script builds after_only only where it exists.
git clone --no-checkout . ../bench-baseline && git -C ../bench-baseline checkout --detach 866eb73
for f in crates/runola-core/examples/backend_bench.rs crates/runola-cli/examples/mcp_limits.rs \
         scripts/bench-backend.sh; do git show 801e0f9:$f > ../bench-baseline/$f; done
git -C ../bench-baseline apply "$PWD/docs/benchmarks/baseline-866eb73-capture-measurement.patch"
(cd ../bench-baseline && BENCH_DIR=<same dir as after> \
  scripts/bench-backend.sh "$OLDPWD/docs/benchmarks/raw/baseline-866eb73.jsonl" baseline-866eb73)

python3 -I scripts/bench-compare.py docs/benchmarks/raw/baseline-866eb73.jsonl \
  docs/benchmarks/raw/after-<sha>.jsonl > target/backend-comparison.md
```

That baseline setup was checked from a fresh clone at 866eb73 with the harness from 801e0f9: both
examples built and the upload and MCP scenarios ran (into a scratch file, not kept here). The
recorded baseline data was taken earlier with the harness as it was then, which differs from
801e0f9's only in formatting, the local-slots scenario (absent there too) and the new after-only
example. Both runs used the same machine, the same library files and the same settings, in
release builds.

The audio scenario needs crate internals, so it is an ignored test; at the baseline it came from
[`baseline-866eb73-capture-measurement.patch`](baseline-866eb73-capture-measurement.patch), the
same scenario against the baseline's unbounded channel.

## What the numbers say

**Fixed, with the evidence:**

- Concurrent saves: 469 to 493 of 800 failed at the baseline; none fail now, and the file is always
  one writer's whole text.
- Upload memory: 257 MB over the starting size for a 128 MB track, now about 2 MB (1.1 to 2.3).
- A 64 MB notes stream line: 65 MB held before it was found to be nonsense, now 0.28 MB at the
  median (0.09 to 0.58; 0.414 at 5543ea8) and refused at 1 MB. A 64 MB MCP message: 64 MB held,
  now about 3 MB and skipped with an error. 200,000 stray cancellations: 28 MB kept for good, now
  0.4 MB.
- Concurrency: 6 write-ups started at once put 11 to 12 transcriptions at Soniox together (16 to 18
  from three processes); now 4, from one process or three. Local jobs from three processes never
  overlap.
- MCP threads for 300 concurrent calls: 636 to 801 at the baseline, now 89 to 130 (8 workers, each
  search still using every core). Of the 300, 72 are taken (8 working, 64 waiting) and 228 are
  answered at once with a busy error instead of the server stopping reading; all 300 get an
  answer. That is the change that keeps cancellations and pings flowing while every worker is
  busy (`mcp::tests::with_every_worker_busy_and_the_queue_full_control_messages_still_get_through`).
- A stalled disk while recording: 39 MB of audio queued at the baseline, growing with the stall;
  now 3.1 MB on this fixture (120 s of two tracks at 50×, a 3 s stall), with what didn't fit
  dropped, reported, and kept as silence. The queue is bounded at 1024 chunks, so the figure
  depends on chunk size and the reused buffers, not on the stall's length.
- Kept transcripts now know their audio in full: a same-size edit in the middle of a track
  changes the fingerprint, which the first-and-last-megabyte hash missed. It costs 6.5 ms for an
  hour's track and 32 ms for five hours, page cache hot, once per track per write-up.

**Regressions, on purpose:**

- A save now flushes to disk: 0.69 ms for a small one instead of 0.017 ms, about 1,400 saves a
  second from one thread. The baseline's figure was the speed of a write that a power cut could
  lose. (The baseline's concurrent "saves per second" counts its failures as saves.)
- Bounding cloud work makes a backlog take longer: 6 write-ups at once took 6.2 s against the
  stand-in instead of 2.0 s, 9 from three processes 10.4 s instead of 2.0 s. One meeting at a time,
  the usual case, waits for nothing.
- An MCP client that sends more than 72 calls at once gets busy errors for the rest and must send
  them again, where the baseline made it wait.

**Unchanged:** library listing and lookups (0.8 ms for 600 meetings) and search are within noise of
the baseline.

The upload's time (15 ms against 61 ms) isn't a like-for-like speed-up: since 801e0f9 the
deletions at the stand-in happen when the transcript has been kept, which this scenario (calling
`transcribe_track` alone) leaves to the end of the run, outside the timing.

## Decided by measuring

The audit suggested caching `Library::meetings` and indexing lookups. At 600 hour-long meetings,
listing takes 0.8 ms, a lookup by id under 0.9 ms and a search that finds nothing 3.3 ms, page cache
hot. Nothing there is worth a cache that external edits, renames and hiding would have to
invalidate, so there is none. A library of tens of thousands of meetings, or a cold disk, might
change that; neither was measured.

Local transcription memory (models and a whole track's audio) wasn't re-measured: it needs the
models. It was measured before (the comment on `a_long_track` in `stt/local.rs`) and is unchanged
by this work, which adds no memory there.
