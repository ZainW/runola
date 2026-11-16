#!/usr/bin/env python3
"""Puts two runs of scripts/bench-backend.sh side by side, as Markdown.

    python3 -I scripts/bench-compare.py BEFORE.jsonl[,MORE.jsonl] AFTER.jsonl[,MORE.jsonl] \
        > docs/benchmarks/results.md

Each side may be several files, comma-separated, read as one run (a scenario measured later
at the same source, say).

Timings are the median across runs of each run's own figure (for the library, each run's
median of 15), with the lowest and highest run beside it. Counts that should not vary
(failures, peaks) show every run's value when they differ.
"""

import json
import statistics
import sys
from collections import defaultdict


def load(paths):
    rows = defaultdict(list)
    metas = []
    for path in paths.split(","):
        meta = None
        with open(path) as f:
            for line in f:
                row = json.loads(line)
                rows[(row["scenario"], row["name"])].append(row)
                meta = {k: row.get(k) for k in ("label", "sha", "host", "dirty_files")}
        metas.append(meta)
    return rows, metas


def source(metas, note=""):
    return "; ".join(f"`{m['label']}` ({m['sha']}, {m['dirty_files']} changed tracked files{note})" for m in metas)


def spread(values, unit=""):
    values = [v for v in values if v is not None]
    if not values:
        return "–"
    med = statistics.median(values)
    lo, hi = min(values), max(values)
    fmt = (lambda v: f"{v:.3g}") if med < 100 else (lambda v: f"{v:.0f}")
    if lo == hi:
        return f"{fmt(med)}{unit}"
    return f"{fmt(med)}{unit} ({fmt(lo)}–{fmt(hi)})"


def counts(values):
    values = [v for v in values if v is not None]
    if not values:
        return "–"
    if len(set(map(str, values))) == 1:
        return str(values[0])
    return ", ".join(map(str, values))


# What each scenario reports, in the order shown: (field, how, label).
FIELDS = {
    "library": [("median", "time", "ms (median of 15, per run)")],
    "save": [
        ("failures", "count", "failures"),
        ("ops_per_second", "time", "saves/s"),
        ("median", "time", "ms per save, median"),
        ("p99", "time", "ms per save, p99"),
        ("final_file_is_one_whole_payload", "count", "final file whole"),
    ],
    "upload": [
        ("peak_rss_over_start_mb", "time", "peak RSS over start, MB"),
        ("wall_ms", "time", "ms"),
        ("ok", "count", "ok"),
    ],
    "sse": [
        ("peak_rss_over_start_mb", "time", "peak RSS over start, MB"),
        ("wall_ms", "time", "ms"),
        ("error", "count", "outcome"),
    ],
    "scheduler": [
        ("peak_concurrent_transcriptions", "count", "peak transcriptions at Soniox at once"),
        ("peak_concurrent_local_jobs", "count", "peak local jobs at once"),
        ("failures", "count", "failures"),
        ("wall_ms", "time", "ms"),
    ],
    "mcp": [
        ("answered", "count", "calls answered"),
        ("answered_with_error", "count", "of them, errors (busy, past the queue)"),
        ("peak_threads", "time", "peak threads"),
        ("peak_rss_over_start_mb", "time", "peak RSS over start, MB"),
        ("ping_answered", "count", "later request answered"),
        ("last_reply", "count", "reply"),
        ("wall_ms", "time", "ms"),
    ],
    "fingerprint": [
        ("median", "time", "ms (median of 15, per run)"),
        ("middle_edit_seen", "count", "a same-size edit in the middle changes it"),
    ],
    "audio": [
        ("peak_rss_over_start_mb", "time", "peak RSS over start, MB"),
        ("dropped_chunks", "count", "chunks dropped"),
        ("duration_s", "time", "s"),
    ],
}


def main():
    before, bmetas = load(sys.argv[1])
    after, ametas = load(sys.argv[2])
    out = [
        f"- Before: {source(bmetas, ': the measurement patch')}",
        f"- After: {source(ametas)}",
        f"- Machine: {ametas[-1]['host']}",
        "- Each process-level scenario ran 5 times, each in a fresh process; the library scenario 3"
        " times; each library run and each fingerprint run is the median of 15 measured passes. Timings are"
        " the median across runs, the lowest and highest run in brackets.",
    ]
    keys = list(dict.fromkeys(list(before) + list(after)))
    for scenario in FIELDS:
        names = [k for k in keys if k[0] == scenario]
        if not names:
            continue
        out += ["", f"### {scenario}", "", "| measurement | | before | after |", "|---|---|---|---|"]
        for key in names:
            b, a = before.get(key, []), after.get(key, [])
            for field, how, label in FIELDS[scenario]:
                bv = [r.get(field) for r in b]
                av = [r.get(field) for r in a]
                if all(v is None for v in bv + av):
                    continue
                show = spread if how == "time" else counts
                bs = show(bv) if b else "not measured"
                as_ = show(av) if a else "not measured"
                out.append(f"| {key[1]} | {label} | {bs} | {as_} |")
    sys.stdout.write("\n".join(out) + "\n")


main()
