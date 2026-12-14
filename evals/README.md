# Evaluation on real merged commits

Each case is a C commit that an open-source project reviewed and merged. The commit's parent is the old version and the merged commit is the new one. There are two kinds:

- **Fixes.** A fix changes what the function does for some input, by definition. So for the function the fix changed, the right answer from `shipm check` is `changed`, with an input that shows the difference.
- **Refactors.** A refactor keeps what the function does for every input; each case file says why, edge cases included. The right answer is `same`. Any finding on a refactor (`changed`, `new_crash` or `conditional`) is a false alarm, and the summary counts them. `unknown` is not a false alarm, but it is not a right answer either.

Fixes alone would only measure how many bugs shipm finds: a tool that answered `changed` for everything would find them all. The refactors measure the other half, how often shipm cries wolf.

## Results

<!-- results -->
From [eval run 49236636989](https://github.com/trestoncuzzort/shipm/actions/runs/49236636989) on GitHub's `ubuntu-24.04` runner, at commit `51d7500`, with the default time cap of 600 seconds per function:

**2 of 3 merged fixes found as expected. 3 of 5 refactors judged the same; 0 false alarms.**

| Case | Function | Expected | shipm | Seconds |
|---|---|---|---|---|
| [c-ares-dns-flags-arevalid](https://github.com/c-ares/c-ares/pull/583) | `ares_dns_flags_arevalid` | same | same (yes) | 1 |
| [c-ares-log2](https://github.com/c-ares/c-ares/pull/583) | `ares__log2` | same | unknown: time cap (no) | 601 |
| [json-c](https://github.com/json-c/json-c/pull/992) | `json_patch_apply_test` | changed | unknown: unsupported type: parameter res: struct json_object ** (no) | 0 |
| [libuv-inet-pton6](https://github.com/libuv/libuv/pull/4789) | `inet_pton6` | same | both_misbehave (yes) | 65 |
| [libuv](https://github.com/libuv/libuv/pull/5414) | `uv__utf8_decode1_slow` | changed | changed (yes) | 1 |
| [msgpack-c](https://github.com/msgpack/msgpack-c/pull/1209) | `msgpack_object_print_buffer` | changed | changed (yes) | 60 |
| [zlib-ng-adler32-combine](https://github.com/zlib-ng/zlib-ng/pull/2149) | `adler32_combine_` | same | unknown: time cap (no) | 600 |
| [zlib-ng-crc32-braid](https://github.com/zlib-ng/zlib-ng/pull/2072) | `crc32_braid` | same | same (yes) | 212 |

The inputs shipm found for the fixes, from the reports of that run:

- **libuv:** the lead byte `a = 247` (`0xF7`, which announces a four-byte sequence) with only two bytes left (`pe = buffer start + 2`). The old decoder returns `32061`; the fixed one rejects the sequence with `-1` (`4294967295` as `unsigned`).
- **msgpack-c:** an object of type 8 (`MSGPACK_OBJECT_BIN`) with size 0, printed into a 6-byte buffer. The old version returns `0` (failure); the fixed one prints `""` and returns `2`. The replay ran against glibc's real `snprintf`, not a stand-in.

On the refactors:

- **Proved the same, with no bound reached:** `ares_dns_flags_arevalid` and `crc32_braid`. For `crc32_braid` that covers the whole braided CRC loop on buffers of up to 8 bytes.
- **`inet_pton6` counts as right, but only just.** It writes 16 bytes into `dst`, and the harness gives every pointer parameter a buffer of 8 elements, so both versions overflow it on the same input. shipm reports that as `both_misbehave`, which says there is no difference, so it matches. A real caller passes 16 bytes; buffer sizes taken from the function's own writes would make this a plain `same`.
- **Both time caps are on arithmetic.** `ares__log2` has no loop at all. It multiplies a 64-bit value by a constant and looks the result up in a table. `adler32_combine_` takes a 64-bit length modulo 65521 and multiplies 32-bit sums. CBMC turns arithmetic into a SAT problem, and proving two multipliers or dividers equal is a known hard case for SAT solvers. That is the likely cause; it is not yet measured. Neither run found a difference: the cap ended both before the first unwind bound finished.
<!-- /results -->

`results.json` in this folder is the record of that run: for each case, the outcome, the reason when there is one, whether it matched, and the seconds `shipm check` took (the clone and the build are not counted).

## What these numbers do and do not say

- **The fixes are a development set, not a held-out test.** The three fixes are pull requests by this repository's author. Cursors, end pointers, length parameters and structures passed by value were added to shipm after reading the libuv and msgpack-c fixes. So were the unwind schedule and the C library replay.
- **The refactors were held out.** They are other people's commits in libuv, zlib-ng and c-ares. They were picked by fixed rules (a merged pull request, a function shipm's types cover, and an argument that the change keeps every input's result) and run once, with no change to shipm after reading them. All five are small changes (casts, parentheses, a folded expression); larger refactors are harder, and the next to add.
- **The miss on fixes is a known limit.** `json_patch_apply_test` takes pointers to structures (`struct json_object **`), which shipm does not model yet. It says so (`unknown: unsupported type`) instead of guessing.
- **Eight cases are eight cases.** They show that the pipeline works on real projects, real build flags and real C library calls, and that it did not cry wolf on five real refactors. They are not a detection rate or a false-alarm rate.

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
