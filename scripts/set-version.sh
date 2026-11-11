#!/usr/bin/env bash
# Sets Runola's version in Cargo.toml and Cargo.lock: scripts/set-version.sh 1.2.3
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:?usage: scripts/set-version.sh <major.minor.patch>}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "not a major.minor.patch version: $VERSION" >&2
    exit 1
fi

# The first `version =` is the workspace's, which every crate takes; each crate has a lock entry.
perl -0pi -e 's/^version = "[^"]*"/version = "'"$VERSION"'"/m' Cargo.toml
perl -0pi -e 's/(name = "runola(?:-cli|-core)?"\nversion = )"[^"]*"/$1"'"$VERSION"'"/g' Cargo.lock
grep -q "^version = \"$VERSION\"" Cargo.toml
for crate in runola runola-cli runola-core; do
    grep -A1 "^name = \"$crate\"$" Cargo.lock | grep -q "version = \"$VERSION\""
done
echo "Version $VERSION"
