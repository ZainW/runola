#!/usr/bin/env bash
# Starts a release on GitHub Actions and follows it:
#   scripts/release.sh            # next patch version (the first release ships Cargo.toml's)
#   scripts/release.sh minor      # or major
#   scripts/release.sh 1.4.0      # an exact version
#
# The workflow builds macOS and Linux from origin/master, then (only if every build passed)
# bumps the version, tags, and publishes the GitHub release. Then it copies the release to the
# website (scripts/mirror-release.sh), which is where scripts/get.sh installs from, deploys the
# site from the new tag, and has Claude Code check the site's copy against what changed, opening
# a pull request if it's out of date (scripts/site-release.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="ZainW/runola"
ARG="${1:-patch}"
if [[ "$ARG" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    INPUTS=(-f "version=$ARG")
elif [[ "$ARG" =~ ^(patch|minor|major)$ ]]; then
    INPUTS=(-f "bump=$ARG")
else
    echo "usage: scripts/release.sh [patch|minor|major|X.Y.Z]" >&2
    exit 2
fi

git fetch -q origin master
if [[ -n "$(git log origin/master..HEAD --oneline 2>/dev/null)" && "$(git rev-parse --abbrev-ref HEAD)" == "master" ]]; then
    echo "Your master has commits origin doesn't; push them first (releases build origin/master)." >&2
    exit 1
fi

gh workflow run release.yml -R "$REPO" --ref master "${INPUTS[@]}"
sleep 3
RUN="$(gh run list -R "$REPO" --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
echo "https://github.com/$REPO/actions/runs/$RUN"
gh run watch -R "$REPO" "$RUN" --exit-status

# The repository is private, so the website serves its own copy of the release.
scripts/mirror-release.sh

# Deploy the site as the tag has it, then check its copy against the release.
scripts/site-release.sh
