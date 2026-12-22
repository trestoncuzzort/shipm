#!/bin/sh
# Records program.json in every folder here: what goto-instrument prints for
# new.c and old.c once goto-cc has linked them, the way src/cbmc.rs links a
# check. A folder's `flags` file holds more arguments for goto-cc.
# Each folder is mounted as /tmp/work, so no path of this machine is recorded.
# usage: record.sh [folder...]
set -eu
cd "$(dirname "$0")"
[ $# -gt 0 ] || set -- */
{ echo "goto-cc: $(goto-cc --version | head -1)"; echo "goto-instrument: $(goto-instrument --version)"; } > VERSIONS.txt
for dir; do
  flags=$(cat "$dir/flags" 2>/dev/null || true)
  bwrap --ro-bind / / --dev /dev --tmpfs /tmp --dir /tmp/work --bind "$dir" /tmp/work --chdir /tmp/work \
    sh -euc "goto-cc $flags new.c old.c -o /tmp/program.goto
      goto-instrument --show-goto-functions --json-ui /tmp/program.goto > program.json"
done
