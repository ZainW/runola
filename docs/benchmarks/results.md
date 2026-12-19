- Before: `baseline-866eb73` (866eb73d6bde8c40a3b7dcc6c94e915caee7e176, 1 changed tracked files: the measurement patch)
- After: `after-801e0f9` (801e0f9e0d66b3392fe0b226bcedcc9f66bb506d, 0 changed tracked files)
- Machine: Linux 7.2.8-9-omarchy x86_64; 32 cpus; btrfs at /home/zain/.t3/worktrees/runola/t3-6b188f49-84e7f2ed54dae993/target/bench-tmp
- Each process-level scenario ran 5 times, each in a fresh process; the library scenario 3 times; each library run and each fingerprint run is the median of 15 measured passes. Timings are the median across runs, the lowest and highest run in brackets.

### library

| measurement | | before | after |
|---|---|---|---|
| list every meeting (Library::meetings) | ms (median of 15, per run) | 0.808 (0.787–0.86) | 0.808 (0.801–0.821) |
| find by uid | ms (median of 15, per run) | 0.844 (0.828–0.855) | 0.848 (0.844–0.881) |
| find by title fragment | ms (median of 15, per run) | 0.867 (0.858–0.872) | 0.875 (0.854–0.884) |
| find last | ms (median of 15, per run) | 0.774 (0.772–0.797) | 0.785 (0.784–0.786) |
| list then search, common word, 30 hits | ms (median of 15, per run) | 1.13 (1.09–1.15) | 1.15 (1.14–1.15) |
| list then search, word in none | ms (median of 15, per run) | 3.27 (3.18–3.46) | 3.4 (3.15–3.45) |
| search only, word in none (meetings in hand) | ms (median of 15, per run) | 2.41 (2.39–2.44) | 2.43 (2.41–2.45) |
| prefilter every meeting (might_contain zebra) | ms (median of 15, per run) | 13.8 (9.78–14) | 13.3 (12.3–13.6) |

### save

| measurement | | before | after |
|---|---|---|---|
| set_notes 1x300 of 1000 B | failures | 0 | 0 |
| set_notes 1x300 of 1000 B | saves/s | 55806 (50558–58718) | 1386 (1350–1457) |
| set_notes 1x300 of 1000 B | ms per save, median | 0.0169 (0.0163–0.017) | 0.691 (0.668–0.705) |
| set_notes 1x300 of 1000 B | ms per save, p99 | 0.0228 (0.0207–0.041) | 1.06 (0.929–1.28) |
| set_notes 1x300 of 1000 B | final file whole | True | True |
| set_notes 1x100 of 262144 B | failures | 0 | 0 |
| set_notes 1x100 of 262144 B | saves/s | 27658 (21335–28310) | 1169 (1119–1279) |
| set_notes 1x100 of 262144 B | ms per save, median | 0.033 (0.0317–0.0394) | 0.836 (0.755–0.854) |
| set_notes 1x100 of 262144 B | ms per save, p99 | 0.0801 (0.0589–0.127) | 1.19 (0.998–1.42) |
| set_notes 1x100 of 262144 B | final file whole | True | True |
| set_notes 8x100 of 90000 B | failures | 493, 487, 491, 479, 469 | 0 |
| set_notes 8x100 of 90000 B | saves/s | 31791 (28114–44117) | 5810 (2853–5930) |
| set_notes 8x100 of 90000 B | ms per save, median | 0.243 (0.158–0.276) | 1.32 (1.3–1.34) |
| set_notes 8x100 of 90000 B | ms per save, p99 | 0.612 (0.504–0.775) | 1.88 (1.71–9.89) |
| set_notes 8x100 of 90000 B | final file whole | True | True |

### upload

| measurement | | before | after |
|---|---|---|---|
| soniox transcribe_track, 128 MB track | peak RSS over start, MB | 257 (257–258) | 1.75 (1.1–2.27) |
| soniox transcribe_track, 128 MB track | ms | 61.4 (47.9–74.9) | 14.6 (14.3–14.8) |
| soniox transcribe_track, 128 MB track | ok | True | True |

### sse

| measurement | | before | after |
|---|---|---|---|
| notes stream with one 64 MB event line | peak RSS over start, MB | 64.9 (64.9–65) | 0.277 (0.0938–0.582) |
| notes stream with one 64 MB event line | ms | 16.5 (16.2–17.2) | 0.815 (0.72–1.19) |
| notes stream with one 64 MB event line | outcome | bench returned no notes | bench's answer went wrong: a line ran past 1024 KB |

### scheduler

| measurement | | before | after |
|---|---|---|---|
| 1 process(es) x 6 cloud write-ups started at once | peak transcriptions at Soniox at once | 11, 12, 12, 12, 12 | 4 |
| 1 process(es) x 6 cloud write-ups started at once | failures | 0 | 0 |
| 1 process(es) x 6 cloud write-ups started at once | ms | 2005 (2003–4008) | 6232 (6227–6244) |
| 3 process(es) x 3 cloud write-ups started at once | peak transcriptions at Soniox at once | 16, 18, 18, 18, 17 | 4 |
| 3 process(es) x 3 cloud write-ups started at once | failures | 0 | 0 |
| 3 process(es) x 3 cloud write-ups started at once | ms | 2007 (2005–4008) | 10428 (10352–10482) |
| 3 processes x 3 local jobs holding the slot 150 ms | peak local jobs at once | not measured | 1 |
| 3 processes x 3 local jobs holding the slot 150 ms | ms | not measured | 1759 (1756–1760) |

### mcp

| measurement | | before | after |
|---|---|---|---|
| 300 search calls at once | calls answered | 300 | 300 |
| 300 search calls at once | of them, errors (busy, past the queue) | 0 | 228 |
| 300 search calls at once | peak threads | 760 (636–801) | 114 (89–130) |
| 300 search calls at once | ms | 405 (386–408) | 87.9 (86.4–94.3) |
| one 64 MB line | peak RSS over start, MB | 64.4 | 2.88 (2.58–3.27) |
| one 64 MB line | reply | {"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"not JSON: expected value at line 1 column 1"}} | {"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"a message longer than 4 MB was skipped"}} |
| one 64 MB line | ms | 9.38 (8.97–9.67) | 14.6 (14.3–15.5) |
| 200000 cancellations for unknown requests | peak RSS over start, MB | 28.1 (28–28.1) | 0.434 (0.422–0.684) |
| 200000 cancellations for unknown requests | later request answered | True | True |
| 200000 cancellations for unknown requests | ms | 137 (137–140) | 97.5 (96.5–99) |

### fingerprint

| measurement | | before | after |
|---|---|---|---|
| 15 MB track, whole file, SHA-256 | ms (median of 15, per run) | not measured | 6.47 (6.46–6.5) |
| 15 MB track, whole file, SHA-256 | a same-size edit in the middle changes it | not measured | True |
| 15 MB track, first and last MB only, FNV-1a (replaced) | ms (median of 15, per run) | not measured | 1.67 (1.67–1.68) |
| 15 MB track, first and last MB only, FNV-1a (replaced) | a same-size edit in the middle changes it | not measured | False |
| 72 MB track, whole file, SHA-256 | ms (median of 15, per run) | not measured | 32.1 (32.1–32.2) |
| 72 MB track, whole file, SHA-256 | a same-size edit in the middle changes it | not measured | True |
| 72 MB track, first and last MB only, FNV-1a (replaced) | ms (median of 15, per run) | not measured | 1.69 (1.68–1.7) |
| 72 MB track, first and last MB only, FNV-1a (replaced) | a same-size edit in the middle changes it | not measured | False |

### audio

| measurement | | before | after |
|---|---|---|---|
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | peak RSS over start, MB | 39.1 (38.9–39.1) | 3.1 (3.1–3.2) |
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | chunks dropped | – | 18973 |
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | s | 4.6 (4.6–4.63) | 3.56 |

## Release baseline, 2026-12-18

**Start with search.** Typing five letters stalled the filter for one frame in every run.
The median worst frame took 59 ms even though p99 was under 2 ms. Opening 20 meetings
and then running 20 searches added 200 MiB of RSS. Clearing the filter didn't give it back.

- Source: `6ca21ca`, measurement code only. [Raw trials and spreads](raw/2026-12-18-baseline.json)
  · [How to reproduce](README.md#window-processes-and-audio-linux). The tables above belong to
  the earlier backend audit; they aren't a comparison with this build.
- Artemis, Ryzen AI Max+ 395, 32 logical CPUs, Linux 7.2.15, btrfs, Rust 1.100.1, Rune
  `f7c0022`. A separate first-frame check found `/dev/dri/renderD128` and the Radeon Vulkan
  driver in the test process. The driver, fonts and test runner count toward window memory.
- Unless marked otherwise, **N = 5**, median (min–max) across processes. Warm filesystem,
  fresh process and app caches. No OS cache flush. Each trial records `uptime`. The desktop
  batch saw one-minute loads of 6.98–10.25. Batches overlapped on this shared machine;
  file PSS in particular changed as other processes mapped the same libraries.

### Launch

| meetings | spawn to first pixels, ms | GPU setup, ms | open + summaries, ms | first frame CPU, ms |
|---:|---:|---:|---:|---:|
| 0 | 473 (447–528) | 448 (426–495) | 1.87 (1.75–2.10) | 16.8 (15.4–26.8) |
| 600 | 465 (425–488) | 436 (390–461) | 3.98 (3.79–9.47) | 19.2 (17.9–20.9) |
| 3,000 | 468 (463–672) | 431 (430–618) | 8.81 (8.38–16.4) | 23.5 (20.9–32.9) |

Fresh headless launch after a throwaway launch primed the shader cache. Rune finished a
blocking pixel readback before the first frame report; the next tick verified the pixels.
There is no monitor presentation time here. GPU setup includes adapter selection, renderer
creation and offscreen buffers. It took 618 ms of the 672 ms outlier. Library size changed
open time but the three launch ranges overlap.

The 672 ms launch and 121 ms filter frame prompted a fresh `--only window --runs 3`
at load 5.68–7.44. The 3,000-meeting launch took 464 (438–475) ms. Worst filter and
palette frames took 58.3 (56.2–62.1) and 52.6 (52.3–55.2) ms; each still exceeded
16.7 ms exactly once per run. Open/search RSS grew 200.06 (199.99–200.21) MiB.
The original outliers remain in the five-run summary. `repeat` holds the independent check.

### Window

CPU wall ms through submission, not GPU execution time. Each row uses 120 frames after
warmup except opens (20 distinct selections), typing (101 frames including debounce) and
recording (600 ticks). Counts are per run; a single number means all runs agreed.
The JSON also gives p50/p95/p99 for **view, layout, paint, text, poll, update and encode**.
The stages overlap. A frame can reuse the previous view and layout.

| scene | p50 | p95 | p99 | worst | >8.3 / >16.7 ms |
|---|---:|---:|---:|---:|---:|
| Home rebuild | 0.196 (0.185–0.279) | 0.219 (0.203–0.751) | 0.321 (0.212–1.03) | 0.394 (0.217–1.06) | 0 / 0 |
| 2 h transcript rebuild | 0.473 (0.448–0.655) | 0.600 (0.469–0.954) | 0.746 (0.499–1.21) | 0.879 (0.532–1.49) | 0 / 0 |
| Open, first visit | 5.19 (4.10–6.06) | 7.32 (5.15–7.51) | 12.3 (11.1–14.1) | 12.3 (11.1–14.1) | 1 / 0 |
| Sidebar wheel | 0.269 (0.247–0.314) | 0.964 (0.902–1.25) | 1.34 (0.996–1.64) | 1.59 (1.07–1.85) | 0 / 0 |
| Transcript wheel | 0.268 (0.243–0.288) | 1.20 (1.05–1.23) | 1.64 (1.11–2.36) | 1.92 (1.13–4.05) | 0 / 0 |
| Filter `pilot` | 0.279 (0.148–0.317) | 1.18 (0.806–1.40) | 1.79 (1.42–2.47) | 59.0 (58.2–121) | 1 / 1 |
| Palette `pilot` | 0.245 (0.218–0.625) | 1.20 (1.18–1.68) | 2.07 (1.98–2.95) | 51.4 (47.0–60.1) | 1 / 1 |
| Playback | 0.541 (0.537–0.575) | 0.845 (0.594–1.06) | 1.23 (1.22–1.42) | 1.59 (1.24–1.79) | 0 / 0 |
| Recording, 60 s at 10 Hz | 2.93 (2.87–2.95) | 4.17 (3.92–4.99) | 5.09 (4.72–5.68) | 5.98 (5.86–8.22) | 0 / 0 |
| Recording, unpaced control | 1.48 (1.47–1.53) | 1.81 (1.69–2.33) | 2.40 (1.84–3.15) | 3.82 (2.77–4.51) | 0 / 0 |
| Settings | 0.346 (0.343–0.476) | 0.402 (0.365–0.632) | 0.476 (0.378–0.840) | 0.478 (0.378–0.901) | 0 / 0 |
| People | 0.910 (0.886–0.929) | 0.985 (0.904–1.23) | 1.05 (0.921–1.43) | 1.52 (0.972–2.23) | 0 / 0 |
| Action items | 3.39 (3.34–3.75) | 3.81 (3.58–4.35) | 4.26 (3.86–5.03) | 4.55 (4.04–5.04) | 0 / 0 |

### Window memory

MiB. Compare checkpoints within the same process. The idle startup case has a running
overview indexer. The open/search and overlay sequences each start in their own process.
`malloc` estimates live heap plus allocator caches. It doesn't measure GPU allocations.

| checkpoint | RSS | PSS | anonymous PSS | file PSS | malloc |
|---|---:|---:|---:|---:|---:|
| Empty, first frame | 71.08 (70.88–71.27) | 50.96 (36.09–56.61) | 10.62 (10.61–10.64) | 40.33 (25.47–45.97) | 4.985 (4.98–4.986) |
| 600 idle | 79.96 (79.79–80.34) | 65.41 (44.78–65.86) | 18.54 (18.28–18.60) | 47.12 (26.18–47.41) | 10.74 (10.73–10.74) |
| 3,000 idle | 98.73 (97.77–100.2) | 83.47 (63.41–85.71) | 37.46 (36.19–38.34) | 47.09 (25.95–47.37) | 23.58 (23.58–23.59) |
| Before opening | 76.55 (76.29–76.80) | 41.59 (40.07–62.12) | 15.57 (15.53–15.59) | 26.03 (24.49–46.56) | 8.449 (8.445–8.454) |
| 20 opened | 101.3 (101.2–101.6) | 66.08 (64.59–87.02) | 39.64 (39.63–39.66) | 26.45 (24.94–47.37) | 31.68 (31.67–31.76) |
| Then 20 searches, cleared | 276.5 (276.3–277.1) | 241.6 (239.7–262.1) | 214.7 (214.6–215.0) | 26.54 (25.07–47.44) | 214.0 (214.0–214.1) |
| Before overlays | 75.75 (75.70–76.29) | 40.86 (39.75–61.21) | 15.05 (14.97–15.07) | 25.81 (24.71–46.14) | 8.514 (8.509–8.519) |
| Settings + palette closed 10× each | 79.12 (78.90–79.60) | 43.99 (42.96–64.51) | 17.80 (17.71–17.91) | 26.19 (25.08–46.59) | 11.57 (11.48–11.65) |
| Closed 20× each | 79.12 (78.93–79.62) | 44.01 (42.96–64.51) | 17.82 (17.71–17.91) | 26.19 (25.08–46.59) | 11.26 (11.18–11.27) |
| Recording fixture, 1 s | 77.65 (77.39–101.6) | 63.14 (57.60–83.19) | 16.08 (16.06–33.07) | 47.07 (41.54–50.12) | 9.797 (9.788–9.926) |
| Recording fixture, 60 s | 77.76 (77.48–101.5) | 63.01 (41.87–87.12) | 16.19 (16.16–33.07) | 46.82 (25.68–54.05) | 9.764 (9.762–9.889) |

The recording batch ran separately without the launch warmup. Its first process already
used 101.6 MiB at 1 s; the next four started below 78 MiB. Within-process RSS changed by
only +0.098 (−0.027 to +0.109) MiB. The paced fixture spent 2.62 (2.58–2.64) ms in update,
versus 1.42 (1.41–1.45) ms without waits. Use the wall-paced case for decisions. Neither
fixture runs an encoder; the separate capture test below does.

### Core, CLI and MCP

Warm files. Each CLI call starts a process. MCP requests share a server after initialization.
The JSON includes every original `bench` row. CLI peaks come from separate calls on the
library with a two-hour last meeting, so `show last` does more work in the memory run.

| measurement | ms | peak RSS, MiB |
|---|---:|---:|
| Core list 600 | 0.814 (0.719–0.854) | — |
| Core summaries | 0.778 (0.731–0.842) | — |
| Core search, 30 hits | 0.354 (0.333–0.384) | — |
| Core search, no hits | 2.17 (2.01–2.25) | — |
| `runola --version` | 1.33 (1.12–1.90) | 11.1 (10.8–11.4) |
| `runola-cli --version` | 1.08 (0.94–1.34) | 8.01 (7.59–8.13) |
| `runola list --limit 1000` | 2.91 (2.79–3.31) | 14.5 (14.2–14.8) |
| `runola search pricing` | 3.21 (3.07–3.53) | 16.9 (15.6–17.1) |
| `runola search zebra` | 6.65 (6.35–6.97) | 19.4 (18.3–20.1) |
| `runola show last` | 4.19 (3.95–4.65) | 16.3 (15.5–16.9) |
| `runola status` | 2.77 (2.52–2.96) | 14.6 (14.3–15.4) |
| `runola todo` | 4.27 (4.06–5.78) | 14.9 (14.3–15.4) |
| MCP initialize | 1.64 (1.52–1.88) | — |
| MCP first transcript page | 1.23 (1.09–1.25) | — |
| MCP spawn, list, search, all 1,200 lines, exit | 16.5 (16.4–18.5) | 20.2 (20.1–20.8) |

The old serial read-all benchmark took 559 (555–567) ms. It guesses names for *every*
meeting. `engine.rs:1200` defers that work until selection. Use the filter and palette
rows for window latency. The full MCP session used 45.7 (44.8–46.3) ms of CPU, including
parallel searches. Its wall time includes the client parsing replies and checking cursors.

### Audio

Load 5.98–11.61. Fresh process per step. Elapsed time covers the operation; CPU and
peak RSS cover the child process including setup. Speech starts with unloaded models.

| operation | elapsed | CPU seconds | peak RSS, MiB |
|---|---:|---:|---:|
| Import 60 min stereo AAC | 29.4 (22.9–32.7) s | 23.05 (22.85–23.12) | 8.97 (8.45–9.18) |
| Write up imported track, loopback | 21.8 (20.3–165.2) ms | 0.0203 (0.0180–0.0242) | 28.0 (27.5–28.9) |
| Transcribe + diarize 5 min | 10.71 (10.39–10.88) s | 78.42 (78.11–81.12) | 1,548 (1,546–1,550) |

All imports finished within 100 ms of the expected audio duration and wrote 13,670,054
bytes of Opus without a damage warning. The loopback server buffered the upload in the
same process and returned two transcript lines. The saved notes contained “Ship Friday”.
This measures local pipeline overhead, not a provider. The 165 ms outlier used only
24 ms of CPU. The import CPU range was also much tighter than wall time; don't attribute
the elapsed spread to the codec without measuring waits.

**Repeat under I/O pressure:** a fresh import took 75.2 s wall for 22.9 s CPU (N = 1).
Five fresh processes writing up separate copies of that track took 93.1 (20.2–14,908) ms
at load 11.15–11.46. Even the 14.9 s case used only 0.18 s CPU. The system-wide
`/proc/pressure/io` snapshot just after the repeat showed 26.21% full stalls over 60 s,
versus 0.00% CPU “some” pressure. This implicates storage contention but doesn't locate
the wait. See `audio_repeat` in the raw file. Check I/O pressure and time the durable
writes at `runola-core/src/store.rs:1069` before comparing pipeline wall times. Preserve
the durability guarantees.

Local Parakeet and Sortformer ran at **0.0357 (0.0346–0.0363) real time**, with 44
utterances each run and speech past 290 s. CPU time exceeds wall time because inference
uses multiple cores. The looped two-speaker clip checks work and throughput, not accuracy.

The real capture test ran five private graphs concurrently at a starting load of 19.81.
Each recorded a 440 Hz tone from its own null sink for 300.3 (300.3–300.4) seconds with
an intentionally silent virtual mic. System peak was 0.0884 in all five. The recorder
used **1.85% (1.78–1.90%) of one CPU** and **12.34 (12.10–12.59) MiB RSS** in steady
state. This excludes the graph, player, window and hardware drivers. No trial reached
the desktop audio server.

### Linux release size

One deterministic measurement per build. `scripts/package.sh:32` builds both packages
together and copies unstripped binaries. `strip -o` wrote separate copies. `cargo-bloat`
was unavailable. `size -A` reported 45,387,683 bytes of `.text` and 9,927,600 of `.rodata`
for the packaged app.

| binary | packaged bytes | stripped bytes | defined symbols |
|---|---:|---:|---:|
| runola | 84,066,424 | 66,722,192 | 139,775 |
| runola-cli | 25,422,160 | 20,620,256 | 42,288 |

`cmp` and `nm --defined-only` matched with and without the test module for both packaged
binaries. The app's symbol listing hashed to `bbabd326c6b60344ac38708bc4d454c25a4cf351eb7440d5194ac4d1b69be9f9`.
Building `-p runola` alone also matched the saved pre-patch executable byte for byte:
84,067,880 bytes, 139,773 symbols, SHA-256 `161766577d3a3fb0006460d19ede1818d4a8f67ad4e860d4943273dac4c04d99`.
Keep Cargo's package selection the same when comparing sizes.

### Round two, ranked

These are hypotheses and acceptance targets, not measured improvements. Rerun on the
merged tree before starting: in particular, `nl/search` and `nl/rune` may already have
removed the causes. Paths below are relative to `crates/`, except Rune's own sources.

1. **Keep search off the window thread.** Worst poll alone: filter 44.7 (43.8–107) ms,
   palette 44.1 (40.6–52.2) ms. `runola/src/main.rs:128`, `app.rs:1301` and
   `palette.rs:729` synchronously prefilter, load and join workers. Give the latest query
   a generation, cancel obsolete work and publish bounded results. Aim to remove roughly
   40 ms from the blocking frame. Validate worst frame **and** time to correct results,
   including Enter during debounce, stale answers and clearing. Coordinate `nl/search`,
   `nl/keys` and `nl/app-design`.
2. **Stop retaining every transcript after search.** RSS rose 200.0 (199.94–200.34) MiB
   over the combined sequence; anonymous PSS rose from 15.6 to 215 MiB. `pilot` loaded
   600/600 in all five probes. `runola/src/engine.rs:1194` keeps source and display text
   (34.47 MiB each, identical every run); `runola-core/src/search.rs:90` builds lowercase
   text too. Keep snippets and offsets for closed meetings and bound full documents by
   bytes. One duplicate alone accounts for 34 MiB of payload; target ≥100 MiB lower RSS
   across the sequence. Check repeat-query latency, edits, renames and reopening exact
   lines. Coordinate `nl/search`, `nl/reliability` and `nl/cli` on shared search code.
3. **Separate GPU setup from the first usable window.** At 600 meetings Rune spent
   436 ms of 465 ms setting up graphics. In Rune `src/tooling/headless.rs:284` and
   `src/render.rs:475`, time device creation separately from pipelines, then try deferring
   unused pipelines. Target 100 ms off cold-process launch. Require the gain on a native
   window too, with no hitch on the next interaction. The headless result alone can't
   justify changing native startup. Coordinate `nl/rune`.
4. **Avoid rebuilding action item keys while nothing is changing.** View alone took
   2.99 (2.96–3.06) ms. Filtering and sorting took 1.64 (1.61–1.71) ms; a single pass
   through `lingers` took 0.563 (0.539–0.626) ms even with no pending marks.
   `runola/src/overview.rs:285–304` normalizes owner and text inside the sort. Skip it
   for an empty set and compute each key once otherwise. Reuse counts across
   `ui/action_items.rs:21` and `ui/sidebar.rs:90` (0.307 (0.293–0.343) ms per count).
   Target ≥1.5 ms off a rebuild. Test ordering, Mine, undo and the People badge.
   Coordinate `nl/app-design` and `nl/keys`.
5. **Delay speaker guesses until after the first meeting paint.** One guess pass costs
   0.805 (0.796–0.943) ms versus 0.104 (0.101–0.106) ms to parse one transcript.
   `runola/src/app.rs:1230` calls `runola-core/src/speakers.rs:43` on selection. Try
   keyed background guesses for unnamed speakers; aim to recover 0.7 ms of the
   1.34 (1.25–1.42) ms median open poll. Check all 20 opens, rapid switches and manual
   renames. Layout and paint also contribute, so this alone won't fix the worst open.
   Coordinate `nl/search` and `nl/app-design`.
6. **Reduce the 1,548 MiB local speech peak.** `runola-core/src/stt/local.rs:78,119,136` caches
   both models and calls diarization after recognition. Measure live memory at the phase
   boundary; try dropping the recognizer session before diarization and releasing weights
   after the last track. Target 250 MiB less peak without reloading models per chunk.
   Check both tracks, words, times, speaker continuity and RTF. Splitting the diarizer
   input would reset speaker identities. Coordinate `nl/reliability`.
7. **Overlap decoding and encoding on long imports.** One hour costs 23.05 CPU seconds.
   `runola-core/src/import.rs:446–476`
   decodes, resamples and feeds the Opus writer serially. First time those stages separately.
   If both are substantial, try a bounded queue to `audio.rs:165`. Target a 20% shorter
   import on a quiet disk with under 5 MiB extra RSS. Verify duration, channel mix, corrupt packets,
   cancellation and cleanup, not just throughput. Coordinate `nl/reliability` and `nl/cli`.

### Already fast enough on this fixture

Leave list and lookup caches alone: listing and each lookup are under 1 ms at 600 meetings.
Neither wheel path, steady playback, Home, Settings, People nor the recording fixture
crossed 8.3 ms in the baseline. The overlay RSS increase had already leveled off at ten
cycles. The CLI and paged MCP read stayed below 21 MiB peak. Capture used under 2% of
one core. Revisit these if the workload changes; the measurements don't cover cold disks,
real microphones, physical presentation or much larger libraries.

### window search

- Before: `6ca21ca`, synchronous search. After: search worker with a 24 MiB text cache.
- Machine: Linux 7.2.15-4-omarchy x86_64; 32 cpus; btrfs. 600 hour-long meetings, 600 turns each,
  made by `cargo run --release -p runola-cli --example bench -- --make <dir>`.
- `RUNOLA_LIBRARY=<dir> cargo test --release -p runola -- --ignored --nocapture first_search`.
  Five runs per build in fresh, alternating test processes on the same library. After the
  change, the test times the window's search dispatch and result handling separately from
  the wait for the worker; it lets every query finish and checks the results. The typing
  pause and rendering are outside both measurements.

| measurement | | before | after |
|---|---|---|---|
| first sidebar search for `pricing` | ms in window update | 39.66 (37.60–105.34) | 0.2183 (0.1975–0.4162) |
| first sidebar search for `pricing` | ms until results applied | 39.66 (37.60–105.34) | 25.02 (23.98–41.77) |
| sidebar typing `pricing` after the first searches | ms in window update, worst keystroke | 0.69 (0.57–1.32) | 0.29 (0.26–0.45) |
| palette typing `pricing` from cold | ms in window update, worst keystroke | 30.70 (26.84–42.96) | 0.2067 (0.1326–0.2575) |
| whole search test process | peak RSS, MiB | 277.24 (272.29–290.60) | 64.66 (64.12–64.97) |

#### Search worker follow-up

Five fresh, interleaved runs per build of the same `first_search` test and library. Logical
reads are Linux `/proc/<pid>/io` `rchar`, including reads served from the page cache; they are
not physical disk traffic. The new test also waits for the details of a meeting that the sidebar
auto-opens. The 24 MiB text cache is unchanged; each surface can reuse up to 1 MiB of recent results.

| measurement | | synchronous (`6ca21ca`) | original worker (`8dee6eb`) | follow-up |
|---|---|---|---|---|
| first sidebar search for `pricing` | ms in window update | 37.85 (36.60–42.08) | 0.180 (0.172–0.188) | 0.308 (0.208–0.371) |
| first sidebar search for `pricing` | ms until results applied | 37.85 (36.60–42.08) | 22.49 (21.64–23.93) | 27.60 (25.10–31.19) |
| palette typing `pricing` from cold | ms in window update, worst keystroke | 28.41 (27.71–29.71) | 0.150 (0.137–0.210) | 0.149 (0.127–0.203) |
| whole search test | s | 0.19 (0.19–0.20) | 1.15 (1.15–1.19) | 0.31 (0.30–0.33) |
| whole search test | logical reads, MB | 377.43 (377.43–377.43) | 4871.11 (4871.11–4871.11) | 876.55 (876.55–876.55) |
| whole search test | peak RSS, MiB | 273.54 (268.84–276.03) | 63.38 (62.63–64.52) | 64.61 (63.40–64.85) |

The fixed pool and narrower searches cut total time and reads relative to the first worker.
The synchronous version still does less total work on this sequence because it retains the
whole library's text once read. The follow-up keeps that text bounded and may have to read it again.

## Round two: merged window, 18–19 December 2026

`raw/2026-12-18-merged.json` is clean `5ba2049`, before instrumentation changes:
106 trials, five repetitions except size, no errors or skips. Compare it with
`raw/2026-12-18-baseline.json` using `scripts/perf.sh --compare`. Medians (min–max):

| Measure | Master | Merged |
|---|---:|---:|
| 600 meetings to headless pixels, ms | 465 (425–488) | 454 (441–502) |
| Home rebuild, ms | 0.196 (0.185–0.279) | 0.319 (0.313–0.338) |
| Live, 10 Hz, ms | 2.93 (2.87–2.95) | 4.31 (4.20–4.35) |
| Worst filter poll, ms | 44.7 (43.8–107) | 0.25 (0.23–0.32) |
| Worst palette poll, ms | 44.1 (40.6–52.2) | 0.22 (0.20–0.32) |
| Open 20, search 20: RSS growth, MiB | 200 (199.94–200.34) | 53.54 (53.39–53.93) |
| Action items, ms | 3.39 (3.34–3.75) | 3.50 (3.45–3.50) |
| Opening, median frame, ms | 5.19 (4.10–6.06) | 3.56 (3.53–5.74) |
| Local speech, MiB peak | 1548 (1546–1550) | 1548 (1546–1551) |
| Import CPU, s | 23.05 (22.85–23.12) | 22.83 (22.51–24.46) |
| Stripped app, bytes | 66,722,192 | 75,327,952 |

Load rose from 1.26 before launch to 94.69 on 32 CPUs. Keep the 2,511 ms filter frame,
683 s import and 72 s write-up in the raw record. Five fresh imports still took 38–187 s
for 24–28 s CPU. Linux full I/O pressure exceeded 80% over a minute during follow-up work.
Wall time under those conditions can't establish a win. For each code decision we alternated
builds on the same generated inputs, reversing the order every pair. N=5 per build unless noted.
`raw/2026-12-19-experiments.json` records these runs, their build labels, the matched output
hashes and the speech trace. In `sequence`, `true` is sidebar, `false` palette. The timing
unit is ms unless shown otherwise; `wall` and `CPU` in the search comparisons are seconds.

The first seven priorities stayed in order. Search blocking is down, but the new worker
still reads more than twice as much. Keeping 600 meetings instead of 20 exposes a larger
memory problem. Launch still dominates the first frame. New static surfaces are below
1.1 ms each on the repeat, behind the action list. The paced live page is slower than
master but still within its 100 ms tick. Size came last to avoid changing the build for
the other comparisons.

### Ranking and decisions

1. **Memory after use, `98e1f9d`.** The merged search worker owns the lowercase indexes,
   with text limited to 24 MiB and recent results to 1 MiB per surface. Regular manual opens
   still kept 600 pages, including 36,139,000 bytes each of source and display strings,
   about 492 kB in document runs, and guess slots (no actual suggestions on this fixture).
   The guesser's lowercase tokens are temporary. Give saved inactive pages a zero-byte text
   budget on navigation. Keep metadata, fixtures, recordings, active editors including failed
   saves, playback and write-ups. A return Home after opening all 600 took RSS from
   155.1 (155.0–155.5) to 23.6 (23.4–23.8) MiB, anonymous PSS from 139.2 (139.16–139.18)
   to 7.51 (7.46–7.51). This prevents accumulation; it doesn't force allocator pages back
   to the OS. The window's 20+20 RSS increase fell from 53.9 (53.4–54.4) to 49.3
   (49.1–49.8). Reopening cost 0.82 (0.82–0.84) → 1.00 (0.99–1.03) ms before step 5.

2. **Total search work, `388e094`.** A repeat of `first_search` on the round-one
   release test binary and merged build measured 0.201 → 0.301 s **elapsed**, 1.53 → 1.38 s
   **CPU** across threads and 377.43 → 876.55 MB logical reads. Master held all text;
   the worker also waits for the automatically opened page. In the separate 600-page cold
   `pricing` probe, dispatch took 0.12 ms, worker plus wake 29.9 ms, application 0.22 ms
   and preparing/opening the top hit 3.19 ms. These are medians of components, not a sum
   of medians. Debounce and display time are outside that measurement.

   Candidate narrowing already existed, but `hamburg nee` reread 71 MB. When a longer
   ASCII prefix still starts at the first match and that preview includes the rest of the line,
   only move the highlight end. Otherwise use normal matching. This reduced that step to
   38 MB. The full test fell from 876.55 to 638.87 MB (constant to two decimals) and from
   1.57 (1.46–1.73) to 1.10 (0.94–1.25) CPU seconds. Wall 385 (329–435) → 313 (236–349)
   ms overlaps. All 3,081,065 bytes of ordered hit dumps matched. Don't display a provisional
   subset: a previous first match can disappear while a later one still qualifies. The last
   complete set stays visible until the new one is ready. Worst typing 0.44 (0.41–0.49)
   → 0.53 (0.35–0.82) ms. A busier seven-pair repeat had 1.44 and 1.43 ms outliers:
   the 1 ms goal isn't a hard scheduling guarantee. At load 8–9, seven more pairs gave
   0.48 (0.39–0.71) → 0.40 (0.34–0.66) ms for typing. The separate cold `pricing`
   query still had a slow first pair (3.66 → 4.07 ms blocked). The other six stayed
   below 0.58 ms. Worker plus wake took 28.51 (25.09–48.23) ms after the change,
   applying results 0.17 (0.16–0.20) ms, opening the top hit 3.24 (2.86–4.37) ms.

3. **Launch: no app change.** Removing all six fonts for diagnosis changed headless
   466 (452–573) to 459 (378–649) ms, within noise and visually unacceptable. The
   first layout took 8.6 ms with fonts. `AppSpec` doesn't set MSAA, request special
   pipelines or prewarm shaders. `RUNE_PIPELINE_CACHE=on` vs `off` in a warmed sandbox
   gave 479 (452–546) vs 464 (425–572) ms. Most time elapsed *before* the adapter mark.
   Moving the 4.9 ms library open to `init_send` can't explain it. Native Linux already defers GPU
   work. See the unfiled issue below.

4. **Action items, `a8529a0`.** Ignore meetings without pending ticks before normalizing
   owner/text, keep the overview order until a tick needs repositioning, and count just
   the open flags in the sidebar. Filter/sort fell from 1.64 (1.55–2.50) to 0.006
   (0.006–0.010) ms. Full rebuild 3.77 (3.55–5.59) → 1.15 (1.04–1.43) ms. People also
   fell from 1.06 (1.03–1.14) to 0.73 (0.71–1.00) ms. Home overlapped. The quieter
   repeat confirmed the item-page gain: 4.11 (3.89–4.40) → 1.09 (1.06–1.16) ms.

5. **Opening, `944da12`.** The header and transcript need suggestions on frame one.
   Borrow already-lowercase ASCII words instead of postponing guesses. Reopen 1.00
   (1.00–1.05) → 0.78 (0.78–0.85) ms, open poll 1.25 (1.15–1.41) → 0.99
   (0.91–1.10) ms. Full frame 4.00 (3.57–5.83) → 3.65 (3.35–5.54) ms overlaps.
   A three-way repeat gave 0.82 → 1.02 → 0.79 ms for merged, page release and
   borrowed words, with 139.18 → 7.51 → 7.00 MiB anonymous PSS back at Home.

6. **Speech: reverted.** The session was already dropped. Dropping the recognizer weights
   then too moved peak RSS 1547.5 (1546.1–1548.9) → 1547.7 (1546.1–1548.0) MiB,
   RTF 0.0374 (0.0347–0.0395) → 0.0353 (0.0348–0.0372), both within noise. All ten
   serialized outputs matched the reference byte for byte (44 utterances, speaker, start,
   end and text). In a separate 50 ms `/proc` trace the peak came at 1.57 s, roughly
   839 MiB anonymous plus 714 file-backed, before Sortformer mapped at 6.91 s.
   `transcribe.cpp` owns the active inference workspace. A two-track meeting uses the
   recognizer again for the mic; releasing it early would force a reload.

7. **Import: keep it serial.** With `import-timing.patch`, thread CPU for an hour of
   44.1 kHz stereo AAC was 1.97 (1.84–2.15) s decoding and mixing, 0.64 (0.61–0.67) s
   resampling, 21.89 (20.97–22.72) s measuring the peak and feeding the Opus writer.
   Total CPU 24.57 (23.47–25.63) s includes demux and clock reads. Even perfect overlap
   hides only about 2.6 s. Wall 53.0 (25.1–199.0) s; final track sync alone 0.061
   (0.001–1.40) s. That sync doesn't explain all the waiting. A producer queue would add
   memory and cancellation paths for a gain below the observed wall-time spread.

8. **Package size, `d6f98b4`.** `scripts/package.sh` builds both binaries together on Linux.
   Neither it nor `release.yml` had a separate symbol upload. Keep the original unstripped
   binaries and measure GNU `strip` on copies. `cargo bloat --release -p runola --crates`
   estimates 6.6 MiB of text in Rune runtime, 4.6 in std, 2.5 in Rune host and 2.4 in
   runtime paint. Duplicate bitflags, nom, shlex and syn versions include build tools.
   Even summing *all* text symbols containing `::fmt::` with `nm -SC` gave 628 kB,
   including Jiff parsers. Neither justifies a dependency or release profile change.

   Select the desktop features Runola uses, including the kit's menu, text editing,
   spellcheck, accessibility, native dialogs, CPU boot, precompiled shaders and layer
   effects. Runola uses its own audio path. Removing unused media, image codecs, runtime
   WGSL compilation and extra kit features cut 94,176,880 → 91,292,600 bytes unstripped
   and 75,325,264 → 73,122,864 stripped. These are file lengths, one build each. The
   WGSL and media symbols alone accounted for about 1.1 MB. Headless launch 474
   (457–512) → 465 (461–552) ms and Home 0.35 (0.33–0.51) → 0.34 (0.33–0.50) ms
   overlap. One filter poll took 21.74 ms. A fresh five pairs gave worst filter polls
   0.31 (0.23–0.45) → 0.25 (0.23–0.32) ms and worst typing 0.46 (0.34–0.57) →
   0.46 (0.36–0.57) ms. The Mac build was cross-checked, not run.

### New scenes

Fresh merged test processes, five runs each, 120 frames after warmup. Times below use
the interleaved repeat because the initial menu run ranged from 0.95 to 3.81 ms. Count
allocations separately; the frame-thread median counts were identical across runs.

| 600 meetings | CPU frame ms, median (range) | calls/frame | bytes requested/frame |
|---|---:|---:|---:|
| Home | 0.34 (0.33–0.37) | 821 | 103,019 |
| Recording with both 120-sample histories | 0.55 (0.53–0.93) | 909 | 200,222 |
| Palette, 30 commands before availability checks | 0.87 (0.85–0.95) | 1,384 | 226,199 |
| In-window menu, 40 rows | 0.99 (0.92–1.05) | 1,888 | 334,474 |

These are forced rebuilds at 60 simulated Hz. The one-minute recording case above
uses wall pacing at 10 Hz. Neither measures recording devices. An interleaved repeat
of the merged filter gave a worst frame of 11.63 (10.10–16.17) ms, well below the
2,511 ms outlier. The full result dump and screenshots check behavior separately.

### Launch: first pixels and the first complete frame

Two numbers, kept apart. **First pixels**: anything of the real window is on screen.
**First complete frame**: everything the GPU's frame shows is. The 453 ms above is neither
in a window: it is the headless harness, which has no window and waits for a GPU.

On Linux, Rune at `1ad86917` paints a window's first frame on the CPU and puts it on screen
before any GPU exists (`rune-cpu-boot`, on by default as `CpuFirst::Auto`, and Runola builds
with the `cpu-boot` feature). It is not a splash or a skeleton: it is the app's own view,
laid out and painted from the same draw list and the same glyph masks the GPU would use, at
the restored window size. A thread makes the GPU afterwards and takes the window over.

| 600 meetings, N=5, load 3.6–4.7 | spawn to pixels, ms | of which GPU setup, ms | first frame CPU, ms |
|---|---:|---:|---:|
| Headless, waits for the GPU (`fonts start 600`) | 453.6 (436.3–464.5) | 433.5 (417.4–443.1) | 12.8 (12.4–13.0) |
| Headless, the CPU's frame (`CPU painter start 600`, `RUNE_CPU_FIRST=only`) | 19.7 (18.6–20.2) | 0.2 | 12.1 (11.5–12.4) |

Both end in a blocking one-pixel readback, not a monitor. Painting on the CPU took no more
of the main thread than encoding for the GPU did, so the early frame doesn't push the GPU's
frame back. `gpu.adapter` arrives at 434.2 (419.4–443.6) ms of the 453.6: the device, every
pipeline, the buffers and the frame fit in the last 20 ms, so creating fewer pipelines, or
later, has at most that to give, and only where something waits for the GPU.

**In a window.** The shipped binary (release, default features) in a private Xvfb, each run
in its own sandbox with 600 meetings and the state a second launch has. The time is from
spawn to the first change of the window's own pixels in the X server's framebuffer, polled
every 0.5 ms. N=7, builds alternated, load 5.1–12.3 (other builds were running). One run
of 56 gave no reading and is left out.

| What the session bus offers | before `6799934` | after |
|---|---:|---:|
| No session bus | 52.9 (46.6–69.9) | 56.6 (52.4–73.2) |
| A settings portal that answers at once | 49.9 (47.6–55.0) | 49.5 (42.8–64.5) |
| A bus with no settings portal on it | 119.5 (118.6–128.3) | 50.0 (47.1–55.2), N=6 |
| A portal that takes 300 ms over its first answer | 331.2 (326.9–332.9) | 330.1 (326.6–344.3) |

That frame is the complete window: in six launch states (Home light and dark, a restored
760×460 window, the sidebar hidden, first launch with the walkthrough over Home in both
themes) the framebuffer changed once, to the finished frame, in the palette's own chrome and
paper (`#f3f1eb`/`#fdfcf9`, `#131313`/`#1b1b1b`). Nothing was drawn before it and nothing
replaced it; the only later change was the pointer. So in a window first pixels and the
first complete frame are the same moment, about 50 ms after spawn here.

`6799934` gives Rune the desktop's light or dark as the last run saw it
(`rune::last_appearance`, kept in `appearance.json` beside `window.json`). Without it the
first window waits for the settings portal's first answer, up to 100 ms. It changes the one
row where that wait was being paid; the others overlap. On this machine the portal answers
`color-scheme` in 2–4 ms, so this machine is the second row: no gain here.

The last row is not Rune. A stack taken 150 ms into that launch has the UI thread in
`setup` → `Engine::open` → `runola_core::detect::platform::watch`, waiting for the call
detection thread to connect to PipeWire, before the first frame. With no PipeWire in the
sandbox its library went to the portal and waited out the stand-in's delay. How long that
wait is with a real PipeWire wasn't measured here.

**Does the CPU's frame match the GPU's?** All 114 scenes in light and dark at 1240×820 and
light at 760×560, each rendered headless at 2× by both: 342 pairs. No frame needed the GPU
(no `NeedsGpu` diagnostic with `RUNE_GPU_LOG=1`). No pair is identical, and no channel of
any pixel differs by more than 2 of 255. What a launch shows:

| 2480×1640 = 4,067,200 pixels | pixels that differ | by 2 levels | largest difference |
|---|---:|---:|---:|
| Home, light | 22,617 | 0 | 1 |
| Home, dark | 2,817 | 0 | 1 |
| A finished meeting, light | 19,952 | 0 | 1 |
| A finished meeting, dark | 7,555 | 0 | 1 |
| Walkthrough over Home, light | 130,581 | 96 | 2 |
| Walkthrough over Home, dark | 9,416 | 0 | 1 |
| What's new, light | 139,828 | 27 | 2 |

Across all 342 the median is 10,074 pixels; the most is the import drop layer, a translucent
wash over the whole window, at 3,764,910, still within 2 levels. One level of 255 at the
hand-over is below what an eye separates. It is not zero.

**Not measured.** The hand-over on a real GPU and compositor: Xvfb has no DRI3, so the GPU
never presented there and the window stayed on the CPU's frame. Wayland. A monitor's
scanout. A Mac, where Rune opens on the GPU as before.

**Left as it is, with the reason.**
- Fewer or later pipelines, and dropping `layer-effects`: at most the 20 ms after
  `gpu.adapter`, and a window doesn't wait for it.
- Starting the GPU beside `setup` (`rune::warm_gpu`): Rune already makes it on a thread
  after the first frame. Starting it earlier loads every Vulkan driver while the first frame
  is being laid out, to bring forward a hand-over nobody sees.
- A cache folder for Rune: its Vulkan pipeline cache is on by default on Mesa and keeps its
  own file; on against off was 457.4 (450.0–496.2) against 462.1 (443.5–478.0) ms.
- A splash, a skeleton or a fade: the real frame is there at 50 ms. Anything drawn before it
  would be on screen for less than one refresh, and then be replaced.

### Rune issue draft (not filed)

**Wayland: GPU warm-up delays the first CPU window after f7c0022 → 1ad8691.**
Build Runola `9a32122` and `5ba2049` in release mode and compare with
`scripts/perf-wayland.py` (private Sway, RADV, 600 meetings, warm caches).
The Rune upgrade and required UI port took first buffered commit from 16.52
(15.42–18.35) to 26.15 (25.47–27.74) ms in 15 alternating pairs. With
`RUNE_CPU_FIRST=only` for diagnosis: 16.87 (15.37–18.13) to 18.41
(17.51–19.81). The production path still hands over to the GPU.

In separate marked builds (10 pairs), `App::run` to entry into the app's
setup callback grew from 2.69 to 9.03 ms; setup itself was 4.78 → 5.02.
First view return to `frame.first.layout` grew from 5.03 to 7.21 ms, including
any repeated view. CPU paint was 0.66 → 0.62 ms. At `463f67f` the gap between
Rune's `app.setup` mark and the actual callback was 6.63 ms with Auto and
0.03 ms with CPU only. The gap can also fall **before** the mark. Please
trace contention between GPU warm-up and main-thread runtime initialization
and allow the first CPU frame to proceed independently. These measurements
locate the delay, not a particular lock. See [launch](launch.md).

Where the warm-up starts: `rune-host/src/window/event_loop.rs` calls
`render::prewarm_gpu_for(config.cpu_first)` before the event loop is built whenever
`LaunchConfig::prewarm` is set, and `LaunchConfig::for_app` sets it to
`app.gpu.is_none() && opens_at_launch`. That thread (`rune-gpu-prewarm`) loads the Vulkan
driver while the main thread is on its way to the first CPU frame. The window's own path
already waits: `linux/handover.rs` starts its GPU only once `first_frame.ready()`
(`gpu_owed`). An app has no option to turn the prewarm off. Runola now gets the same effect
with `App::windowless()` and `AppHandle::open()` before `run`, which makes
`opens_at_launch` false: first buffered commit 19.83 (18.88–23.79) → 13.41 (12.60–52.81) ms
warm and 20.04 (18.91–24.78) → 13.89 (13.18–15.04) fresh, 12 alternating pairs, with the
first GPU buffer at 42.58 → 41.65 warm and 120.24 → 129.26 fresh. That relies on how
`opens_at_launch` is computed today, not on anything documented. Please either don't
prewarm when the window will open on the CPU (`CpuFirst::Auto` on Linux), or give apps
`App::prewarm_gpu(false)`.

**Wayland: a click or a resize between the first CPU frame and the GPU's is drawn only at
the hand-over.** Private Sway, fresh graphics caches so the hand-over comes at about 125 ms.
A Ctrl+K at +40 ms is drawn by the CPU at +55 ms (two more `wl_shm` commits). A pointer
click at +46 ms on a button, or an output mode change at +47 ms, is handled (the GPU's first
frame shows the result, at the new size) but no `wl_shm` buffer is committed for it: the
window shows the old frame until the GPU's at +123 to +131 ms. The same at `1ad86917` with
and without the prewarm above.

**Linux: headless GPU startup spends most of first-frame time reaching adapter selection.**
At `1ad86917`, run the generated 600-meeting `start` test five times in fresh processes
sharing the same warm XDG cache. `rune-devtools/src/tooling/headless/plan.rs` calls
`Gpu::for_headless_setup` with `Renderer::try_new_classified`. From test entry, the
`gpu.adapter` mark in `rune-host/src/render/device/request.rs` arrives at 445 (426–474) ms,
`gpu.device` at 446 (432–476) ms; spawn to pixels 466 (452–573) ms. Please split instance
setup, adapter enumeration and selection in the marks and investigate what can be skipped
for a single offscreen target. This doesn't measure native scanout. The same view and fonts
in a private Xvfb window reached `frame.first.cpu` at 110 (110–111) ms with Auto, 110
(109–110) ms with CPU only. `window.create` was already at 100 ms with no session bus.
Xvfb lacks DRI3 here; physical GPU handover and Mac launch are unmeasured.
Quitting immediately after the CPU mark sometimes aborted in the native test process
on Xvfb. The committed probe reads the timestamps after two seconds instead. In five
fresh pairs on the smaller build, the first CPU mark was 35 (33–37) ms Auto, 26
(25–28) ms CPU only. Window creation started earlier too. These probes have different
event loops; don't attribute the difference to the feature selection.

**Linux: the first window waits the full 100 ms when no settings portal is on the bus.**
`rune-host/src/platform/portal_appearance.rs`: `first_answer` waits for the worker's first
answer until `FIRST_ANSWER` (100 ms). With a session bus on which nothing owns
`org.freedesktop.portal.Desktop`, the worker doesn't answer inside that time, and the first
frame of the shipped app came at 119.5 (118.6–128.3) ms from spawn against 50.0 (47.1–55.2)
with `rune::last_appearance` seeded (N=7, private `dbus-daemon`, Xvfb, table above). A bus
with a portal that answers at once: 49.9 (47.6–55.0), no wait. Please send the first answer
as soon as the bus reports the name has no owner, and run the GSettings, GTK and KDE
fallbacks after it. An app that seeds nothing pays this at every launch on a desktop
without a portal, and every app pays it at its first.

**CPU and GPU frames differ by one level in thousands of pixels.** The changelog says the
GPU's first frame differs from the CPU's last in 0 of 1,024,000 pixels. Headless at 2×,
`RUNE_CPU_FIRST=only` against the default, 342 scene renders of Runola: none identical, a
median of 10,074 of 4,067,200 pixels differing, never by more than 2 of 255; a translucent
fill over the whole window differs nearly everywhere (3,764,910). Not visible; reported so
the claim stays true, and because rounding under a translucent layer looks like the cause.

**Text: the ASCII shaping table is built inside the first frame.** `rune-text`'s
`engine/shaper/mod.rs` builds an `AsciiShapeTable` for a `ShapePlan` on its fourth run, or
on one run of 64 bytes (`ASCII_WARMUP_RUNS`, `ASCII_WARMUP_BYTES`). A window's first frame
crosses both for most of its font instances. Runola's Home, 600 meetings, private Sway,
release: at `f7c0022` the first frame shaped 52 runs in 1.26 ms; at `1ad86917` 42 runs in
2.99 ms (N=12 each, `text.shape_ns`). `perf record -F 25000 -e cpu-clock:u`, main thread:
1.47 ms a launch under `ascii_table::audit`, `rune_font::audit`, `ot::layout::coverage_index`
and `class_def` on Home, about 4.7 ms on a restored meeting page, which uses more faces. The first
complete buffer went from 15.0 to 22.2 ms across the upgrade, 1.9 of it in this frame. Please
don't count a window's first frame toward the warm-up, or build the table after the frame is
presented or off the UI thread; the frame can shape through `rune-font` directly, as a cold
plan does. Details in [launch.md](launch.md).

### Optimized probes

`a218b34` adds `--only details launch`. Five runs with the shipping changes and those
probes gave 638.87 MB, 0.95 (0.92–0.95) CPU seconds, 0.231 (0.219–0.240) elapsed
and 0.37 (0.30–0.51) ms worst typing. Every ordered-hit digest matched `prior.results`.
After opening all 600, Home RSS was 23.51 (23.34–23.77) MiB, anonymous PSS 6.96
(6.957–6.961) MiB, reopen 0.786 (0.780–0.791) ms. The four forced rebuilds above
took 0.324, 0.534, 0.873 and 0.946 ms, with the same allocation counts. See
`optimized-probes` in the experiments file for the individual runs.

All 165 scripted PNGs matched the originals byte for byte, including both themes
and narrow windows. Eight older review scripts needed local fixture adjustments:
one started from `after` rather than `marking`; seven stopped at dismissal instead
of clicking an item that wasn't present anymore. The dismissed menu had no actionable
rows. Those runs verify dismissal, not a subsequent command.

### Full comparison

[All 564 measurements](2026-12-19-comparison.md) compare the merged `next-level`
snapshot `5ba2049` with clean `99db644`. The integration branch moved during the run.
The comparison uses the original snapshot so unrelated changes don't enter the results.
Both runs completed the same 106 trials with zero errors and no skips. The second took
995 s at load 5.09–11.99. Reproduce the table with:

```sh
scripts/perf.sh --compare docs/benchmarks/raw/2026-12-18-merged.json docs/benchmarks/raw/2026-12-19-optimized.json
```

| Median (min–max), N=5 | Merged | Optimized |
|---|---:|---:|
| 20 opens + 20 searches, RSS growth MiB | 53.54 (53.39–53.93) | 49.10 (49.05–49.22) |
| Action items, ms | 3.50 (3.45–3.50) | 1.05 (1.03–1.09) |
| People, ms | 1.00 (1.00–1.02) | 0.73 (0.72–0.78) |
| Guess speaker names, ms | 0.81 (0.80–0.88) | 0.62 (0.58–0.64) |
| Opening, poll ms | 1.18 (1.18–1.40) | 0.95 (0.92–1.00) |
| Opening, entire frame ms | 3.56 (3.53–5.74) | 3.92 (3.63–4.22) |
| Launch, ms | 454 (441–502) | 453 (453–469) |
| Live recording frame, ms | 4.31 (4.20–4.35) | 4.32 (4.26–4.35) |
| Local speech, RTF | 0.0362 (0.0318–0.0398) | 0.0365 (0.0359–0.0375) |
| Import, CPU s | 22.83 (22.51–24.46) | 22.92 (22.88–23.11) |

The faster poll doesn't establish a faster entire frame. The largest remaining first-frame
cost is Rune's headless GPU setup (432 of 453 ms). The largest memory peak is still
recognition in `transcribe.cpp` (1,548 MiB). A separate optimized speech replay matched
the original timed transcript digest.

**Regression checks.** The full comparison flagged 0.010 ms more sidebar paint time.
Five alternating repeats gave 0.339 → 0.338 ms and 0.768 → 0.768 ms end to end.
It also flagged 2.5–3.9 MiB higher peaks for several CLI commands in the app binary.
Seven alternating sets on the same generated library narrowed the differences:
`todo` 16.21 (15.88–16.44) → 16.86 (16.28–17.27) MiB and MCP 22.67 (22.23–23.70)
→ 23.10 (22.59–23.82) MiB. All app-command peak ranges overlapped. The separate
`runola-cli` binary grew 6,144 stripped bytes and its `--version` peak rose 0.89 MiB
in the full run. Seven alternating checks using a rebuild from `git archive 5ba2049`
gave 8.19 (8.09–8.38) → 8.46 (8.17–8.54) MiB, also overlapping.

Sampling `/proc/PID/smaps_rollup` after MCP's 1,200-line read, before closing stdin,
confirmed a smaller resident cost: 25.23 (25.00–25.30) → 25.71 (25.41–25.84) MiB.
Anonymous memory fell 11.31 → 11.28 MiB, so the extra resident pages were file-backed.
This is a live sample, not the child high-water counter. The app's idle RSS with 600
meetings fell 90.35 → 89.44 MiB. The evidence supports a smaller desktop footprint,
not a universal memory saving for short-lived processes.
