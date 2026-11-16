#!/usr/bin/env bash
# Runs the backend benchmarks (crates/runola-core/examples/backend_bench.rs and
# crates/runola-cli/examples/mcp_limits.rs), each scenario in a fresh process, and appends
# every raw result line to one JSONL file. Nothing touches your meetings, settings or keys:
# libraries are passed explicitly and live under $BENCH_DIR, the keyring is off, and the
# settings, data, cache, runtime and state folders (XDG_*) and TMPDIR all point under it.
# HOME is left alone.
#
#   scripts/bench-backend.sh <out.jsonl> [label]
#
# BENCH_DIR   where libraries and temporary files go (default target/bench-tmp). Put it on
#             a real disk, not tmpfs, or fsync costs nothing and save timings flatter.
# BENCH_REPS  how many times each process-level scenario runs (default 5)
# BENCH_ONLY  a regular expression: only scenarios whose name matches it run (library, save,
#             upload, sse, scheduler, fingerprint, mcp, audio)
# CARGO_TARGET_DIR is honoured, so a baseline checkout can share the build cache.
set -euo pipefail

out="${1:?usage: scripts/bench-backend.sh <out.jsonl> [label]}"
label="${2:-$(git rev-parse --short HEAD)}"
root="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
bench_dir="$(realpath -m "${BENCH_DIR:-$root/target/bench-tmp}")"
reps="${BENCH_REPS:-5}"
only="${BENCH_ONLY:-.}"
mkdir -p "$bench_dir/run" "$bench_dir/state" "$bench_dir/tmp"
chmod 700 "$bench_dir/run"

cd "$root"
cargo build --release --locked --offline --no-default-features -p runola-core --example backend_bench >&2
cargo build --release --locked --offline --no-default-features -p runola-cli --example mcp_limits >&2
bench="$target/release/examples/backend_bench"
mcp="$target/release/examples/mcp_limits"
# Admission for work on this machine and audio fingerprints exist only after the changes; the
# baseline has no such example, and skips them.
after=""
if [[ -f crates/runola-core/examples/after_only.rs ]]; then
	cargo build --release --locked --offline --no-default-features -p runola-core --example after_only >&2
	after="$target/release/examples/after_only"
fi

sha="$(git rev-parse HEAD)"
dirty="$(git status --porcelain --untracked-files=no | wc -l)"
host="$(uname -srm); $(nproc) cpus; $(findmnt -no FSTYPE -T "$bench_dir") at $bench_dir"

mkdir -p "$bench_dir/config" "$bench_dir/data" "$bench_dir/cache"
export XDG_RUNTIME_DIR="$bench_dir/run" XDG_STATE_HOME="$bench_dir/state" TMPDIR="$bench_dir/tmp"
export XDG_CONFIG_HOME="$bench_dir/config" XDG_DATA_HOME="$bench_dir/data" XDG_CACHE_HOME="$bench_dir/cache"
export RUNOLA_KEYRING=off
unset RUNOLA_LIBRARY SONIOX_API_KEY RUNOLA_NOTES_API_KEY OPENCODE_API_KEY

run() {
	local rep="$1"
	shift
	local scenario="$2"
	[[ "$(basename "$1")" == mcp_limits ]] && scenario=mcp
	[[ "$(basename "$1")" == after_only && "$2" == local-slots ]] && scenario=scheduler
	[[ "$scenario" =~ $only ]] || return 0
	local started
	started="$(date +%s.%N)"
	"$@" | while IFS= read -r line; do
		jq -c --arg label "$label" --arg sha "$sha" --argjson dirty "$dirty" --arg host "$host" \
			--argjson rep "$rep" --arg cmd "$*" \
			'. + {label: $label, sha: $sha, dirty_files: $dirty, host: $host, rep: $rep, command: $cmd}' <<<"$line"
	done >>"$out"
	echo "  $(basename "$1") ${2:-} rep $rep: $(awk -v a="$started" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')s" >&2
}

echo "benchmarking $label ($sha, $dirty changed files) into $out" >&2
# The library scenario repeats inside its process (15 measured runs after 2 warm-ups); the
# library itself is made once and reused, so every run reads the same files.
for rep in 1 2 3; do
	run "$rep" "$bench" library --root "$bench_dir/lib600" --meetings 600 --lines 600 --reps 15
done
for rep in $(seq "$reps"); do
	run "$rep" "$bench" save --threads 1 --ops 300 --bytes 1000
	run "$rep" "$bench" save --threads 1 --ops 100 --bytes 262144
	run "$rep" "$bench" save --threads 8 --ops 100 --bytes 90000
	run "$rep" "$bench" upload --mb 128
	run "$rep" "$bench" sse --mb 64
	run "$rep" "$bench" scheduler --jobs 6 --processing-ms 400
	run "$rep" "$bench" scheduler --jobs 3 --procs 3 --processing-ms 400
	if [[ -n "$after" ]]; then
		run "$rep" "$after" local-slots --procs 3 --jobs 3 --hold-ms 150
		run "$rep" "$after" fingerprint --mb 15
		run "$rep" "$after" fingerprint --mb 72
	fi
	run "$rep" "$mcp" calls --calls 300 --meetings 150
	run "$rep" "$mcp" line --mb 64
	run "$rep" "$mcp" cancels --count 200000
done
# The audio handoff is inside the crate, so its slow-sink scenario is an ignored test.
if [[ audio =~ $only ]]; then
	for rep in $(seq "$reps"); do
		cargo test --release --locked --offline --no-default-features -p runola-core --lib bench_slow_sink \
			-- --ignored --nocapture --test-threads 1 2>/dev/null | grep -o '{"scenario".*' |
			while IFS= read -r line; do
				jq -c --arg label "$label" --arg sha "$sha" --argjson dirty "$dirty" --arg host "$host" \
					--argjson rep "$rep" '. + {label: $label, sha: $sha, dirty_files: $dirty, host: $host, rep: $rep, command: "cargo test bench_slow_sink"}' <<<"$line"
			done >>"$out"
		echo "  audio rep $rep" >&2
	done
fi
echo "done: $(wc -l <"$out") lines in $out" >&2
