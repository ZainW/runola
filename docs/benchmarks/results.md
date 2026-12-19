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
