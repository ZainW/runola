#!/usr/bin/env bash
# Checks the deployed site: every page in the sitemap, the installer, the social card,
# robots.txt, the assistant Markdown and every release-note image must answer 200 with a
# sensible content type.
#   scripts/site-smoke.sh                           # https://runola.wania.app
#   scripts/site-smoke.sh http://localhost:3122     # a local production build
set -euo pipefail
cd "$(dirname "$0")/.."

BASE="${1:-https://runola.wania.app}"
BASE="${BASE%/}"

paths=()
while IFS= read -r loc; do
    paths+=("${loc#https://runola.wania.app}")
done < <(sed -n 's:.*<loc>\([^<]*\)</loc>.*:\1:p' web/public/sitemap.xml)

paths+=(/install.sh /og.png /robots.txt /assistants.md)

while IFS= read -r url; do
    paths+=("${url#https://runola.wania.app}")
done < <(grep -hoE 'https://runola\.wania\.app/[^ )"<>]+\.(png|jpe?g|gif|webp|avif|svg)' docs/releases/*.md | sort -u || true)

expected_type() {
    case "$1" in
        /install.sh | /robots.txt) echo "text/plain" ;;
        /assistants.md) echo "text/markdown" ;;
        *.png) echo "image/png" ;;
        *.jpg | *.jpeg) echo "image/jpeg" ;;
        *.gif) echo "image/gif" ;;
        *.webp) echo "image/webp" ;;
        *.avif) echo "image/avif" ;;
        *.svg) echo "image/svg+xml" ;;
        *) echo "text/html" ;;
    esac
}

failed=0
for path in "${paths[@]}"; do
    url="$BASE$path"
    expected="$(expected_type "$path")"
    if ! result="$(curl -sS --max-time 20 -o /dev/null -w '%{http_code} %{content_type}' "$url")"; then
        printf 'FAIL 000 %-34s %s\n' "$expected" "$url"
        failed=$((failed + 1))
        continue
    fi
    status="${result%% *}"
    type="${result#* }"
    base_type="${type%%;*}"
    if [[ "$status" == 200 && "$base_type" == "$expected" ]]; then
        printf 'ok   %s %-34s %s\n' "$status" "$type" "$url"
    else
        printf 'FAIL %s %-34s %s (wanted 200 %s)\n' "$status" "$type" "$url" "$expected"
        failed=$((failed + 1))
    fi
done

if ((failed > 0)); then
    echo "$failed of ${#paths[@]} checks failed." >&2
    exit 1
fi
