# Backend benchmarks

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
| scheduler | `backend_bench scheduler`, `local-slots` | how many transcriptions reach Soniox at once when 6 write-ups start together in one process, or 3 in each of 3 processes; how many local jobs overlap across 3 processes |
| mcp | `mcp_limits calls/line/cancels` | threads for 300 concurrent search calls; memory for one 64 MB message; memory for 200,000 cancellations of calls never made |
| audio | `capture::bench_slow_sink` (ignored test) | peak memory when the disk stalls for 3 s while 120 s of two tracks arrive at 50× real time |

Each process-level scenario ran 5 times in a fresh process; the library scenario 3 times. Tables
give the median across runs with the lowest and highest beside it.

## How it was run

```sh
# After: this branch, clean tree
scripts/bench-backend.sh docs/benchmarks/raw/after-<sha>.jsonl after-<sha>

# Before: 866eb73 in its own worktree, with the same harness copied in
git worktree add --detach ../bench-baseline-866eb73 866eb73
cp crates/runola-core/examples/backend_bench.rs ../bench-baseline-866eb73/crates/runola-core/examples/
cp crates/runola-cli/examples/mcp_limits.rs ../bench-baseline-866eb73/crates/runola-cli/examples/
cp scripts/bench-backend.sh ../bench-baseline-866eb73/scripts/
git -C ../bench-baseline-866eb73 apply "$PWD/docs/benchmarks/baseline-866eb73-capture-measurement.patch"
(cd ../bench-baseline-866eb73 && CARGO_TARGET_DIR=$PWD/target BENCH_DIR=<same dir as after> \
  scripts/bench-backend.sh <repo>/docs/benchmarks/raw/baseline-866eb73.jsonl baseline-866eb73)

python3 -I scripts/bench-compare.py docs/benchmarks/raw/baseline-866eb73.jsonl \
  docs/benchmarks/raw/after-<sha>.jsonl > docs/benchmarks/results.md
```

The audio scenario needs crate internals, so it is an ignored test; at the baseline it came from
[`baseline-866eb73-capture-measurement.patch`](baseline-866eb73-capture-measurement.patch), the
same scenario against the baseline's unbounded channel. Both runs used the same machine, the same
library files and the same settings, in release builds.

## What the numbers say

**Fixed, with the evidence:**

- Concurrent saves: 469 to 493 of 800 failed at the baseline; none fail now, and the file is always
  one writer's whole text.
- Upload memory: 257 MB over the starting size for a 128 MB track, now 2 MB.
- A 64 MB notes stream line: 65 MB held before it was found to be nonsense, now 0.3 MB and refused
  at 1 MB. A 64 MB MCP message: 64 MB held, now 3 MB and skipped with an error. 200,000 stray
  cancellations: 28 MB kept for good, now 0.5 MB.
- Concurrency: 6 write-ups started at once put 11 to 12 transcriptions at Soniox together (16 to 18
  from three processes); now 4, from one process or three. Local jobs from three processes never
  overlap.
- MCP threads for 300 concurrent calls: 636 to 801 at the baseline, now 107 to 129 (8 workers, each
  search still using every core).
- A stalled disk while recording: 39 MB of audio queued at the baseline, growing with the stall;
  now 3 MB at most, with what didn't fit dropped, reported, and kept as silence.

**Regressions, on purpose:**

- A save now flushes to disk: 0.69 ms for a small one instead of 0.017 ms, about 1,400 saves a
  second from one thread. The baseline's figure was the speed of a write that a power cut could
  lose. (The baseline's concurrent "saves per second" counts its failures as saves.)
- Bounding cloud work makes a backlog take longer: 6 write-ups at once took 6.2 s against the
  stand-in instead of 2.0 s, 9 from three processes 10.4 s instead of 2.0 s. One meeting at a time,
  the usual case, waits for nothing.

**Unchanged:** library listing and lookups (0.8 ms for 600 meetings) and search are within noise of
the baseline. An intermediate version of this branch made the search prefilter about a fifth slower
by copying every file to lower its case; scanning transcripts in place fixed that before these
measurements, and the prefilter now reads each file once.

## Decided by measuring

The audit suggested caching `Library::meetings` and indexing lookups. At 600 hour-long meetings,
listing takes 0.8 ms, a lookup by id under 0.9 ms and a search that finds nothing 3.3 ms, page cache
hot. Nothing there is worth a cache that external edits, renames and hiding would have to
invalidate, so there is none. A library of tens of thousands of meetings, or a cold disk, might
change that; neither was measured.

Local transcription memory (models and a whole track's audio) wasn't re-measured: it needs the
models. It was measured before (the comment on `a_long_track` in `stt/local.rs`) and is unchanged
by this work, which adds no memory there.
