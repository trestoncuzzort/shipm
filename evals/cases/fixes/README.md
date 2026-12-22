# Held-out fixes

41 bug fixes that C projects reviewed and merged. Each one changes what a function does for some input, so the right answer from `shipm check` on that function is `changed`, with an input that shows it.

They are pull requests by this repository's author: every merged one that fixes C code, as listed on 2026-12-21, except the three in [`fixes-dev`](../fixes-dev). shipm was developed on those three. It was never run on these while it was built, which is what makes their number worth publishing.

## The rules

They were fixed before shipm ran on any of the cases, and the cases were written by them on 2026-12-21.

- **What is in.** A pull request is left out only when it changes no function in a `.c` file that is not a test, or when no compilation database can be produced for the file on Ubuntu 24.04 with `apt` packages. How shipm answers is never a reason. One of 42 was left out: it changes a Python generator and a test.
- **The function.** The one the pull request's own description names as fixed. When it names none or several, the first changed function in diff order.
- **The commits.** The commit the fix was merged onto and the merged commit, from the project's own history, so that the diff between them is the pull request and nothing else.
- **The expected answer.** `changed`, or `changed_old_crashes` when the fix removes a crash or undefined behaviour of the old version. It comes from the pull request and the code. A fix for an endless loop is `changed`.
- **The build.** The project's own CMake or Meson setup where it has one, otherwise the fewest commands that give the file its generated headers and its real compiler flags.
- **Nothing is adjusted to get a better answer:** not the function, not the flags, not the commits. `unknown` is a result.

[`record.tsv`](record.tsv) has one line for each of the 42 pull requests: kept or left out, the function, and which rule chose it. The comment at the top of each case file says what was wrong, for which inputs, and what the old and the fixed version do there.

## Reading the number

- `betaflight-15979` and `inav-12206` fix the same bug in a file both projects share. They are two pull requests, one function and one fix.
- Most of these functions take a pointer to a structure of their project, which shipm does not model yet, so most answers are `unknown: unsupported type`. That is the honest state, and it is the first thing on the roadmap.
- A defect of shipm that these cases showed is not fixed before the published run, unless it made shipm answer `same` where there is a difference. [The evaluation's page](../../README.md) lists both kinds.
