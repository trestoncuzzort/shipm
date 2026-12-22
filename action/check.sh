#!/usr/bin/env bash
# check.sh DIR: runs `shipm check` on the commits fetch.sh put in DIR/repo,
# leaves receipt.json and report.md in DIR/out, and copies the receipt to
# DIR/RECEIPT, the name it is uploaded under.
#
# Reads TARGET, MERGE, RECEIPT, COMPILE_COMMANDS, EXTRA_CFLAGS, TIME_CAP and
# RUN_CAP.
set -euo pipefail

dir="$1"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# shipm has git write the pull request's files to a folder outside the
# sandbox. Git must not run a program for that: a hook or a filter the
# project's setup installed could start a script from those very files.
cp "$dir/git-config" "$dir/repo/.git/config"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null

args=("$TARGET..$MERGE" --out "$dir/out" --time-cap "$TIME_CAP" --run-cap "$RUN_CAP")
if [ -n "$COMPILE_COMMANDS" ]; then args+=(--compile-commands "$COMPILE_COMMANDS"); fi
if [ -n "$EXTRA_CFLAGS" ]; then args+=("--cflags=$EXTRA_CFLAGS"); fi

cd "$dir/repo"
bash "$here/no-commands.sh" "$dir/shipm" check "${args[@]}"

cp "$dir/out/receipt.json" "$dir/$RECEIPT"
# The report is Markdown that shipm has escaped.
cat "$dir/out/report.md" >>"$GITHUB_STEP_SUMMARY"
