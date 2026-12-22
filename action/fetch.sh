#!/usr/bin/env bash
# fetch.sh DIR: fetches the two commits a pull request's check compares into
# DIR/repo, and checks out the older one.
#
# They are what merging changes. GitHub starts the check from a commit that
# merges the pull request into its target branch. The new version is that
# commit, and the old one its first parent: the target branch as it is, so
# the project's own code. The pull request's own commit would not do: it can
# start from an old state of the target, where its code means something else.
# The merge holds the pull request's code, so it is fetched as data and never
# checked out here.
#
# Reads GITHUB_SHA, the event from GITHUB_EVENT_PATH, and SHIPM_TOKEN, which
# may be empty for a public repository. Writes target, merge and receipt (the
# name the receipt is uploaded under) to GITHUB_OUTPUT.
set -euo pipefail

dir="$1"
url="$GITHUB_SERVER_URL/$GITHUB_REPOSITORY"

stop() {
  echo "::error::$1"
  exit 1
}
of_event() { jq -r ".pull_request.$1" "$GITHUB_EVENT_PATH"; }

merge="$GITHUB_SHA"
head="$(of_event head.sha)"
number="$(of_event number)"
branch="$(of_event base.ref)"
for sha in "$merge" "$head"; do
  [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || stop "the event does not name the commits of a pull request"
done
[[ "$number" =~ ^[0-9]+$ ]] || stop "the event does not name a pull request"

# The token goes to git through its environment, for the fetches alone: it is
# in no file and on no command line.
fetch() {
  local basic
  if [ -z "${SHIPM_TOKEN:-}" ]; then
    git -C "$dir/repo" fetch --quiet --no-tags --depth=1 origin "$1"
    return
  fi
  basic="$(printf 'x-access-token:%s' "$SHIPM_TOKEN" | base64 -w0)"
  echo "::add-mask::$basic"
  GIT_CONFIG_COUNT=1 \
    GIT_CONFIG_KEY_0="http.$GITHUB_SERVER_URL/.extraheader" \
    GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $basic" \
    git -C "$dir/repo" fetch --quiet --no-tags --depth=1 origin "$1"
}

# Both commits with all their files, so nothing is fetched later.
git init --quiet --template= "$dir/repo"
git -C "$dir/repo" remote add origin "$url"
cp "$dir/repo/.git/config" "$dir/git-config" # check.sh puts it back
fetch "$merge"
# As the commit itself names them: git hides the parents of a history cut short.
commit="$(git -C "$dir/repo" cat-file commit "$merge")"
mapfile -t parents < <(sed -n '/^$/q; s/^parent //p' <<<"$commit")
if [ "${#parents[@]}" -ne 2 ] || [ "${parents[1]}" != "$head" ]; then
  stop "the commit this run started from does not merge the pull request's commit into its target branch: push to the pull request again"
fi
target="${parents[0]}"
fetch "$target"
git -C "$dir/repo" checkout --quiet --detach "$target"

# A receipt does not say which pull request it is for, and one commit can have
# several, to different branches. So the name does, and the comment asks for
# exactly this one. A branch's name can hold what a file's cannot.
branch="$(printf '%s' "$branch" | sha256sum)"

echo "comparing $target (the target branch) with $merge (the pull request merged into it)"
{
  echo "target=$target"
  echo "merge=$merge"
  echo "receipt=shipm-receipt-$number-${branch:0:16}.json"
} >>"$GITHUB_OUTPUT"
