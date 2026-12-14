#!/usr/bin/env bash
# Installs the Linux tools shipm runs, at pinned versions, on Ubuntu 24.04
# (GitHub's ubuntu-24.04 runner, or WSL with Ubuntu 24.04).
set -euo pipefail

CBMC_VERSION=6.11.0
CBMC_DEB="ubuntu-24.04-cbmc-${CBMC_VERSION}-Linux.deb"
CBMC_SHA256=b3721aa541038384d7801ea3aeabbcddc3e8845ac8f1cbff637cf8dec7481ac8

SUDO=""
if [ "$(id -u)" -ne 0 ]; then SUDO=sudo; fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/$CBMC_DEB" \
  "https://github.com/diffblue/cbmc/releases/download/cbmc-${CBMC_VERSION}/${CBMC_DEB}"
echo "${CBMC_SHA256}  $tmp/$CBMC_DEB" | sha256sum -c -

$SUDO apt-get update -qq
# gcc preprocesses for CBMC and builds the sanitizer replay (libasan and
# libubsan come with it); bubblewrap is the sandbox; prlimit is in util-linux.
$SUDO apt-get install -y -qq gcc bubblewrap util-linux "$tmp/$CBMC_DEB"

# Ubuntu 24.04 can forbid unprivileged user namespaces through AppArmor, which
# bubblewrap needs. On a throwaway CI machine, lift that restriction.
if ! bwrap --unshare-net --ro-bind / / true 2>/dev/null; then
  if [ "${CI:-}" = "true" ]; then
    $SUDO sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
    bwrap --unshare-net --ro-bind / / true
  else
    echo "bubblewrap cannot create a sandbox here: see kernel.apparmor_restrict_unprivileged_userns" >&2
    exit 1
  fi
fi

cbmc --version
gcc --version | head -1
bwrap --version
