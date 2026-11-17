#!/usr/bin/env bash
# Copies a published GitHub release into the R2 bucket the website serves /releases/ from:
#   scripts/mirror-release.sh           # the latest release
#   scripts/mirror-release.sh 0.1.0     # a given one
#   LOCAL=1 scripts/mirror-release.sh   # into the bucket `pnpm preview` uses, to try the site
#
# The repository is private, so its release downloads only work for people signed in to it. The
# site and scripts/get.sh read the copy at https://runola.wania.app/releases/ instead. Needs gh
# (signed in to the repository), jq and web/node_modules (wrangler, signed in to Cloudflare).
# latest.json goes up last, so the site never points at an archive that isn't there yet.
#
# Installed copies update from here too. They read the version from latest.json, then check the
# release's own latest.json, as the workflow signed it, against its signature: both are copied
# unchanged beside the archives, as v<version>/latest.json and v<version>/latest.json.sig.
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="ZainW/runola"
BUCKET="runola-releases"
SITE="https://runola.wania.app/releases"
WHERE=(--remote)
[[ "${LOCAL:-}" == 1 ]] && WHERE=(--local)

if [[ -n "${1:-}" ]]; then
    TAG="v${1#v}"
else
    TAG="$(gh release view -R "$REPO" --json tagName --jq .tagName)"
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
gh release download "$TAG" -R "$REPO" -D "$work" -p 'latest.json' -p 'latest.json.sig' -p 'runola-*.tar.gz' -p 'runola-*.dmg'

version="$(jq -r .version "$work/latest.json")"
[[ "v$version" == "$TAG" ]] || { echo "$TAG's latest.json says version $version" >&2; exit 1; }

put() {
    (cd web && pnpm exec wrangler r2 object put "$BUCKET/$1" --file "$2" --content-type "$3" "${WHERE[@]}") >/dev/null
    echo "  $1"
}

# Every archive the manifest names must be here and match its checksum, before anything is uploaded.
# Its file name is the one in its GitHub URL: runola-<key>.tar.gz, or .dmg for the Mac.
for key in $(jq -r '.assets | keys[]' "$work/latest.json"); do
    name="$(jq -r --arg k "$key" '.assets[$k].url | split("/") | last' "$work/latest.json")"
    [[ "$name" =~ ^runola-$key\.(tar\.gz|dmg)$ ]] || { echo "$key's archive is named $name" >&2; exit 1; }
    file="$work/$name"
    [[ -f "$file" ]] || { echo "$TAG has no $name" >&2; exit 1; }
    want="$(jq -r --arg k "$key" '.assets[$k].sha256' "$work/latest.json")"
    [[ "$(sha256sum "$file" | cut -d' ' -f1)" == "$want" ]] || { echo "$name doesn't match latest.json" >&2; exit 1; }
done

echo "Mirroring Runola $version to $BUCKET (${WHERE[0]#--}):"
for key in $(jq -r '.assets | keys[]' "$work/latest.json"); do
    name="$(jq -r --arg k "$key" '.assets[$k].url | split("/") | last' "$work/latest.json")"
    type=application/gzip
    [[ "$name" == *.dmg ]] && type=application/x-apple-diskimage
    put "$TAG/$name" "$work/$name" "$type"
done
# Releases from before updates had no signature; nothing installed reads theirs.
if [[ -f "$work/latest.json.sig" ]]; then
    put "$TAG/latest.json.sig" "$work/latest.json.sig" text/plain
    put "$TAG/latest.json" "$work/latest.json" application/json
fi
# The archives' new home, and no link to release notes visitors can't open.
jq --arg base "$SITE/$TAG" \
    'del(.notes_url) | .assets |= with_entries(.value.url = "\($base)/\(.value.url | split("/") | last)")' \
    "$work/latest.json" >"$work/mirror.json"
put latest.json "$work/mirror.json" application/json
echo "$SITE/latest.json"
