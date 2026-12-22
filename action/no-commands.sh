#!/usr/bin/env bash
# no-commands.sh PROGRAM [ARGUMENT...]: runs a program whose output may hold
# text from a pull request.
#
# The runner obeys lines such as "::add-path::..." in a step's output. It
# ignores them from here until it reads a token that nobody can guess.
set -euo pipefail

# One stream for both: the runner reads standard output and standard error
# separately, and could see the closing token before the last error line.
exec 2>&1

token="$(openssl rand -hex 32)"
echo "::stop-commands::$token"
# The empty line ends a last line that the program left open.
trap 'printf "\n::%s::\n" "$token"' EXIT
"$@"
