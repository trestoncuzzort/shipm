# Evaluation on cases with a known answer

`shipm eval` runs `shipm check` on C code whose right answer is known beforehand, and counts how often shipm gives it. There are two kinds of case:

- **A change that alters what the function does:** a merged bug fix, or a pair of versions labelled different. The right answer is a difference, with an input that shows it.
- **A change that keeps what the function does:** a merged refactor, a commit that claims no functional change, or a pair labelled equivalent. The right answer is no difference, and any finding is a false alarm.

The first kind alone would only measure how much shipm finds: a tool that answered `changed` for everything would find it all. The second kind measures how often it cries wolf.

## Results

<!-- results -->
<!-- Written by `shipm eval readme` from results.json. Do not edit. -->

**Of 5 changes that keep what a function does, shipm judged 2 the same, found both versions failing alike in 1 and raised 0 false alarms.**

From [eval run 49236636989](https://github.com/trestoncuzzort/shipm/actions/runs/49236636989) at commit [`51d7500`](https://github.com/trestoncuzzort/shipm/commit/51d750030c8821a602e7430cd8e6bab1666a1f5f), 8 cases in 1 job, with a time cap of 600 seconds per function. Each case was checked once. "Same" holds within the bounds: loops unwound up to 17 times, 8 elements behind each pointer parameter, 8 answers per outside function. Tools: shipm 0.1.0, CBMC 6.11.0, `gcc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0`.

| Set | Right answer | Cases | Not run | Right | Old crash shown | False alarms | Missed: `unknown` | Missed: no difference reported | Missed: other |
|---|---|---|---|---|---|---|---|---|---|
| `fixes-dev` | a difference | 3 | 0 | 2 | - | - | 1 | 0 | 0 |
| `refactors` | no difference | 5 | 0 | 3 | - | 0 | 2 | - | 0 |

Reasons for `unknown`, over all sets: `time cap` 2, `unsupported type` 1.

Every case, with shipm's answer: [results.md](results.md).
<!-- /results -->

The block above and [results.md](results.md) are written by `shipm eval readme` from [results.json](results.json), the record the run itself wrote. A test in `tests/eval_cases.rs` fails when either differs from what that file gives.

## The sets

| Set | What it holds |
|---|---|
| `fixes-dev` | Merged fixes shipm was developed on: pull requests by this repository's author. Cursors, end pointers, length parameters and structures passed by value were added to shipm after reading them, and so were the unwind schedule and the C library replay. A set whose name ends in `-dev` is shown and left out of every total. |
| `refactors` | Refactors other people merged in libuv, zlib-ng and c-ares, picked by fixed rules (a merged pull request, a function shipm's types cover, and an argument that every input keeps its result). shipm was not changed after reading them. All are small: casts, parentheses, a folded expression. |
| `fixes` | Held-out merged fixes: this repository's author's other merged pull requests that fix C code, in projects other people maintain. Written by rule before shipm ran on any of them; [the set's page](cases/fixes/README.md) has the rules and a record of every pull request. |
| `nfc` | Twenty commits by other people, in eight of twelve C projects chosen ahead, whose own message says they change no behaviour. The right answer is `same`; the claim is the author's and was not verified, so a finding here is a false alarm or a change the author did not intend. The rule was committed before the search, and the selection before shipm ran on it; [the set's page](cases/nfc/README.md) has both. |
| `eqbench` | All 272 C pairs of [EqBench](https://github.com/shrBadihi/EqBench), a published benchmark for equivalence checkers, with its authors' labels: 147 equivalent, 125 different. Imported by a script, byte for byte. Nine labels are disputed in EqBench's issue 15 and are kept as published, so a right finding on those counts as a false alarm; [the set's page](cases/eqbench/README.md) lists them. |

A set is a folder in `cases/`. What goes into it is decided by the set's rule, never by how shipm does on it.

## What counts as right

This is `Expect::matches` and `Expect::false_alarm` in [`src/eval/case.rs`](../src/eval/case.rs):

| The case | Right | False alarm | Missed |
|---|---|---|---|
| A fix (`expect = "changed"` or `"changed_old_crashes"`) | `changed`, whether or not the old version crashes | - | every other answer |
| A pair labelled different (`expect = "changed"`) | `changed`, whether or not the old version crashes, or `new_crash` | - | every other answer |
| A commit or a pair with `expect = "same"` | `same`, or `both_misbehave` | `changed`, `new_crash` or `conditional` | `unknown`, or no answer |

- Some fixes have inputs of both kinds: some crash the old version, others only get a different result. shipm shows one input, and which kind is the solver's choice, so either one finds the fix. Whether the crash was shown is a count of its own, **Old crash shown**: of the cases labelled `changed_old_crashes` that were found, how many have an input that crashes the old version.
- A pair's label says that some input tells the versions apart, not whether one of them crashes there, so either finding is right. `conditional` is not: it holds only if outside code can answer as a stand-in did.
- `both_misbehave` says that both versions fail a sanitizer check on the same input. It reports no difference, so it is right where there is none, and a miss where there is one.
- `unknown` is never right and never a false alarm.
- The misses are counted in three parts. **No difference reported** is the serious one: shipm answered `same` or `both_misbehave` where there is a difference. **Other** is a finding of the wrong kind, a function shipm did not compare (`missing`), or a check that ended with an error (`error`).
- **Not run** means that the case's own clone or build failed (a missing package, a network error, no compilation database), so shipm was never asked. Such a case counts neither as found nor as missed. The results show the last lines its build printed, and the run's files hold the whole `build.log`.

"Right" is about the kind of answer. It does not say that the input shipm found is the one the fix was written for; the finding beside each case in [results.md](results.md) shows the input.

## Running it

```sh
cargo build --release
./target/release/shipm eval evals/cases --out eval-out --twice
```

It needs the Linux tools from `tools/install-linux-deps.sh`, the network, `cmake`, and the packages that `shipm eval packages evals/cases` lists. Each commit case's repository is cloned and its build is configured outside the sandbox: that is how `compile_commands.json` gets written. `shipm check` then runs as it always does, with the preprocessor, CBMC and the replays inside the sandbox. Every case file is read and checked before the first clone.

Cases run one at a time, because an outcome that depends on a time cap is another measurement on a busy machine. `--twice` checks each case a second time in the same checkout and compares the two receipts byte for byte. A check that comes near its time cap depends on the machine's speed: one run may finish and the next answer `unknown: time cap`, or get further before it stops (`no difference up to unwind 4`). The results name each case whose two receipts differ, with both answers. `--set NAME` runs one set.

`eval-out/` then holds `results.json`, `summary.md` (what `results.md` shows) and, for each case, `<set>/<case>/` with the receipt, the report and the build log.

To spread a run over several machines, give each one a shard, then merge:

```sh
./target/release/shipm eval evals/cases --shard 1/2 --out shards/1 --twice
./target/release/shipm eval evals/cases --shard 2/2 --out shards/2 --twice
./target/release/shipm eval merge shards --out eval-out
```

The merge refuses anything but one whole run: a missing shard, a shard that stopped early, or shards with other cases, caps or commits.

The [eval workflow](../.github/workflows/eval.yml) does this on GitHub's `ubuntu-24.04` runners, on demand and weekly, from this repository's default branch only. To publish a run, put its `results.json` (in the artifact `eval-results`) in this folder and run `shipm eval readme`.

## Case format

**A commit case** is one file, `cases/<set>/<name>.toml`. The comment at its top says what the commit changes, for which inputs, and what each version does there; for a case expected `same`, why every input keeps its result.

| Field | Meaning |
|---|---|
| `repo` | The repository's https URL on GitHub. |
| `pull_request` or `commit` | The page of the merged pull request, or of the commit `head` when it came through none. |
| `base`, `head` | Full SHAs: the commit the change was merged onto (for a merge commit, its first parent) and the merged commit. |
| `file`, `function` | The function to compare. `shipm check` compares only that one. |
| `build` | Shell commands, run in a checkout of `base`, that write the compilation database. |
| `compile_commands` | Where they write it. Default: `build/compile_commands.json`. |
| `apt` | Optional: Ubuntu 24.04 packages the `build` commands need. |
| `expect` | `changed`; `changed_old_crashes` for a fix that removes a crash from the old version; or `same`. |

**A pair case** is a folder, `cases/<set>/<name>/`, with `old.c`, `new.c` and `case.toml`. The two files become the two commits of a repository.

| Field | Meaning |
|---|---|
| `function` | The function to compare. |
| `expect` | `changed` or `same`: the pair's label. |
| `source` | The https URL the pair came from. |
| `cflags` | Optional compiler flags. Default: `-std=c11`. |

A name is lowercase letters, digits and `-`.
