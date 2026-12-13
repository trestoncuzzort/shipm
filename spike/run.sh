#!/usr/bin/env bash
# Runs the hand-written differential harness through the pinned CBMC once per
# variant and saves the raw outputs as test fixtures for the JSON parser.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../tests/fixtures/cbmc"
work="$(mktemp -d)"
mkdir -p "$out"

{
  cbmc --version
  clang --version | head -1
  bwrap --version
} > "$out/VERSIONS.txt"

FLAGS=(--function shipm_harness --unwind 8 --unwinding-assertions
       --bounds-check --pointer-check --div-by-zero-check
       --signed-overflow-check --nondet-static
       --json-ui --trace --trace-json-extended)

goto-cc -DVARIANT=0 "$here/diff_harness.c" -o "$work/nostub.goto"
goto-instrument --list-undefined-functions "$work/nostub.goto" > "$out/undefined.txt" 2>&1
echo "list-undefined exit: $?" >> "$out/VERSIONS.txt"

for v in 0:same 1:changed 2:crash; do
  n="${v%%:*}"
  name="${v#*:}"
  goto-cc -DVARIANT="$n" -DSHIPM_STUBS "$here/diff_harness.c" -o "$work/$name.goto"
  cbmc "$work/$name.goto" "${FLAGS[@]}" > "$out/$name.json" 2> "$out/$name.stderr.txt"
  echo "cbmc $name exit: $?" >> "$out/VERSIONS.txt"
done

echo "flags: ${FLAGS[*]}" >> "$out/VERSIONS.txt"
cat "$out/VERSIONS.txt"
