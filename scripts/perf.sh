#!/usr/bin/env bash
set -euo pipefail
export CARGO_PROFILE_DEV_DEBUG=0
exec python3 -I "$(dirname "$0")/perf.py" "$@"
