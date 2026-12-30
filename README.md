# shipm

**Shows what a pull request changes in a C program's behaviour.** For every C function a pull request changes, shipm compares the old and the new version on the same inputs. A bounded model checker ([CBMC](https://github.com/diffblue/cbmc)) looks for an input where they differ. shipm then compiles both versions and runs them on that input. Only a difference that shows up in that run is reported as a change.

This is a real report, for a change from `i >= 8` to `i > 8`:

```markdown
**shipm** `a3e0fa9bbb8c..078b31884668`: 1 changed.

### Changed

- `clamp_index` in `src/case.c`: the return value differs for `i = 8`: the old version returns `7`, the new one `8`.
```

**What it claims.** `changed` and `new_crash` come with an input, and both versions were run on it. `same` means that the model checker found no difference within the bounds printed in the report (loops unwound 17 times, 8 elements behind each pointer, 8 answers from each outside function), and that both versions then ran as real programs on inputs that go through the code and did not differ. No AI model decides any outcome.

**What it does not claim.** `same` is not a proof for all inputs. An author who writes code to fool the check can still get one: the ways that are known to work are listed under [Limits](#limits). A function that takes a pointer to a structure is `unknown` today, and most functions in the C projects tried so far do.

**Status: milestone 2 of 9.** Milestone 1, the `shipm check` command for C, is done. Milestone 2 is the GitHub Action for pull requests from forks, with the check hardened against code written to fool or stop it. It is built and in this repository, and it is not released: reviews that set out to break the check still find ways to a wrong `same`. Each one is closed with a test as it is fixed: more than 400 such pull requests run as tests on every push, and the ways still open are listed under [Limits](#limits). Until v0.2.0 is out, the command line and the MCP server work from this repository; the Action downloads a released program, so it works from the release on. [Status and roadmap](#status-and-roadmap) has all nine milestones, and [docs/design.md](docs/design.md) says why this is worth building and what exists already.

## Try it

On Ubuntu 24.04, or WSL with Ubuntu 24.04, with [Rust](https://rustup.rs) installed:

```sh
git clone https://github.com/trestoncuzzort/shipm && cd shipm
bash tools/install-linux-deps.sh   # CBMC 6.11.0 (SHA-256 checked), gcc, bubblewrap; uses sudo
cargo install --path .
```

[`examples/ringbuf`](examples/ringbuf/README.md) is a small C library to try it on. This commit makes two edits: one keeps the behaviour, the other loses a byte of the queue's room.

```sh
git switch -c try-shipm
sed -i -e 's/if (n > len)/if (n >= len)/' \
       -e 's/if (ringbuf_space() == 0)/if (ringbuf_space() <= 1)/' examples/ringbuf/src/ringbuf.c
git commit -am "try shipm"
shipm check main..HEAD --cflags "-std=c11 -Iexamples/ringbuf/include"
```

It takes less than a minute and prints this (your hashes will differ):

```
examples/ringbuf/src/ringbuf.c: ringbuf_put: changed
examples/ringbuf/src/ringbuf.c: ringbuf_read: same
examples/ringbuf/src/ringbuf.c: ringbuf_write: changed (uses ringbuf_put, which changed)
**shipm** `0904542ad072..a966b0b156f0`: 2 changed, 1 same.
```

`out/report.md` says what changed:

```markdown
- `ringbuf_put` in `examples/ringbuf/src/ringbuf.c`: the return value and the global `head` differ for `byte = 99`: the old version returns `1`, the new one `0`; `head` ends as `3633815567` in the old version, `3633815566` in the new one.
```

The line goes on with the state of the queue that shipm started from. Nobody edited `ringbuf_write`, but it calls `ringbuf_put`, so shipm compared it too and found an input for which it writes one byte less.

If the install script says that bubblewrap cannot create a sandbox, AppArmor forbids unprivileged user namespaces on that machine (`kernel.apparmor_restrict_unprivileged_userns`). shipm runs code from a pull request only inside the sandbox, so it stops with exit code 2 there.

## Use it

### Command line

```sh
shipm check main..my-branch --compile-commands build/compile_commands.json
```

A project without a `compile_commands.json` passes its flags with `--cflags`. shipm writes `out/report.md`, `out/receipt.json` and the generated harnesses in `out/harness/`. The receipt holds the same facts for machines: commits, tool versions, bounds, limits, the bytes of each input and what each version did with it. shipm writes through no symbolic link, because a pull request can commit one at `out/report.md`.

| Exit code | Meaning |
|---|---|
| 0 | The check finished, whatever it found. |
| 2 | No result: a tool is missing, the sandbox cannot start, the input is bad, git did not finish within the run cap, or a link is in the way of the results. A `receipt.json` in the folder is then from something else. |
| 3 | Only with `--fail-on-change`: a function changed or newly crashes. `unknown` does not count. |

`--run-cap` bounds the whole check, at 600 seconds unless you set it. A function not started by then is `unknown: run cap`. A check that has still not ended 60 seconds later is stopped: the report's first line says so, and every changed `.c` file is listed as not checked. It still ends with exit code 0, or with 3 under `--fail-on-change` when a change was found before the stop. So a check that stops early can let a change through that it never reached.

`shipm check --help` lists the bounds and the time caps.

### GitHub Action

The Action is not released yet: `COMMIT` below stands for the commit of the v0.2.0 release. It is two workflows in three files, because code from a stranger must not run beside a token that can write:

1. **The check** (`shipm.yml`, which calls `shipm-check.yml`) runs on `pull_request` with a read-only token and no secrets. It uploads the receipt.
2. **The comment** (`shipm-comment.yml`) runs with a token that can comment. It never checks out, builds or runs anything from the pull request. It reads the receipt as data that may be forged, writes the report again from it, and keeps one comment up to date. When the pull request gets a new commit or another target branch, it takes the old result back, even if no new check starts.

All three files are needed. For a pull request from a fork, GitHub does not say which one a run was for, unless the run calls a workflow file of its own repository. Without that call the comment says that there is no result.

```yaml
# .github/workflows/shipm.yml
name: shipm

on:
  pull_request:
    # `edited` too: it is the one for a changed target branch, which the
    # result is about as well.
    types: [opened, synchronize, reopened, edited]

permissions:
  contents: read

concurrency:
  group: shipm-${{ github.event.pull_request.number }}
  cancel-in-progress: true

jobs:
  shipm:
    # By its path alone, with no branch or commit: only then does GitHub say
    # which pull request the run was for.
    uses: ./.github/workflows/shipm-check.yml
```

```yaml
# .github/workflows/shipm-check.yml
name: shipm check

on:
  workflow_call:

permissions:
  contents: read

jobs:
  check:
    runs-on: ubuntu-24.04
    timeout-minutes: 30
    steps:
      # The same release as in shipm-comment.yml, which refuses a receipt from another.
      - uses: trestoncuzzort/shipm@COMMIT # v0.2.0
        with:
          configure: cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
          compile-commands: build/compile_commands.json
```

```yaml
# .github/workflows/shipm-comment.yml
name: shipm comment

on:
  workflow_run: # zizmor: ignore[dangerous-triggers] no code or text of the pull request is run here
    workflows: [shipm]
    types: [completed]
  # A commit message ([skip ci]) or a conflict can keep shipm.yml from
  # starting, but not this one: without it the result for the commit or the
  # target branch before would stay.
  pull_request_target: # zizmor: ignore[dangerous-triggers] nothing is checked out or run, and only fixed words are posted
    types: [synchronize, edited, reopened]

permissions: {}

jobs:
  comment:
    if: github.event_name == 'pull_request_target' || github.event.workflow_run.event == 'pull_request'
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    permissions:
      actions: read # ask which pull request the run was for, and download the receipt
      contents: read # look up the commits it compares, and their workflows
      pull-requests: write # comment
    steps:
      # The same release as in shipm-check.yml: a receipt from another is refused.
      - uses: trestoncuzzort/shipm/comment@COMMIT # v0.2.0
        with:
          workflow: .github/workflows/shipm.yml
```

Put the project's own command in `configure`, and use the same commit in `shipm-check.yml` and `shipm-comment.yml`: the comment refuses a receipt from another version of shipm. A project without a `compile_commands.json` gives `cflags` in place of `compile-commands`.

- **What it compares.** The target branch as it is, and the pull request merged into it. A result holds for the target branch as it was when the check ran, and the comment names that commit. When the target moves on, the result stays as it is.
- **What `configure` runs on.** The target branch, so the project's own code, and never the pull request's.
- **When there is no comment.** GitHub starts no check for a pull request that conflicts with its target branch, or whose last commit message says `[skip ci]`. If a merge must wait for shipm, make `shipm / check` a required status check. The Action does not run in a merge queue (`merge_group`) yet.
- **After you add or change a workflow.** A check counts only when it ran from the files under `.github/workflows` and `.github/actions` that the target branch has now. If one of them changed since, the comment says so, and a push to the pull request (or GitHub's "Update branch" button) starts a check that counts. Running the old check again does not help, and an edit of the title may not. A result that is already there stays until the check runs again. If that check started from the old files, the comment takes the result back.
- **Not tested live.** A pull request from a fork needs a second GitHub account to test, and that was not done.

### Coding agents (MCP)

`shipm mcp` is a Model Context Protocol server. It lets a coding agent run the same check on its own commits before it opens a pull request. It has one tool, `check`, which returns the report.

Claude Code, in the project's folder:

```sh
claude mcp add shipm -- shipm mcp
```

Cursor, in `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "shipm": { "type": "stdio", "command": "shipm", "args": ["mcp"] }
  }
}
```

`shipm`, CBMC, gcc and bubblewrap must be on the `PATH` the client starts with.

## What each outcome means

| Outcome | Meaning |
|---|---|
| `same` | The model checker found no difference within the printed bounds, and the two real programs showed none on the inputs it gave them, whose number the report names. If it reached a bound, the report marks the function `bounded`: what lies past the bound was not explored. Changed lines that no input got through within the bounds are named. |
| `changed` | Both versions ran on the input shown and did different things. This includes a fix: the old version goes wrong there and the new one does not. |
| `new_crash` | On the input shown, the new version goes wrong and the old one does not: it fails a memory-safety or undefined-behaviour check, ends the program (`exit`, `abort`, a failed `assert`), or is still running after 10 seconds. |
| `conditional` | They differ only if code outside the file can answer the way shipm's stand-in for it did. When the difference found first is of this kind, shipm looks once more for one that needs no such answer. |
| `both_misbehave` | Both versions fail a check on the input shown. The report names each version's failure when they are not the same one; what the versions do after it is not compared. shipm then searches the inputs on which the old version fails none, and the report says what came of it: no other difference, or a search that ran out of time or settled nothing. |
| `unknown` | Not decided, with the reason. It is not a pass. |

These lines are from real reports, the fifth one under `same`, on the [end-to-end cases](tests/e2e/cases), which CI runs on every push:

```
- `add_clamped` in `src/case.c`: a fix. The old version fails `UndefinedBehaviorSanitizer: signed integer overflow: 2080374815 + 133971912 cannot be represented in type 'int' (src/case.c:3)` for `a = 2080374815`, `b = 133971912`; the new version returns `2147483647`.
- `get_or_default` in `src/case.c`: the new version fails `AddressSanitizer: SEGV in get_or_default (src/case.c:5)` for `i = 268435456`; the old version returns `-1`.
- `lookup_masked` in `src/case.c`: the return value differs for `k = 0` with the stand-ins' answers: the old version returns `15`, the new one `16`.
- `clamp_percent` in `src/case.c`: the calls to outside code differ for `v = 101` with the stand-ins' answers: call 1 is `log_error(3, "value too large")` in the old version, `log_error(3, "value too big")` in the new one.
- `first_or_zero` in `src/case.c`: the bounds never reach code on line 5, so what it does was not compared.
- `manhattan` in `src/case.c`: unsupported type: parameter `p`: `const struct point *`.
```

## How it works

Nobody writes a specification for a pull request, but every pull request comes with one: the code it replaces.

1. gcc preprocesses each changed `.c` file at both commits, with the project's own header, macro and language flags. A function is compared when its code differs there, or when something it reaches in that file and its headers does: a macro, a type, a constant, a function it calls.
2. gcc does so again with the build's other flags (`-O2`, `-march=`) and with other values for `__LINE__` and the like. A function that comes out different is `unknown`.
3. Both versions go into one program. Its [harness](tests/golden/harness_scalar.c) calls each with the same inputs and compares the return value, the memory behind pointer parameters, the global variables, `errno`, and the calls to code outside the file: their numbers, the start of their texts, those after `...` included, and what the global variables hold at that moment. That code is replaced by stand-ins that give both versions the same answers. An audit of that program makes the function `unknown` when it finds code that touches the harness, that writes what nothing compares, or that gcc and CBMC are known to read differently.
4. CBMC looks for inputs on which the versions differ or one of them fails a safety check. It only proposes. When it finds none, it looks once more with stand-ins that also write: into what a call is handed, the global variables and `errno`, the same for both versions. A difference that needs such a write is `unknown`. When it still finds none, it is asked once more which changed lines some input gets through. gcc and CBMC are then asked for the size, the sign and the layout of every type the function uses, and the function is `same` only when both give the same answers.
5. Each version is compiled as a program of its own, with AddressSanitizer and UndefinedBehaviorSanitizer, and runs on the proposed input. What the two programs do is the outcome.

The preprocessor, the compiler, CBMC and the programs all run in a bubblewrap sandbox without network, behind a system call filter, and together they hold 5 GB of memory at most. [docs/design.md](docs/design.md) has the details and the reasons.

### What stands behind a `same`

A `same` is also tried on the real programs, because the model checker can read code otherwise than gcc does.

- **The inputs.** At most 64 that the model checker gives: one that reaches the comparison, one for each changed line, for places in either version's code and for several kinds of value, as far as an input gets there. The report and the receipt (`real_runs`) say how many ran.
- **Two builds.** Both versions run without optimization under the sanitizers, and once more built with the project's own flags and no sanitizer.
- **A difference** that shows again with other bytes in unset memory and at other addresses replaces the `same`. One that only the project's own flags show leaves the function `unknown`.
- **No confirmation, no `same`.** The function is `unknown` when no input ran to the end in both versions, when what a program does changes from run to run, when not all inputs got to run, when only one version's run was cut short on an input (it ended its own process, ran out of memory, or failed before the function was called), and when the file has a constructor that takes parameters, which would be handed the replay's inputs.

It is a sample and no proof. A misreading goes unseen when it shows only on a value that no branch asks for, only after a write by outside code, only in how the function is inlined, linked, started or called, only in a result that is not compared, or only as an access that is not aligned.

## Evaluation

`shipm eval` runs the check on code whose right answer is known: merged fixes, where the right answer is a difference, and changes that keep the behaviour, where any finding is a false alarm.

<!-- results -->
<!-- Written by `shipm eval readme` from results.json. Do not edit. -->

**Of 5 changes that keep what a function does, shipm judged 2 the same, found both versions failing alike in 1 and raised 0 false alarms.**

From [eval run 49236636989](https://github.com/trestoncuzzort/shipm/actions/runs/49236636989) at commit [`51d7500`](https://github.com/trestoncuzzort/shipm/commit/51d750030c8821a602e7430cd8e6bab1666a1f5f), 8 cases in 1 job, with a time cap of 600 seconds per function. Each case was checked once. "Same" holds within the bounds: loops unwound up to 17 times, 8 elements behind each pointer parameter, 8 answers per outside function. Tools: shipm 0.1.0, CBMC 6.11.0, `gcc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0`.

| Set | Right answer | Cases | Not run | Right | Old crash shown | False alarms | Missed: `unknown` | Missed: no difference reported | Missed: other |
|---|---|---|---|---|---|---|---|---|---|
| `fixes-dev` | a difference | 3 | 0 | 2 | - | - | 1 | 0 | 0 |
| `refactors` | no difference | 5 | 0 | 3 | - | 0 | 2 | - | 0 |

Reasons for `unknown`, over all sets: `time cap` 2, `unsupported type` 1.

Every case, with shipm's answer: [evals/results.md](evals/results.md).
<!-- /results -->

These eight cases are three fixes shipm was developed on (in libuv, msgpack-c and json-c) and five refactors by other people (in c-ares, zlib-ng and libuv), too few for a rate. The run over every set is published with the release. It adds three held-out sets, [chosen by rule](evals/README.md) before shipm ran on them: merged fixes, commits that claim no functional change, and the C pairs of EqBench.

**What "held out" means here.** A defect that these sets show is fixed before the published run only when it made shipm answer `same` where there is a difference, or let a change pass unseen. Their first trial runs showed such defects (`errno` was not compared, for one), and those are fixed. Every other defect stays in v0.2.0 and is fixed afterwards, with the numbers before and after. The known ones are [below](#limits). One rehearsal run of the three sets, at commit `6090bc2`, was read before the published run. shipm was not changed because of it; what changed after that commit came from reviews of the code.

## Limits

**What the check does not look at.** These follow from the design, and every report lists them in full:

- Only the `.c` files a pull request touches are read. What a changed header does in the other files is not checked; the header is named in the report.
- The code is read as gcc 13 reads it for x86-64 Linux. When the build uses another compiler, "no difference" becomes `unknown`.
- A changed build file or `.gitattributes` is named, but both versions are read with the flags the check was given. Any other changed file is counted and not read, even when C code includes it.
- Global variables start from any value, so an input can start from a state the program never reaches. The report says which values shipm chose. A change to a variable's first value alone is `unknown`.
- Each pointer parameter has its own buffer of 8 elements and is never NULL. A parameter that is named like a length in both versions (`n`, `len`, `buf_size`) is tried from 0 to 8, and never as negative.
- Stand-ins for outside code return any value, the same to both versions. That outside code writes behind a `const`, or into memory that no call was handed, is not considered. What a pointer given to outside code leads to is compared: a text up to its zero byte, anything else by what it points into, how far, and the bytes there, of which a replay shows 128 at most; a pointer among those bytes is followed once. Of a text that `snprintf` and the like wrote, only which call wrote it and where the argument starts are compared.
- One call is compared, not a series. A function that may change a `static` local variable is `unknown`.
- When both versions end the program (`exit`, `abort`, `die()`), the way it ends, the exit status, the calls before it and the global variables are compared. What buffers hold then is not, and neither is a text handed to `die()`.
- What another thread or a signal handler sees while the function runs is not looked at.
- The search stops at the first bound with a finding, so a loop that runs one step too far can show as `changed` and not as `new_crash`.
- Two runs on the same commits write the same receipt, byte for byte, unless one comes near a time cap.

[SECURITY.md](SECURITY.md) says what shipm defends and assumes, which attacks were tried, and how to report a hole privately.

**What gives a wrong `same` today.** shipm answers `same` for a change that rests on one of these:

- something past the bounds that no text, no function's name and no comparison with a written-out number shows: `len > LIMIT` where the constant of an `enum` changes, or `!(x ^ 1515870810)` in front of a loop of 100 rounds;
- what a function does with a null pointer or a negative length, when both versions test for one: `return -1` that becomes `return 0` there. The report names the line;
- two pointers to the same place;
- a part of a line that no tried input reaches, such as one side of an `||`, or a check that was removed. At best the report names a line;
- what only the optimizer acts on, such as an `int` written through a `float *`, or whether two arrays lie side by side, when it shows on none of the inputs that the real programs run on, or only with another of the flag sets a file is built with;
- a tracked file that the build changes where the check does not see it. A `.c` file that the pull request changes is read as committed. So is a header that the build removes after git was told not to look at it (`--assume-unchanged`, `--skip-worktree`). And a header that the build makes from a file the pull request changes, one not named like a build file or a template of that header (`tools/gen.sh`), is read as your checkout has it;
- two committed headers that hold the same, of which `#import` skips one;
- a file that the check finds where the build does not, or the other way round. Seven such ways are known, among them a header beside the checkout or behind a link in a header folder, a project's own `ctype.h`, a committed precompiled header, and a copy of a header that keeps its time stamp;
- a variable that has the name of a constant of a 64-bit enumeration;
- the order of writes that another thread can see.

Each way that was found and closed is a test: [`tests/attacks`](tests/attacks) holds one folder for each pull request that was written to fool or stop the check, beside more than a hundred honest ones that must keep their answer, and the `tests/attacks_*.rs` files hold those that need more than two files.

**What an honest project pays.** Some rules that keep a wrong `same` out also cost right ones. When shipm finds no difference, these are `unknown` even though nothing is wrong:

- a function that keeps a count or a "told you once" flag in a `static` variable;
- a function that reaches a `volatile` or an atomic variable, or an `asm` statement that clobbers memory;
- a function that other files see differently though no code in it changed, or that uses something they do: a type, visibility, thread storage, a label, `restrict`, `may_alias`, or `static` where another file that git tracks names it. A changed layout of a structure behind a pointer counts. Of 342 functions in 666 commits of libuv and c-ares, 15 more lost their answer to this, nine of them for such a structure;
- a function that uses `_Generic`, `__builtin_constant_p` on something that is no constant, a `?:` inside `typeof` or `sizeof` that decides the type, `[0 ... 7] = x` in an initializer, or `'\e'`;
- a function that uses a vector, or computes with a bit-field wider than an `int`. None of 415 functions in libuv and c-ares lost its answer to the comparison of types;
- a function whose result could depend on an order C leaves open, such as `size += count(&b)` where `count` is in another file and could change `size`. In 14 files of four C projects this was 15 of 534 functions;
- a function that hands outside code a structure, a pointer to a pointer, as `strtol(s, &end, 10)` does, or more than 1,024 bytes to fill;
- a function that calls something like `die("bad %d", x)`, or hands `printf` a pointer;
- a function whose change is about what no input shows: only one version tests a pointer for NULL or a length for being negative, or the versions hold different texts of 8 characters or more, hand on different functions, or compare with different numbers past the bounds. Moving such a test into a helper counts too. Code like this that the change leaves alone costs nothing.

These are `unknown` in any case:

- every function of a file built with `-fwrapv`, `-fno-strict-overflow` or another flag that changes what code means; the Linux kernel's style of C needs them;
- a function that uses `long double`, a 16-bit float or a complex number;
- a function that uses a pointer as a number, to test its alignment or to hash it;
- a function that runs before or after `main` (`constructor`, `destructor`);
- a function in a file with a constructor that takes parameters;
- a function for which no run of the two real programs confirms the answer: both fail on every input, the project's own flags give programs that differ or cannot be built, or only one version's run is cut short on an input, as when only the new one asks for more memory than a replay may have;
- code that includes a generated file whose name does not end like a header's (`table.txt`, a generated `.c`), or a generated header in a folder git tracks nothing in, when the build names only a folder above it (`-I.` for `gen/version.h`): add `-Igen`;
- a build that reads its headers through a symbolic link the project commits (`-Iinc`, where `inc` leads to `src`): name the real folder instead;
- code that includes a committed file where your checkout has another that git does not track, because the build writes over it or another branch left it there;
- code that includes a tracked file that is changed in your checkout, by the build or by you. The exception is a header that both versions and your checkout's commit hold alike, that lies beside the compared file or where the build looks for headers, when the pull request changes no build file and no template of it: then the changed one is read for both versions;
- a build that reads a header through a link out of the checkout, other than into `/usr`.

The rules cost time as well: about 20 % more where a function writes a global variable, 0.1 to 0.6 seconds of processor time to compare the types of one function, and 4 to 8 % for keeping a check's tools within 5 GB. Comparing what outside calls are handed took 10 to 69 % more processor time on three functions of libuv. The real runs behind a `same` cost the most: on 15 small functions they took the processor time of a check from 19 to 44 seconds.

**What else gives `unknown`, or less than it should.** These are known defects and missing parts:

- Pointers to structures, returned structures, returned pointers, function pointers and concurrency are not supported.
- A change to code that reads a `_Bool` through a pointer can read as `unknown: not reproduced`: the model checker fills the buffer with bytes that are no `_Bool`, and the replay stores each one that is true as 1. A structure passed by value that holds a `_Bool` is `unknown`, with a reason that names pointers.
- A change that shows only on an input where both versions fail a check, such as a shift that is too wide, is `both_misbehave`. The report says only that what the versions do after the failure is not compared. This holds also where the two programs, built with the project's flags, would differ there, as after a signed overflow that wraps around.
- A function that has outside code fill in a local variable it did not set first (`struct stat st; stat(path, &st);`, a buffer for `read`) is `unknown: not reproduced`, or `conditional` after a real change. shipm looks first with stand-ins that write nothing, and there the variable holds anything. With `struct stat st = {0};` it gets its answer.
- A function that calls `memchr`, `strstr` or `strnlen` is `unknown`: CBMC has no body for them. So is one with its parameters declared in the old style, `int f(x) int x;`.
- Two calls to functions of the math library in another order (`sin(a)` and `cos(b)`) read as `conditional`. The replay is not linked with that library (`-lm`), so a real difference in such code is at best `conditional` too.
- CBMC has no body for `strtoul`, `strtoll` and `strtoull`, with the same effect.
- An `extern inline` function is `unknown` when it is the one compared. As a helper it is fine.
- `__attribute__((...))` between a function's return type and its name can be taken for the name, and what uses that function is then `unknown`.
- A type spelled another way (`struct S` to a typedef of it) counts as a changed signature, and a structure whose tag differs between the versions gives CBMC's raw error as the reason.
- A `main` that may end without a `return` is `unknown`.
- A type inside a function that has the name of a function outside is taken for that function handed on, and finding no difference is `unknown`.
- A function with long loops or heavy arithmetic can reach the time cap (120 seconds unless `--time-cap` sets another), and CBMC sometimes ends with an error of its own. Both are `unknown`, with that reason.
- shipm's own memory has no cap, only that of its tools. It reads no source file over 32 MB, and one near that size makes it hold about 2 GB.

## Status and roadmap

shipm is at **milestone 2 of 9**.

| | Milestone | State |
|---|---|---|
| 1 | **Command line for C.** `shipm check BASE..HEAD` on a repository with its own build flags, evaluated on merged fixes and refactors. | done |
| 2 | **GitHub Action for pull requests from forks.** Two workflows, so a stranger's code never runs beside a token that can write; a released program pinned by its hash; the check hardened against code written to fool or stop it, with those pull requests as a public test suite; a larger evaluation. | built, not released: it ends with v0.2.0 |
| 3 | **A small local model on the runner.** It drafts preconditions and stand-ins where the fixed rules cannot. Every draft is checked and printed, and the model never decides an outcome. | not started |
| 4 | **shipm-bench.** Coding agents fix real bugs, and shipm grades each fix against the merged human fix. | not started |
| 5 | **Embedded C.** Zephyr (`native_sim`), Betaflight and INAV. | not started |
| 6 | **Rust with Kani,** old against new for `unsafe` code, and an MCP server. | the MCP server is done, ahead of its turn ([`shipm mcp`](#coding-agents-mcp)); Rust is not started |
| 7 | **C++,** the subset CBMC handles, with PX4 and ArduPilot through their SITL builds. | not started |
| 8 | **QLoRA.** Tune the small model on preconditions that a replay checked, and publish the result either way. | not started |
| 9 | **Real users.** Receipts on the author's own outgoing pull requests, then offers to maintainers. | not started |

**What is left of milestone 2:**

1. Close the known ways to a wrong `same` that are left, [listed above](#limits), each with its test.
2. Run the evaluation over every set and publish the numbers here, with a written look at each false alarm.
3. Release v0.2.0: the program and its hash, the Action's workflow files at work on this repository, and pull requests that show the comment.

**After the release, before milestone 3:**

1. Pointers to structures. Most `unknown` answers on real projects have this reason.
2. The defects above, each with the evaluation's numbers before and after.
3. `-fwrapv`, applied to the model and to the replay.

[docs/design.md](docs/design.md#milestones) has the longer plan, and [CHANGELOG.md](CHANGELOG.md) lists what changed since milestone 1.

## Building and testing

```sh
cargo build
cargo test --all --no-fail-fast
```

The tests need Linux with the tools from `tools/install-linux-deps.sh`. Without them they fail; they do not skip.

## Related work

Comparing two versions of a program is an old research idea: regression verification (Godlin and Strichman), SymDiff (Lahiri et al.), patch checking with UC-KLEE (Ramos and Engler), and shadow symbolic execution (Palikareva, Kuchta and Cadar). shipm applies it to an ordinary pull request with the project's own build flags, and runs each difference before it reports it.

## License

[Apache-2.0](LICENSE)
