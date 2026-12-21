#!/usr/bin/env bash
# Run from a maintainer's terminal. GitHub Actions handles the release and formula update.
set -euo pipefail
export GH_HOST=github.com
repo=CompuTwin/computwin
tap=CompuTwin/homebrew-tap

fail() { echo "$*" >&2; exit 1; }
[[ $# == 3 && ($1 == --check || $1 == --publish) ]] ||
  fail "Usage: bash scripts/distribution/publish.sh --check|--publish TAG PUBLIC_COMMIT_SHA"
tag=$2
sha=$3
n='(0|[1-9][0-9]*)'
[[ "$tag" =~ ^v$n\.$n\.$n(-preview\.$n)?$ ]] || fail "Unsupported release tag"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || fail "Supply the full public commit SHA"

for project in "$repo" "$tap"; do
  [[ $(gh api "repos/$project" --jq .permissions.push) == true ]] ||
    fail "Missing write access to $project"
done
for workflow in "$repo/actions/workflows/release.yml" "$tap/actions/workflows/update.yml"; do
  [[ $(gh api "repos/$workflow" --jq .state) == active ]] || fail "Inactive workflow $workflow"
done
[[ $(gh api "repos/$repo/compare/$sha...main" --jq .merge_base_commit.sha) == "$sha" ]] ||
  fail "The reviewed commit must be on public main"
gh api "repos/$repo/contents/.github/workflows/release.yml?ref=$sha" --silent
refs=$(gh api "repos/$repo/git/matching-refs/tags/$tag" --jq '.[].ref')
if grep -Fxq "refs/tags/$tag" <<< "$refs"; then
  fail "Tag already exists. See docs/releasing.md for recovery."
fi
echo "Checked $repo $tag at $sha"
if [[ $1 == --check ]]; then exit 0; fi

gh api "repos/$repo/git/refs" --method POST -f ref="refs/tags/$tag" -f sha="$sha" --silent
echo "Created $tag. Follow the build at https://github.com/$repo/actions/workflows/release.yml"
for ((i=0; i<30; i++)); do
  run=$(gh api "repos/$repo/actions/workflows/release.yml/runs?event=push&head_sha=$sha" \
    --jq ".workflow_runs[] | select(.head_branch == \"$tag\") | .id")
  if [[ -n "$run" ]]; then break; fi
  sleep 5
done
[[ "$run" =~ ^[0-9]+$ ]] || fail "Could not identify one release run. Check the original tag in Actions."
gh run watch "$run" -R "$repo" --exit-status --compact --interval 15
[[ $(gh api "repos/$repo/commits/refs/tags/$tag" --jq .sha) == "$sha" ]] || fail "Tag moved"
[[ $(gh api "repos/$repo/releases/tags/$tag" --jq .draft) == false ]] || fail "Release is not public"

# The two job tokens are deliberately scoped to their own repositories.
update=$(gh api "repos/$tap/actions/workflows/update.yml/dispatches" --method POST \
  -H 'X-GitHub-Api-Version: 2026-03-10' -f ref=main -F 'inputs[apply]=true' --jq .workflow_run_id)
[[ "$update" =~ ^[0-9]+$ ]] || fail "Check the dispatched update in $tap Actions"
gh run watch "$update" -R "$tap" --exit-status --compact --interval 10
formula=$(gh api "repos/$tap/contents/Formula/computwin.rb?ref=main" -H 'Accept: application/vnd.github.raw+json')
grep -Fxq "  version \"${tag#v}\"" <<< "$formula" || fail "Tap version differs. Check for a newer release."
echo "Published $tag and verified the Homebrew formula."
