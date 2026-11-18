#!/usr/bin/env bash
# Brings the website up to date with a release. scripts/release.sh runs it after the mirror:
#   scripts/site-release.sh           # the latest release
#   scripts/site-release.sh 0.1.5     # a given one
#   SITE_COPY=0 scripts/site-release.sh   # deploy only, skip the copy check
#
# 1. Deploys web/ as the release's tag has it, from a clean checkout, so what you have checked
#    out locally never goes live by accident.
# 2. Asks Claude Code (headless, `claude -p`) to read what changed since the previous release
#    and check the site's copy (and the README) against it. If anything it says is no longer
#    true, the fixes go up as a pull request for you to read; merge it and run
#    `scripts/site-release.sh --deploy-master` to put it live. Skipped when `claude` isn't
#    installed.
#
# Needs gh (signed in to the repository), pnpm, and wrangler signed in to Cloudflare, the same
# logins as scripts/mirror-release.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="ZainW/runola"

deploy() {
    local ref="$1" dir
    dir="$(mktemp -d)"
    git worktree add -q --detach "$dir" "$ref"
    echo "Deploying the website from $ref"
    local status=0
    (cd "$dir/web" && pnpm install --frozen-lockfile --silent && pnpm run deploy) || status=$?
    git worktree remove --force "$dir"
    return "$status"
}

git fetch -q --tags origin master

if [[ "${1:-}" == "--deploy-master" ]]; then
    deploy origin/master
    exit 0
fi

if [[ -n "${1:-}" ]]; then
    TAG="v${1#v}"
else
    TAG="$(gh release view -R "$REPO" --json tagName --jq .tagName)"
fi
PREV="$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$TAG^" 2>/dev/null || true)"

deploy "$TAG"

if [[ "${SITE_COPY:-1}" == 0 ]]; then
    exit 0
fi
if ! command -v claude >/dev/null; then
    echo "Claude Code isn't installed, so the site's copy wasn't checked against $TAG."
    exit 0
fi

BRANCH="site/copy-$TAG"
if git ls-remote -q --exit-code --heads origin "$BRANCH" >/dev/null; then
    echo "$BRANCH is already on GitHub; not checking the copy again."
    exit 0
fi

work="$(mktemp -d)"
summary_file="$(mktemp)"
git worktree add -q -b "$BRANCH" "$work" origin/master
trap 'git worktree remove --force "$work"; git branch -q -D "$BRANCH" 2>/dev/null || true; rm -f "$summary_file"' EXIT

RANGE="${PREV:+$PREV..}$TAG"
echo "Checking the site's copy against what changed in $RANGE"
(cd "$work/web" && pnpm install --frozen-lockfile --silent)
(
    cd "$work"
    printf '%s' "Runola $TAG has just been released. The commits in it are \`git log $RANGE\`.

Read those commits and what they changed in crates/ and scripts/. Then read the website's copy
(web/src/routes, web/src/components, web/src/assistants.ts, web/src/site.ts) and README.md, and
find every claim that the release made untrue or left out of date: supported systems and
versions, defaults, what the first run looks like, settings names, what is uploaded, file
names, commands, sizes. Check each claim against the code, not the commit messages alone.

Fix only what is wrong or missing, in the voice already there: short plain sentences, no
marketing words. Don't restyle, restructure or add sections unless a new feature has nowhere
to go. Don't touch web/src/routeTree.gen.ts or anything outside web/ and README.md. Run
\`pnpm -C web typecheck\` when done. Don't commit. If nothing is out of date, change nothing.

Finish with a short list of what you changed and why, citing the file in crates/ that shows it." \
        | claude -p --permission-mode acceptEdits \
            --allowedTools "Read" "Edit" "Write" "Grep" "Glob" \
            "Bash(git log:*)" "Bash(git show:*)" "Bash(git diff:*)" "Bash(pnpm -C web typecheck)" \
        | tee "$summary_file"
)

cd "$work"
git checkout -q -- web/src/routeTree.gen.ts 2>/dev/null || true
if [[ -z "$(git status --porcelain -- web README.md)" ]]; then
    echo "The site's copy already matches $TAG."
    exit 0
fi
summary="$(cat "$summary_file")"
git add -A web README.md
git commit -q -m "Website copy for $TAG" -m "$summary"
git push -q -u origin "$BRANCH"
gh pr create -R "$REPO" --base master --head "$BRANCH" \
    --title "Website copy for $TAG" \
    --body "Claude Code read what changed in \`$RANGE\` and checked the website's copy against it.

$summary

The site was deployed from \`$TAG\` without these. Once merged: \`scripts/site-release.sh --deploy-master\`.

🤖 Generated with [Claude Code](https://claude.com/claude-code)"
