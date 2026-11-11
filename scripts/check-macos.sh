#!/usr/bin/env bash
# Type-checks the macOS build from Linux, so Mac-only code is at least known to compile before
# anyone tries it on a Mac. Needs the target: rustup target add aarch64-apple-darwin
#
# `cargo check` never links, so the C compiler, archiver and CMake that build scripts call are
# replaced with stand-ins that report success. The on-device engine is left out: its bindings
# are generated from headers at build time, which needs the real macOS SDK.
set -euo pipefail
cd "$(dirname "$0")/.."

tools="$PWD/target/mac-check"
mkdir -p "$tools/bin"
cat > "$tools/fake-cc" <<'SH'
#!/usr/bin/env bash
out=""
while [ $# -gt 0 ]; do
    case "$1" in -o) out="$2"; shift ;; esac
    shift
done
[ -n "$out" ] && : > "$out"
exit 0
SH
cat > "$tools/fake-ar" <<'SH'
#!/usr/bin/env bash
for arg in "$@"; do case "$arg" in *.a) : > "$arg" ;; esac; done
exit 0
SH
printf '#!/usr/bin/env bash\nexit 0\n' > "$tools/bin/cmake"
chmod +x "$tools/fake-cc" "$tools/fake-ar" "$tools/bin/cmake"

PATH="$tools/bin:$PATH" \
CC_aarch64_apple_darwin="$tools/fake-cc" \
CXX_aarch64_apple_darwin="$tools/fake-cc" \
AR_aarch64_apple_darwin="$tools/fake-ar" \
    cargo check --target aarch64-apple-darwin -p runola -p runola-cli --no-default-features "$@"
