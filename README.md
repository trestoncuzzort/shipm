# shipm

**Shows what a pull request changes in a C program's behaviour.** For every function a pull request changes, shipm calls the old and the new version with the same inputs and compares what they do. A bounded model checker then either proves that the two versions agree within stated bounds, or finds an input where they differ. Each difference is replayed on real compiled code under sanitizers before it is reported.

> **Status: milestone 1 of 9, built in the open.** Milestone 1 is the `shipm check` command for C. It runs end to end. On real merged commits it finds two of three fixes, and on five refactors from other projects it raises no false alarm (see [Evaluation](#evaluation-on-real-merged-commits)). The GitHub Action is next. The table under [How it works](#how-it-works) lists what works. Nothing in this README claims more than that.

## Why

Maintainers get more pull requests than they can read closely, and more of them are now written by machines: about a quarter of new pull requests are estimated to be AI slop ([Linux Foundation, via Help Net Security](https://helpnetsecurity.com/2026/10/26/linux-foundation-open-source-ai-slop)). Tools that help with triage detect AI use, check policy, or give a risk score. None of them answers the question a reviewer actually has: *what does this change do to the program?* Tests do not answer it either, because they only cover the cases someone thought of. Research systems compare old and new versions of a program, but none is a tool a C maintainer can install. The one pull-request action found that runs a model checker on C ([AProver](https://github.com/agentic-prover/aprover)) checks only the new version, and it needs an API key, so it cannot run on pull requests from forks. [docs/design.md](docs/design.md) has the full design, with the evidence for each gap.

shipm answers a narrower question that can be checked: **for which inputs does the new version of a function behave differently from the old one?** The answer is a proof (within bounds), a concrete input, or an honest "unknown".

## The idea: the old code is the specification

Nobody writes specifications for a pull request. But every pull request comes with one for free: the code it replaces. shipm builds one program that holds both versions of the changed function, gives them the same inputs, and compares their results:

- the return value;
- memory the function can reach through its pointer arguments;
- file-scope variables the function reads or writes, and `errno`;
- calls to code outside the file, compared in order and with their arguments.

[CBMC](https://github.com/diffblue/cbmc) explores every input up to the bounds. If both versions always agree, the function is reported `same` together with its bounds. If CBMC finds a difference, shipm compiles both versions with AddressSanitizer and UndefinedBehaviorSanitizer, runs them on that input in a sandbox, and shows both outputs side by side. **A difference that does not replay is never reported as a change, and no AI model decides any verdict.**

## What a check reports

Each changed function gets one outcome:

| Outcome | Meaning |
|---|---|
| `same` | Proved equal for every input within the printed bounds (loop unwinding, buffer sizes, number of outside calls). `bounded: true` means a bound was reached, so paths past it were not explored. |
| `changed` | An input where the versions differ, replayed for real, with both outputs. `old_crashes: true` marks a fix: the old version fails a sanitizer check on that input and the new one does not. |
| `conditional` | A difference that replays only with the stand-ins' answers for code outside the file. It is real if that code can return those answers. |
| `new_crash` | An input where the new version fails a memory-safety or undefined-behaviour check and the old version does not. |
| `both_misbehave` | Both versions fail the same kind of check on the same input. The change keeps that failure; what each version does after it is not compared, because a replay stops where its version fails. It matters only if a real caller can pass that input, because the harness leaves inputs such as indexes free. |
| `unknown` | With a reason: an unsupported type, a time cap, missing build information, or a difference that did not replay. |

## Install

On Ubuntu 24.04 (or WSL):

```sh
bash tools/install-linux-deps.sh   # CBMC 6.11.0 (SHA-256 checked), gcc, bubblewrap
cargo install --path .
```

bubblewrap needs unprivileged user namespaces. Ubuntu 24.04 can forbid them through AppArmor (`kernel.apparmor_restrict_unprivileged_userns`). The install script lifts that only on a CI machine and stops with a message elsewhere. shipm itself starts a test sandbox before each check, and stops with exit 2 when the sandbox cannot start.

## Use

```sh
shipm check main..my-branch --compile-commands build/compile_commands.json
```

Projects without a `compile_commands.json` can pass flags instead, as in `--cflags "-std=c11 -Iinclude"`. shipm writes `out/report.md`, `out/receipt.json` and each generated harness under `out/harness/`. It exits with 0 when the check finished, whatever the outcomes, and with 2 on a missing tool, a sandbox that cannot start, or a bad input. With `--fail-on-change`, it exits with 3 when a function changed or newly crashes.

This is the whole `report.md` for the `off_by_one` fixture, where `i >= 8` became `i > 8`:

```markdown
**shipm** `3ba8e63304e3..c080b4f65361`: 1 changed.

### Changed

- `clamp_index` in `src/case.c`: the return value differs for `i = 8`: the old version returns `7`, the new one `8`.

Bounds: loops unwound up to 17 times, 8 elements behind each pointer parameter, 8 answers per outside function per version. "Same" holds within these bounds; "bounded" marks a function where one was reached, so paths past it were not explored.

<details><summary>Inputs</summary>

`clamp_index` in `src/case.c`:

- i = `8`

</details>

<details><summary>What "same" does not cover</summary>

- Changes outside every function in a .c file (macros, global variables, types, and anything in a header) are not traced to the functions that use them; a changed header is named in the report.
- (17 more lines: every limit of the check, listed in full in each report and receipt.)

shipm 0.1.0, CBMC 6.11.0, gcc (Ubuntu 13.3.0-6ubuntu2~24.04.2) 13.3.0.
</details>
```

These lines are real reports on the other end-to-end fixtures in `tests/e2e/cases`. CI runs each of them on every push:

```
- `clamp_index` in `src/case.c`: the return value differs for `i = 8`: the old version returns `7`, the new one `8`.
- `add_clamped` in `src/case.c`: a fix. The old version fails `UndefinedBehaviorSanitizer: signed integer overflow: 2080374815 + 133971912 cannot be represented in type 'int' (old.c:3)` for `a = 2080374815`, `b = 133971912`; the new version returns `2147483647`.
- `get_or_default` in `src/case.c`: the new version fails `AddressSanitizer: SEGV in get_or_default (new.c:5)` for `i = 268435456`; the old version does not.
- `decode_tail` in `src/case.c`: the return value and where p stops differ for `pe = buffer start + 2`, `a = 255`: the old version returns `2024`, the new one `4294967295`.
- `print_blob` in `src/case.c`: the return value and the buffer behind buffer differ for `buffer_size = 7`, `o = 0x05000000000000000800002000000081`: the old version returns `0`, the new one `2`.
- `lookup_masked` in `src/case.c`: the return value differs for `k = 0` with the stand-ins' answers.
- `read_at` in `src/case.c`: crashes for `k = 0` with the stand-ins' answers: `UndefinedBehaviorSanitizer: index 4 out of bounds for type 'int [4]' (new.c:8)`.
- `manhattan` in `src/case.c`: unsupported type: parameter p: const struct point *.
```

The first line is an off-by-one (`i >= 8` became `i > 8`). The second is an overflow fix. The third is a bounds check the change removed. The fourth and fifth are shaped like two real fixes this project evaluates on: a UTF-8 decoder that stopped accepting the lead byte `0xFF` (from libuv), and a printer that stopped failing on an empty byte string (from msgpack-c). The fifth calls the real `snprintf` in its replay. The sixth and seventh hold only if the outside function can really give the answer the stand-in gave. The receipt holds the same facts for machines: the commits, the tool versions, the bounds, the limits, each counterexample's input bytes and a SHA-256 of each harness. Two runs on the same commits give the same bytes.

## Evaluation on real merged commits

A merged bug fix changes what its function does for some input, so on the fix's function the right answer is `changed`. A merged refactor keeps what its function does, so the right answer is `same`, and any finding is a false alarm. Fixes alone would only show that shipm finds bugs; a tool that said `changed` to everything would find them all. [Eval run 49236636989](https://github.com/trestoncuzzort/shipm/actions/runs/49236636989) ran `shipm eval` on both kinds, each checked on the project's own code and build flags:

| Fix | shipm | Input found | Seconds |
|---|---|---|---|
| [libuv #5414](https://github.com/libuv/libuv/pull/5414): reject truncated UTF-8 | `changed` | lead byte `0xF7` with two bytes left: old `32061`, new `-1` | 1 |
| [msgpack-c #1209](https://github.com/msgpack/msgpack-c/pull/1209): print an empty BIN object | `changed` | type BIN, size 0: old `0`, new `2` (replayed with glibc's `snprintf`) | 60 |
| [json-c #992](https://github.com/json-c/json-c/pull/992): compare numbers in JSON Patch tests | `unknown` | pointers to structures are not supported yet | 0 |

| Refactor | shipm | Seconds |
|---|---|---|
| [c-ares #583](https://github.com/c-ares/c-ares/pull/583): `~(allflags)` becomes `~allflags` | `same` | 1 |
| [zlib-ng #2072](https://github.com/zlib-ng/zlib-ng/pull/2072): CRC pre- and post-conditioning folded into one `return` | `same` | 212 |
| [libuv #4789](https://github.com/libuv/libuv/pull/4789): `sizeof tmp` becomes `sizeof(tmp)` in `inet_pton6` | `both_misbehave`: both overflow the harness's 8-byte buffer alike, so no difference | 65 |
| [c-ares #583](https://github.com/c-ares/c-ares/pull/583): two identity casts go from `ares__log2` | `unknown: time cap` | 601 |
| [zlib-ng #2149](https://github.com/zlib-ng/zlib-ng/pull/2149): a cast goes from `adler32_combine_` | `unknown: time cap` | 600 |

No false alarm on five refactors. Both time caps are on functions that multiply or divide 32- and 64-bit values, which a SAT-based checker is known to find hard to prove equal. The three fixes are pull requests by this repository's author, and shipm gained features after reading them, so they are a development set. The refactors are other people's commits, run once with no change to shipm after reading them. Eight cases are not a detection or false-alarm rate. [evals/README.md](evals/README.md) has the details and the case format.

## How it works

| Step | What happens | Status |
|---|---|---|
| 1. Changed functions | `git diff -U0 -M` gives the changed lines. tree-sitter-c maps them to function definitions. Edits that only touch whitespace or comments are skipped, because shipm compares token hashes. | done |
| 2. Build flags | Reads `compile_commands.json` and keeps only the flags that affect preprocessing. Each revision is preprocessed in its own git worktree with the same flags. glibc's `ctype.h` macros stay function calls, so CBMC uses its models of `isprint` and the like, and the replay uses the C library's own. Each file is preprocessed a second time with other values for `__LINE__`, `__DATE__`, `__TIME__`, `__TIMESTAMP__` and `__FILE__`: a function that depends on one of them, beyond handing it to a log call, is `unknown`. | done |
| 3. Two copies, one program | Every function and global the old unit defines is renamed with the `__shipm_old` suffix, and every function of the new unit with `__shipm_new`. The renaming works on source text, using the parse tree of the preprocessed unit. In the text the tools read, each generated name also carries a tag computed from the code under check, so the code cannot name what belongs to the check. After linking, shipm audits the program CBMC will read: a function under a name shipm did not give it, an assumption, inline assembly, or anything the compiler acts on and CBMC does not makes the function `unknown`. `__func__` keeps its original value, and the `static` functions and variables the harness needs are made linkable. | done |
| 4. Differential harness | Generated C, appended to the new unit. For CBMC, it calls both versions on inputs that can take any value and asserts that they did the same. For a replay, it calls one version on concrete inputs and reports what that version did. It reads the C idioms real parsers use: a cursor (`const char **p`) is compared by the buffer's contents and by where it stops, a pointer after it is the buffer's end, an integer named like a length stays within the buffer, and a structure passed by value is input bytes. | done |
| 5. Outside calls | Functions defined outside the unit become shared stand-ins. For its *k*-th call, the old and the new version get the same answer, and find the same written behind the pointers they hand over, so a difference can only come from the changed code. The calls themselves are compared in order, with their integer, floating-point and text (`const char *`) arguments. C library functions that CBMC models exactly (memory, strings, allocation) keep CBMC's models. | done |
| 6. Model checking | CBMC 6.11.0, refused at any other version, with flags fixed by a spike whose outputs are committed as test fixtures. CBMC runs with loops unwound 1, 2, 4 and 8 times, then at the full bound. A difference that replays at a small bound is reported at once. `same` needs the full bound. On msgpack-c's printer, the full bound runs out of memory, while one unwinding finds the bug in about a minute. A time cap stops CBMC and everything it started. The cap covers each function's whole comparison after preprocessing: the links, the model checking and the replays. Each counterexample becomes named input bytes, ready for replay. | done |
| 7. Replay | The old and the new version become two programs, each compiled from its own unit alone with gcc `-fsanitize=address,undefined`, and each runs on the counterexample's inputs inside bubblewrap. The linker drops the functions a program never reaches, so the rest of a real file may call code from other files. gcc also preprocesses both revisions, in the same sandbox: clang cannot compile gcc-preprocessed glibc headers, and CBMC cannot read clang-preprocessed ones. The sandbox has no network. A replayed program sees only its own binary and can write only to an in-memory `/tmp` that ends with it, so the new version cannot touch the old version's run or a file that a later step reads. The compiler and CBMC's tools get one work folder, the only place they can write. Everything else is read-only: the system's program folders, header folders the build names outside the repository, and the headers the build generated in your checkout (a build folder, or an untracked header such as `config.h` beside the sources). The checkout itself, its `.git`, its other untracked files, home folders and keys are not there to read. CBMC runs in the same sandbox. Every tool that reads the pull request's code has its memory capped: the preprocessor, goto-cc and CBMC at 4 GiB of address space, and each replay at 4 GiB of resident memory through the sanitizer's own limit. | done |
| 8. Verdict | CBMC only proposes inputs. Whichever check it says can fail, the old and the new program run on that input, and what the two do is the finding: a result differs, the change adds a crash or fixes one, or both crash. The old program then runs once more and must do the same, so code that reads the clock shows no difference. A difference that does not replay is never reported as `changed`. Each finding is replayed first against the real C library with no stand-ins, when the code links without them, so a difference that holds with the real `snprintf` is `changed`, not `conditional`. | done |
| 9. Report and receipt | `shipm check BASE..HEAD` runs steps 1 to 8 for each changed function. It writes a short Markdown report and a JSON receipt with sorted keys and no times or machine paths, so it is byte-identical across runs on the same commits. Thirteen fixture repositories, one or more per outcome, run end to end in CI. | done |
| 10. Evaluation | `shipm eval` runs the check on real merged C commits: fixes, each with a known changed input, and refactors, where any finding counts as a false alarm. CI runs it on demand and weekly. See [Evaluation](#evaluation-on-real-merged-commits). | done |

### A generated harness

This is real output from the generator (`tests/golden/harness_scalar.c`) for `int add(int a, unsigned b)`:

```c
void shipm_harness(void)
{
  int shipm_in_0;
  unsigned shipm_in_1;
  int shipm_out_old;
  int shipm_out_new;
  shipm_stubs_begin();
  shipm_side = 0;
  shipm_out_old = add__shipm_old(shipm_in_0, shipm_in_1);
  shipm_side = 1;
  shipm_out_new = add__shipm_new(shipm_in_0, shipm_in_1);
  __CPROVER_assert(shipm_out_old == shipm_out_new, "shipm.return");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
```

CBMC treats a local that nothing assigns as any value, so this covers every input. The new version's replay program holds this instead (`tests/golden/replay_scalar.c`), and the old version's program has the same with `add__shipm_old`:

```c
void shipm_harness(void)
{
  int shipm_in_0;
  shipm_read_input("shipm_in_0", &shipm_in_0, sizeof shipm_in_0);
  unsigned shipm_in_1;
  shipm_read_input("shipm_in_1", &shipm_in_1, sizeof shipm_in_1);
  shipm_stubs_begin();
  int shipm_out = add__shipm_new(shipm_in_0, shipm_in_1);
  shipm_report_value("return", &shipm_out, sizeof shipm_out);
}
```

It reads each input by name from the command line (`shipm_in_0=05000000`) and prints every result as a line of JSON, which shipm compares with the other program's. A counterexample therefore becomes a replay with no translation step in between.

The test suite runs this end to end on Linux. Take a function that updates a global and change one expression in it, from `(a & 7)` to `(a & 7) + 1`. CBMC then fails exactly `shipm.global.counter` and `shipm.return`, and it proves the other checks.

## Design decisions

- **The whole translation unit goes in each copy.** A callee in the same file runs as real code. If the pull request also changed that callee, the old copy calls the old callee and the new copy calls the new one.
- **Renaming works on source text, not on CBMC's goto programs.** The harness then compiles with ordinary C compilers, so CBMC and the sanitizer replay build the very same text.
- **Equality rules favour precision.** Memory is compared by contents, never by address. Floating-point values compare bit for bit, except that any NaN equals any NaN. Read-only globals keep their own initializers in each copy and are not compared.
- **The toolchain is pinned.** CBMC is installed from its release package and checked against a SHA-256 hash. The CBMC flags are fixed by a spike whose JSON outputs are committed as test fixtures, so the parser is tested against real tool output.
- **Untrusted code runs without network.** The command-line tool runs pull-request code only inside bubblewrap. The sandbox does not see the rest of the machine. The tools get one work folder to write in, and a replayed program gets none. Everything else is read-only: the system's program folders, header folders outside the repository, and the headers the build generated. The planned GitHub Action uses GitHub's two-workflow pattern, so code from a fork never runs near a write token or a secret.

## Current limits

These limits are stated here so that they are never hidden in a result. A function outside them gets `unknown: unsupported type ...`; shipm never guesses. Every receipt also lists the limits of what its `same` covers, in full.

- A change outside every function (a macro, a global variable, a type) is not yet traced to the functions that use it.

- Parameters and return values can be integers, enums, `bool`, `float` and `double`, or pointers to those types. Parameters can also be pointers to such pointers (cursors) and structures or unions passed by value. Typedefs are resolved, so `u8` and `uint32_t` work too.
- A pointer parameter points to a buffer of 8 elements and is never NULL. A plain `char *` buffer ends with a zero byte, unless an end pointer bounds it. A cursor starts at the front of its own buffer.
- An integer parameter named like a length (`n`, or a name ending in `len`, `length`, `size`, `count`, `cap`, `capacity`, `bytes` or `sz`) is at most 8 when the function has a buffer, and at least 0 when its type is signed. A change in how a negative length is handled is not seen.
- A structure passed by value holds arbitrary bytes, pointers inside it included, and a counterexample shows it as those bytes.
- Supported globals are integer and floating-point variables and arrays of them.
- An outside function may write what its pointer arguments lead to, global variables and `errno`. A function is `same` only if that makes no difference: both versions get the same new content at each call. If it does make one, as when a check of what `stat` filled in changes, the function is `unknown`, because a replay cannot show it. It is also `unknown` when outside code could write something shipm does not follow, such as what a pointer inside a structure leads to. Nothing is taken to be written behind a `const`, or in a buffer the function never hands over.
- The arguments of an outside call are compared: its integer and floating-point arguments, and the first 16 characters of a `const char *`; so is what a call hands over after `...`, as `printf("%d", x)` does. Other pointers and structures are not. A function that hands one over after `...`, or a `va_list`, is never `same`: it is `unknown` when no difference is found.
- A version's run ends at `exit`, `_exit`, `quick_exit`, `abort`, `__builtin_trap`, `__builtin_unreachable`, a failed `assert`, or a call to an outside function it declares not to return (`_Noreturn` or `__attribute__((noreturn))`, such as `die()`). If only one version ends that way on an input the other returns from, that is a finding: a new crash, or a fix. Inputs on which both versions end that way count as the same, whatever each did before it ended; when their ending calls are not the same ones, the function is `unknown`.
- A version that still runs after 10 seconds of replay, on an input where the other one ended, is reported as "still running after 10 s". That is what was measured: a slow machine can make a slow function look like one that never ends.
- A function that reaches a `cleanup` attribute is `unknown` when no difference is found, because CBMC does not run the cleanup.
- Not yet supported: pointers to structures, returned structures, function pointers, `long double`, functions that return a pointer, and concurrency.
- Every `same` holds within its bounds: loops unwound 17 times, 8 elements per buffer, and 8 calls per outside function.

## Status and roadmap

shipm is at milestone 1 of 9. The GitHub Action is next.

1. **Command line for C** (this one): `shipm check BASE..HEAD` on a local repository with `compile_commands.json`, evaluated on real merged fixes and refactors.
2. **GitHub Action for fork pull requests:** a digest-pinned container with no network after the build. It comes with a public suite of attacks that runs in shipm's own CI: prompt-injection text and hostile build scripts. Then a larger equivalence set, grown from the five refactors milestone 1 started with, to measure false alarms on commits that claim to change nothing.
3. **A small local model on the CI machine** that drafts preconditions and stand-ins where the deterministic path cannot. Every draft is checked, and every assumption it adds is printed in the report. The model never decides a verdict.
4. **shipm-bench:** coding agents fix real bugs, and shipm grades each fix by comparing it with the merged human fix.
5. **Embedded C:** Zephyr (`native_sim`), Betaflight and INAV.
6. **Rust with Kani** (old against new for `unsafe` code), and an MCP server, so a coding agent can check its own patch before it opens a pull request.
7. **C++ (the subset CBMC handles), PX4 and ArduPilot**, through their SITL builds.
8. **QLoRA:** tune the small model on replay-checked preconditions, and publish the result either way.
9. **Real users:** receipts on the author's own outgoing pull requests, then offers to maintainers.

## Building and testing

```sh
cargo build
cargo test --all
```

The unit tests run on any OS. On Linux, the suite also compiles the generated harnesses with `cc` and `goto-cc` and runs CBMC and the replay binary, so it needs those tools installed. On Ubuntu 24.04, `tools/install-linux-deps.sh` installs CBMC 6.11.0 (with its SHA-256 checked), gcc and bubblewrap. CI runs the whole suite on every push, including `shipm check` end to end on the fixture repositories.

## Related work

Comparing two versions of a program is an old research idea. shipm builds on it: regression verification (Godlin and Strichman), SymDiff (Lahiri et al.), under-constrained symbolic execution of patches in UC-KLEE (Ramos and Engler), and shadow symbolic execution (Palikareva, Kuchta and Cadar). shipm's contribution is to make the idea practical: a tool a maintainer runs on an ordinary pull request with the project's own build flags, which replays every difference before reporting it and leaves a receipt that anyone can check.

## License

[Apache-2.0](LICENSE)
