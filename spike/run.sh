#!/usr/bin/env bash
# Runs the hand-written differential harness through the pinned CBMC once per
# variant and saves the outputs as test fixtures for the JSON parser.
# Fixtures are the real output with fields shipm never reads removed
# (pragma lists, working directories, progress messages), to keep them small.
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

FLAGS=(--function shipm_harness --unwind 17 --unwinding-assertions
       --unwindset memcmp.0:1025
       --bounds-check --pointer-check --div-by-zero-check
       --signed-overflow-check
       --json-ui --trace)

goto-cc -DVARIANT=0 "$here/diff_harness.c" -o "$work/nostub.goto"
goto-instrument --list-undefined-functions "$work/nostub.goto" > "$out/undefined.txt" 2>&1
echo "list-undefined exit: $?" >> "$out/VERSIONS.txt"
goto-instrument --add-library "$work/nostub.goto" "$work/withlib.goto" > "$out/add-library.log" 2>&1
echo "add-library exit: $?" >> "$out/VERSIONS.txt"
goto-instrument --list-undefined-functions "$work/withlib.goto" > "$out/undefined-after-library.txt" 2>&1
echo "list-undefined after library exit: $?" >> "$out/VERSIONS.txt"
# Which functions have a body once CBMC has linked its own library.
cbmc "$work/nostub.goto" --function shipm_harness --show-goto-functions --json-ui > "$work/functions.raw.json" 2>&1
python3 - "$work/functions.raw.json" > "$out/function-bodies.txt" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
for m in d:
    for f in m.get("functions", []):
        print(f.get("name"), "body" if f.get("isBodyAvailable") else "NO-BODY", "internal" if f.get("isInternal") else "")
    if "functions" not in m and "messageText" not in m:
        print("other keys:", list(m.keys()))
EOF
# What CBMC itself reports when it meets a function with no body.
cbmc "$work/nostub.goto" --function shipm_harness --unwind 17 --json-ui > "$work/nostub.raw.json" 2>&1
python3 - "$work/nostub.raw.json" > "$out/no-body-warnings.txt" <<'EOF'
import json, sys
for m in json.load(open(sys.argv[1])):
    t = m.get("messageText", "")
    if m.get("messageType") not in (None, "STATUS-MESSAGE") or "body" in t:
        print(m.get("messageType"), "|", t)
EOF

trim() {
  python3 - "$1" "$2" <<'EOF'
import json, sys
def strip(x):
    if isinstance(x, dict):
        return {k: strip(v) for k, v in x.items() if k not in ("pragma", "workingDirectory")}
    if isinstance(x, list):
        return [strip(v) for v in x]
    return x
d = json.load(open(sys.argv[1]))
d = [m for m in d if "messageText" not in m]
json.dump(strip(d), open(sys.argv[2], "w"), indent=1)
EOF
}

for v in 0:same 1:changed 2:crash; do
  n="${v%%:*}"
  name="${v#*:}"
  goto-cc -DVARIANT="$n" -DSHIPM_STUBS "$here/diff_harness.c" -o "$work/$name.goto"
  cbmc "$work/$name.goto" "${FLAGS[@]}" > "$work/$name.raw.json" 2> "$out/$name.stderr.txt"
  echo "cbmc $name exit: $?" >> "$out/VERSIONS.txt"
  trim "$work/$name.raw.json" "$out/$name.json"
done

echo "flags: ${FLAGS[*]}" >> "$out/VERSIONS.txt"
cat "$out/VERSIONS.txt"
ls -la "$out"
