# Evaluation on real merged commits

Each case is a C commit that an open-source project reviewed and merged. The commit's parent is the old version and the merged commit is the new one. There are two kinds:

- **Fixes.** A fix changes what the function does for some input, by definition. So for the function the fix changed, the right answer from `shipm check` is `changed`, with an input that shows the difference.
- **Refactors.** A refactor keeps what the function does for every input; each case file says why, edge cases included. The right answer is `same`. Any finding on a refactor (`changed`, `new_crash` or `conditional`) is a false alarm, and the summary counts them. `unknown` is not a false alarm, but it is not a right answer either.

Fixes alone would only measure how many bugs shipm finds: a tool that answered `changed` for everything would find them all. The refactors measure the other half, how often shipm cries wolf.

## Results

<!-- results -->
From [eval run 49204084048](https://github.com/trestoncuzzort/shipm/actions/runs/49204084048) on GitHub's `ubuntu-24.04` runner, at commit `5f3ba7e`:

**2 of 3 merged fixes found as expected.**

| Case | Function | Expected | shipm | Seconds |
|---|---|---|---|---|
| [json-c](https://github.com/json-c/json-c/pull/992) | `json_patch_apply_test` | changed | unknown: unsupported type: parameter res: struct json_object ** (no) | 0 |
| [libuv](https://github.com/libuv/libuv/pull/5414) | `uv__utf8_decode1_slow` | changed | changed (yes) | 2 |
| [msgpack-c](https://github.com/msgpack/msgpack-c/pull/1209) | `msgpack_object_print_buffer` | changed | changed (yes) | 63 |

The inputs shipm found, from the reports of that run:

- **libuv:** the lead byte `a = 247` (`0xF7`, which announces a four-byte sequence) with only two bytes left (`pe = buffer start + 2`). The old decoder returns `32061`; the fixed one rejects the sequence with `-1` (`4294967295` as `unsigned`).
- **msgpack-c:** an object of type 8 (`MSGPACK_OBJECT_BIN`) with size 0, printed into an 8-byte buffer. The old version returns `0` (failure); the fixed one prints `""` and returns `2`. The replay ran against glibc's real `snprintf`, not a stand-in.
<!-- /results -->

`results.json` in this folder is the record of that run: for each case, the outcome, the reason when there is one, whether it matched, and the seconds `shipm check` took (the clone and the build are not counted).

## What these numbers do and do not say

- **This is a development set, not a held-out test.** The three fixes are pull requests by this repository's author. Cursors, end pointers, length parameters and structures passed by value were added to shipm after reading the libuv and msgpack-c fixes. So were the unwind schedule and the C library replay. A held-out set, chosen before shipm is changed for it, is the next step.
- **The miss is a known limit.** `json_patch_apply_test` takes pointers to structures (`struct json_object **`), which shipm does not model yet. It says so (`unknown: unsupported type`) instead of guessing.
- **Three cases are three cases.** They show that the pipeline works on real projects, real build flags and real C library calls. They are not a detection rate.

## Running it

```sh
cargo build --release
./target/release/shipm eval evals/cases --out eval-out
```

It needs the Linux tools from `tools/install-linux-deps.sh`, `cmake`, and the network. Each case's repository is cloned and its build is configured outside the sandbox: that is how `compile_commands.json` gets written. `shipm check` then runs as it always does, with the preprocessor, CBMC and the replays inside the sandbox. The [eval workflow](../.github/workflows/eval.yml) runs this on demand and weekly, from this repository's default branch only, and uploads the results.

## Case format

One TOML file per fix, in `cases/`:

| Field | Meaning |
|---|---|
| `repo` | The repository's https URL. |
| `pull_request` | The merged pull request. |
| `base`, `head` | Full SHAs: the commit the fix was merged onto (for a merge commit, its first parent) and the merged commit. |
| `file`, `function` | The function the fix changed. `shipm check` compares only that one. |
| `build` | Shell commands, run in a checkout of `base`, that write the compilation database. |
| `compile_commands` | Where they write it. Default: `build/compile_commands.json`. |
| `expect` | For a fix, `changed`, or `changed_old_crashes` for a fix that removes a crash from the old version. For a refactor, `same`. |
