Before: `baseline-866eb73` (866eb73d6bde8c40a3b7dcc6c94e915caee7e176, 1 changed tracked files: the measurement patch)  
After: `after-5543ea8` (5543ea8ace6630d1a1e2db8eba1e5503440eb2ac, 0 changed tracked files)  
Machine: Linux 7.2.8-9-omarchy x86_64; 32 cpus; btrfs at /home/zain/.t3/worktrees/runola/t3-6b188f49-84e7f2ed54dae993/target/bench-tmp

### library

| measurement | | before | after |
|---|---|---|---|
| list every meeting (Library::meetings) | ms (median of 15, per run) | 0.808 (0.787–0.86) | 0.802 (0.776–0.811) |
| find by uid | ms (median of 15, per run) | 0.844 (0.828–0.855) | 0.851 (0.847–0.854) |
| find by title fragment | ms (median of 15, per run) | 0.867 (0.858–0.872) | 0.887 (0.86–0.904) |
| find last | ms (median of 15, per run) | 0.774 (0.772–0.797) | 0.791 (0.782–0.795) |
| list then search, common word, 30 hits | ms (median of 15, per run) | 1.13 (1.09–1.15) | 1.15 (1.14–1.19) |
| list then search, word in none | ms (median of 15, per run) | 3.27 (3.18–3.46) | 3.33 (3.27–3.37) |
| search only, word in none (meetings in hand) | ms (median of 15, per run) | 2.41 (2.39–2.44) | 2.46 (2.38–2.48) |
| prefilter every meeting (might_contain zebra) | ms (median of 15, per run) | 13.8 (9.78–14) | 13.5 (11.7–14) |

### save

| measurement | | before | after |
|---|---|---|---|
| set_notes 1x300 of 1000 B | failures | 0 | 0 |
| set_notes 1x300 of 1000 B | saves/s | 55806 (50558–58718) | 1413 (580–1489) |
| set_notes 1x300 of 1000 B | ms per save, median | 0.0169 (0.0163–0.017) | 0.686 (0.655–0.85) |
| set_notes 1x300 of 1000 B | ms per save, p99 | 0.0228 (0.0207–0.041) | 0.997 (0.909–5.83) |
| set_notes 1x300 of 1000 B | final file whole | True | True |
| set_notes 1x100 of 262144 B | failures | 0 | 0 |
| set_notes 1x100 of 262144 B | saves/s | 27658 (21335–28310) | 1165 (773–1263) |
| set_notes 1x100 of 262144 B | ms per save, median | 0.033 (0.0317–0.0394) | 0.829 (0.768–0.932) |
| set_notes 1x100 of 262144 B | ms per save, p99 | 0.0801 (0.0589–0.127) | 1.43 (1.07–4.37) |
| set_notes 1x100 of 262144 B | final file whole | True | True |
| set_notes 8x100 of 90000 B | failures | 493, 487, 491, 479, 469 | 0 |
| set_notes 8x100 of 90000 B | saves/s | 31791 (28114–44117) | 5820 (4039–5943) |
| set_notes 8x100 of 90000 B | ms per save, median | 0.243 (0.158–0.276) | 1.32 (1.29–1.34) |
| set_notes 8x100 of 90000 B | ms per save, p99 | 0.612 (0.504–0.775) | 1.84 (1.76–7.8) |
| set_notes 8x100 of 90000 B | final file whole | True | True |

### upload

| measurement | | before | after |
|---|---|---|---|
| soniox transcribe_track, 128 MB track | peak RSS over start, MB | 257 (257–258) | 1.94 (1.7–2.1) |
| soniox transcribe_track, 128 MB track | ms | 61.4 (47.9–74.9) | 14.7 (14–15.7) |
| soniox transcribe_track, 128 MB track | ok | True | True |

### sse

| measurement | | before | after |
|---|---|---|---|
| notes stream with one 64 MB event line | peak RSS over start, MB | 64.9 (64.9–65) | 0.414 (0.34–2.1) |
| notes stream with one 64 MB event line | ms | 16.5 (16.2–17.2) | 0.929 (0.748–1.46) |
| notes stream with one 64 MB event line | outcome | bench returned no notes | bench's answer went wrong: a line ran past 1024 KB |

### scheduler

| measurement | | before | after |
|---|---|---|---|
| 1 process(es) x 6 cloud write-ups started at once | peak transcriptions at Soniox at once | 11, 12, 12, 12, 12 | 4 |
| 1 process(es) x 6 cloud write-ups started at once | failures | 0 | 0 |
| 1 process(es) x 6 cloud write-ups started at once | ms | 2005 (2003–4008) | 6242 (6228–6247) |
| 3 process(es) x 3 cloud write-ups started at once | peak transcriptions at Soniox at once | 16, 18, 18, 18, 17 | 4 |
| 3 process(es) x 3 cloud write-ups started at once | failures | 0 | 0 |
| 3 process(es) x 3 cloud write-ups started at once | ms | 2007 (2005–4008) | 10426 (10329–10439) |
| 3 processes x 3 local jobs holding the slot 150 ms | peak local jobs at once | not measured | 1 |
| 3 processes x 3 local jobs holding the slot 150 ms | ms | not measured | 1760 (1756–1760) |

### mcp

| measurement | | before | after |
|---|---|---|---|
| 300 search calls at once | calls answered | 300 | 300 |
| 300 search calls at once | peak threads | 760 (636–801) | 113 (107–129) |
| 300 search calls at once | ms | 405 (386–408) | 347 (342–359) |
| one 64 MB line | peak RSS over start, MB | 64.4 | 2.72 (2.62–3.01) |
| one 64 MB line | reply | {"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"not JSON: expected value at line 1 column 1"}} | {"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"a message longer than 4 MB was skipped"}} |
| one 64 MB line | ms | 9.38 (8.97–9.67) | 15 (14.8–15.2) |
| 200000 cancellations for unknown requests | peak RSS over start, MB | 28.1 (28–28.1) | 0.508 (0.484–0.609) |
| 200000 cancellations for unknown requests | later request answered | True | True |
| 200000 cancellations for unknown requests | ms | 137 (137–140) | 98 (97–103) |

### audio

| measurement | | before | after |
|---|---|---|---|
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | peak RSS over start, MB | 39.1 (38.9–39.1) | 3 (3–3.1) |
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | chunks dropped | – | 18973 |
| slow sink, 120 s of two tracks at 50x real time, 3 s stall | s | 4.6 (4.6–4.63) | 3.56 |

