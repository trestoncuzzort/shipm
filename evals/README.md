# Evaluation on real merged fixes

Each case is a C bug fix that an open-source project reviewed and merged. The fix's parent commit is the old version and the merged commit is the new one. A fix changes what the function does for some input, by definition. So for the function the fix changed, the right answer from `shipm check` is `changed`, with an input that shows the difference.

## Results

<!-- results -->
Not run on CI yet.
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
| `expect` | `changed`, or `changed_old_crashes` for a fix that removes a crash from the old version. |
