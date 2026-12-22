#!/usr/bin/env bash
# Lets bubblewrap start a sandbox on a CI machine with Ubuntu 24.04. Every
# other program stays under Ubuntu's restriction on user namespaces.
set -euo pipefail

sandbox_starts() { bwrap --unshare-all --ro-bind / / true; }

if sandbox_starts 2>/dev/null; then exit 0; fi

SUDO=""
if [ "$(id -u)" -ne 0 ]; then SUDO=sudo; fi

$SUDO install -m 644 "$(dirname "${BASH_SOURCE[0]}")/apparmor-bwrap" /etc/apparmor.d/bwrap
$SUDO apparmor_parser --replace /etc/apparmor.d/bwrap
sandbox_starts
