#!/usr/bin/env bash
# fetch.sh DIR: fetches the two commits a pull request's check compares into
# DIR/repo, and checks out the older one.
#
# The older one is the merge base: the last commit the pull request shares
# with the branch it targets, so already the project's own code. The pull
# request's commit is fetched as data and never checked out here.
#
# Reads the event from GITHUB_EVENT_PATH, and SHIPM_TOKEN, which may be empty
# for a public repository. Writes merge-base and head to GITHUB_OUTPUT.
set -euo pipefail

dir="$1"
url="$GITHUB_SERVER_URL/$GITHUB_REPOSITORY"

commit_of() {
  local sha
  sha="$(jq -r ".pull_request.$1.sha" "$GITHUB_EVENT_PATH")"
  if ! [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; then
    echo "::error::the event names no $1 commit" >&2
    return 1
  fi
  echo "$sha"
}
target="$(commit_of base)"
head="$(commit_of head)"

# The token goes to git through its environment, for the fetches alone: it is
# in no file and on no command line.
fetch() {
  local repo="$1" basic
  shift
  if [ -z "${SHIPM_TOKEN:-}" ]; then
    git -C "$repo" fetch --quiet --no-tags "$@"
    return
  fi
  basic="$(printf 'x-access-token:%s' "$SHIPM_TOKEN" | base64 -w0)"
  echo "::add-mask::$basic"
  GIT_CONFIG_COUNT=1 \
    GIT_CONFIG_KEY_0="http.$GITHUB_SERVER_URL/.extraheader" \
    GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $basic" \
    git -C "$repo" fetch --quiet --no-tags "$@"
}

# The whole history, without files, only to find the merge base: in a history
# cut short, git can name a commit that is too old.
git init --quiet --bare --template= "$dir/history.git"
git -C "$dir/history.git" remote add origin "$url"
fetch "$dir/history.git" --filter=tree:0 origin "$target" "$head"
if ! merge_base="$(git -C "$dir/history.git" merge-base --all "$target" "$head")"; then
  echo "::error::the pull request shares no commit with the branch it targets"
  exit 1
fi
# With several, no single range holds all that merging changes: a merge in the
# pull request can take back what the target has since the one git would pick.
if [ "$(wc -l <<<"$merge_base")" -ne 1 ]; then
  echo "::error::the pull request and the branch it targets have more than one merge base, so no one range shows what merging changes: rebase the pull request"
  exit 1
fi

# Both commits with all their files, so nothing is fetched later.
git init --quiet --template= "$dir/repo"
git -C "$dir/repo" remote add origin "$url"
cp "$dir/repo/.git/config" "$dir/git-config" # check.sh puts it back
fetch "$dir/repo" --depth=1 origin "$merge_base" "$head"
git -C "$dir/repo" checkout --quiet --detach "$merge_base"

echo "comparing $merge_base (merge base) with $head (pull request)"
{
  echo "merge-base=$merge_base"
  echo "head=$head"
} >>"$GITHUB_OUTPUT"
