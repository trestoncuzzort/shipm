#!/usr/bin/env bash
# install-shipm.sh FILE: downloads the released shipm program to FILE.
#
# shipm.sha256, beside this script, names the one binary both actions run and
# its SHA-256. Anything else is refused before it can start.
set -euo pipefail

target="$1"
pin="$(dirname "${BASH_SOURCE[0]}")/shipm.sha256"

read -r sha256 name <"$pin"
if ! [[ "$sha256" =~ ^[0-9a-f]{64}$ ]]; then
  echo "::error::this commit of the shipm action pins no released binary (action/shipm.sha256): use the commit of a release"
  exit 1
fi
if ! [[ "$name" =~ ^shipm-([0-9]+\.[0-9]+\.[0-9]+)-x86_64-linux$ ]]; then
  echo "::error::action/shipm.sha256 names no shipm binary"
  exit 1
fi
version="${BASH_REMATCH[1]}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --proto '=https' --retry 3 -o "$tmp/$name" \
  "https://github.com/trestoncuzzort/shipm/releases/download/v${version}/${name}"
(cd "$tmp" && echo "$sha256  $name" | sha256sum --check --strict -)
install -D -m 755 "$tmp/$name" "$target"
