# shipm design

This is the design behind shipm: the problem it answers, how it works, and how it is evaluated. It was written before the code. Where milestone 1 (the command line for C) differs from it, an **As built** note says how and why.

## The problem

Open-source maintainers get more pull requests than they can read closely, and an estimated quarter of new ones are AI-written slop ([Linux Foundation, via Help Net Security](https://helpnetsecurity.com/2026/10/26/linux-foundation-open-source-ai-slop)). The tools that help them detect AI use, check policy or give a risk score. None shows **what a pull request actually changes in the program's behaviour**.

Systems that compare an old and a new version of a program exist in research: UC-KLEE, shadow symbolic execution, [Testora](https://arxiv.org/abs/2503.18597), [ChangeGuard](https://arxiv.org/abs/2410.16092), and [Partial Contracts Suffice](https://arxiv.org/abs/2607.10291) (July 2026). None is a tool that a C or Rust maintainer can install. The one pull-request action found that runs a model checker on C ([AProver](https://github.com/agentic-prover/aprover)'s `bmc-agent-pr`) checks only the new version. It also needs an API key, so it cannot run on pull requests from forks.

## The gap, area by area

| Area | The gap, with evidence | What in shipm fills it |
|---|---|---|
| **A shipped tool** | No installable tool shows C or Rust maintainers what a pull request changes in behaviour. The comparison systems above are research prototypes, and the Python ones do not cover C. | The product itself: a command line, then a GitHub Action and an MCP server. |
| **Evals** | Agent patches are graded by tests, and tests overstate success: 7.8 percent of SWE-bench patches counted correct fail the developer's own tests ([study](https://arxiv.org/abs/2503.15223)), and about one in five "solved" patches from top agents are semantically wrong ([SWE-ABS, 2026](https://arxiv.org/abs/2603.00520)). No benchmark grades agent fixes against the real fix by proof, and none uses real C firmware bugs ([EmbedGym](https://arxiv.org/abs/2611.21845) uses synthetic microcontroller tasks). | **shipm-bench:** real merged fixes, C first, then PX4 and ArduPilot. An agent's fix is graded by comparing it with the merged human fix: same behaviour, or the exact inputs where it differs. |
| **Inference on CI machines** | Every AI pull-request reviewer needs an API key, and GitHub gives no secrets to pull requests from forks, which are exactly the outside pull requests that need checking. No CPU-only, on-runner model setup for fork pull requests was found. | A small quantized model on the free GitHub runner (4-bit or 8-bit, KV-cache reuse across a file's functions, grammar-constrained output, a cache keyed by content hash), with its speed, memory and cost measured and published. |
| **Agents, tool calling, deterministic workflows** | Model output in CI is trusted as a verdict: LLM reviewers, and LLM-written specifications in AProver's action. | The model only drafts preconditions and stand-ins through a fixed tool interface. A checker accepts or rejects each draft, and only replayed results become verdicts. Same input, same receipt. |
| **Sandboxing and trust boundaries** | AI agents in CI are an active attack surface. [PromptPwnd](https://aikido.dev/blog/promptpwnd-github-actions-ai-agents) (December 2025) leaked secrets through prompt injection in pull-request text, [Microsoft](https://microsoft.com/en-us/security/blog/2026/06/05/securing-ci-cd-in-agentic-world-claude-code-github-action-case) (June 2026) showed the same risk for an AI coding action, and [GitInject](https://arxiv.org/abs/2606.09935) reproduced 11 cases. | A model that reads attacker-written code by design but holds nothing worth stealing: no secrets, no write token, no network, and output limited by a grammar to data. A public attack suite (injections plus hostile build scripts) runs in shipm's own CI. |
| **Memory safety and embedded code** | No differential checker targets firmware. No shipping tool reports crashes that a patch *introduces* (UC-KLEE's idea, never productised). Rust proof tools for unsafe code ([KaPilot](https://arxiv.org/abs/2607.21957), [HarnessLLM](https://arxiv.org/abs/2607.22161)) check one version, not old against new. | Differential checks on Zephyr, Betaflight and INAV code first, then PX4 and ArduPilot. The new-crash check under sanitizers. Old against new for unsafe Rust with Kani. |
| **Static analysis and model checking** | Writing specifications is the bottleneck: a study of 2,005 CBMC and Kani artifacts in 24 projects found small harnesses, default checks and limited coverage ([2026](https://arxiv.org/abs/2611.19267)). | The old code is the specification: harnesses are generated, and nobody writes a specification. Receipts replay offline from a pinned toolchain. |
| **Training a small model** | No work was found on training a small model from verifier-labelled data to write model-checking preconditions. The closest is small models for loop invariants ([Learning from Mutants](https://arxiv.org/abs/2611.19569)). | Every run that replays yields checked (function, precondition) pairs. QLoRA-tune the small model on them and publish whether the `unknown` rate falls, with the negative result if it does not. |

## What it does

shipm runs on a pull request to a C project (Rust later). For every function the pull request changes, it builds a harness that calls the **old** and the **new** version with the same inputs and compares everything they produce: the return value, memory reachable from the arguments, globals they write, and the calls they make to code outside the function. A bounded model checker either proves that the two agree for all inputs within stated bounds, or finds an input where they differ. Every difference is then **replayed for real**: both versions are compiled with AddressSanitizer and UndefinedBehaviorSanitizer and run on that input, and the two outputs are shown side by side. The maintainer gets a short report: which behaviours changed (with the replayed input for each), which functions were proved unchanged within bounds, which could not be decided, and whether the new version can crash where the old one could not. The old code is the specification, and no AI model writes or judges a verdict.

## Goals

1. **A behaviour report on pull requests** for C projects, delivered as a GitHub Action that works on pull requests from forks, with no secrets.
2. **Honest outcomes per changed function:** `same` (proved within the stated bounds), `changed` (with at least one replayed input and both outputs), and `unknown` (with the reason). *As built:* six outcomes; see the README.
3. **New-crash detection:** inputs where the new version fails a memory-safety or undefined-behaviour check and the old version does not, each replayed under sanitizers.
4. **Deterministic and replayable:** every run writes a receipt (JSON) that names the commits, the toolchain, the harness, the bounds and every input found. Running twice on the same commits gives the same receipt.
5. **Untrusted code runs safely:** the pull request's code is built and run without network, without secrets and without write access to the repository.
6. **Embedded projects are first-class:** Zephyr (through `native_sim`), Betaflight and INAV (host and SITL builds) among the first, then PX4 and ArduPilot when C++ support arrives.
7. **A small local model, never the judge:** where the deterministic path cannot build a harness alone, a small quantized model on the CI machine drafts preconditions or stand-ins. Every draft is checked, and every assumption it adds is printed in the report.
8. **Three ways in from one Rust program:** the GitHub Action, the command line (`shipm check BASE..HEAD`), and an MCP server, so a coding agent can check its own patch before it opens a pull request.
9. **A public evaluation** with numbers, run in CI (see Evaluation).

## Non-goals

- Detecting whether code was written by AI. shipm says what changed, not who wrote it.
- Deciding whether a change was intended. Authors can list intended changes (see Intent notes), but shipm never guesses intent with a model.
- A hosted service that runs strangers' code on its own machines.
- C++ beyond the subset CBMC handles well. Plain C first, Rust second.
- Concurrency. Single-threaded behaviour only.
- Blocking merges by default. The check is advisory; a maintainer can turn on failing.
- Whole-program proofs. Claims are per function and within stated bounds.

## Anti-goals (failure even if it works)

- **False alarms that waste a maintainer's time.** Precision beats recall: a difference without a replayed input is never shown as `changed`.
- **Overclaiming.** "Proved" always carries its bounds. The report never says "verified" without them.
- **A write token near untrusted code.**
- **A model's guess presented as a fact.** Model-drafted assumptions are labelled as such.
- **Essays.** Reports are short; details go in the receipt and in collapsed sections.

## Approaches considered

| Approach | Trade-off | Decision |
|---|---|---|
| **A standalone tool in Rust:** proof first, then a fuzzing fallback, shipped as a command line, an Action and an MCP server | The most work before the first users, but the easiest for a maintainer to adopt | Chosen |
| A command inside an existing research verifier | Faster, but maintainers will not install a research suite of seven provers | Dropped |
| Fuzzing first, proof second | Broader coverage from day one, but it loses "proved that nothing else changed", which is the gap; close to existing differential fuzzers | Kept only as the planned fallback |
| A hosted GitHub App | The smoothest install, but it runs strangers' code on paid servers | Later, if ever |

## How it works

### Pipeline for one pull request

1. **Find the changed functions.** Diff base and head, and map the changed lines to function definitions with a C parser. Functions added or deleted are listed but not compared.
   *As built:* tree-sitter-c. Edits that only touch whitespace or comments are skipped by comparing token hashes.
2. **Get the build information.** Use `compile_commands.json` if the project produces one; otherwise flags given on the command line; otherwise `unknown: no build information`.
   *As built:* a per-project `.shipm.toml` is not built yet. glibc's `ctype.h` macros are kept as calls, because the macros read a locale table through a pointer that no stand-in can answer; `__NO_CTYPE`, which turns them off, is defined only while `ctype.h` itself is read. Code can ask whether it is being checked, by testing a value shipm sets (`#if __LINE__ == 0`). So each unit is preprocessed twice, the second time with the real `__LINE__` and other values for `__DATE__`, `__TIME__`, `__TIMESTAMP__`, `__FILE__` and `__NO_CTYPE`, and the two texts are compared (`src/probe.rs`). A value may be handed to outside code, as a log call or `assert` does; a function that does anything else with one, or whose code the preprocessor chose by one, is `unknown`.
3. **Make two copies.** Preprocess the translation unit at base and at head with the same flags, and give every symbol in the old copy a distinct name so both can live in one program. This must handle `static` functions and file-scope variables.
   *As built:* renaming works on source text, using the parse tree of the preprocessed unit, so CBMC and the sanitizer replay build the very same text. That text is never preprocessed a second time, where a `#define` that a macro printed would take effect. The new copy's functions are renamed too, and every generated name carries a tag computed from both units (`src/names.rs`): code that holds its own tag would have to hold its own hash. A receipt and a stored harness show the names without the tag. The linked program is audited before CBMC runs (`src/audit.rs`), since only there does it show what a label, an alias or an escape in a string made of the code.
4. **Build the differential harness.** Arguments are nondeterministic within bounds, pointer arguments get bounded nondeterministic buffers, and globals start equal in both copies. Each copy is the **whole translation unit**: a callee in the same file is real code in both, and a callee the pull request also changed is the old callee in the old copy and the new callee in the new copy. Only code outside the translation unit is modelled, as a **shared stand-in**: when both versions call `f`, they get the same nondeterministic answer, so differences can only come from the changed code.
   **Equality rules, chosen for precision:**
   - Return values, written globals and `errno` are compared by value.
   - Memory reachable from pointer arguments is compared by contents, never by address.
   - Outside calls are compared as an ordered list of callee and arguments.
   - Floating point is compared bit for bit, except that any NaN equals any NaN.
   - Inputs where **both** versions hit undefined behaviour are listed separately ("both versions misbehave"), since that is a finding about the old code too.
   *As built:* outside calls are compared with all their named arguments. What is no number is told without its address (null or not, what it points into, how far, and the bytes there, of which the model checker picks one), in a search of its own once nothing else differs; what only that model sees is `unknown`, with the argument named. The buffers behind the parameters are compared at each call as global variables are, and a difference in call order is not told apart from a difference in arguments. A pointer to a pointer is a cursor into its own buffer, a pointer right after it is that buffer's end, an integer named like a length stays within the buffer, and a structure passed by value is input bytes. Pointers to structures are not supported yet.
5. **Prove, or find a difference.** Run CBMC with a time cap and a memory cap.
   *As built:* CBMC 6.11.0, pinned. One unwind bound applies to every loop, and CBMC runs at 1, 2, 4 and 8 before the full bound (17 by default). A difference that replays at a small bound is reported at once; `same` needs the full bound. On msgpack-c's recursive printer, the full bound runs out of memory, while one unwinding finds the bug in about a minute. Per-loop bounds by source position are not built yet.
6. **New-crash check.** Report the inputs where the new copy fails a pointer, bounds, overflow or division check and the old copy does not.
   *As built:* the safety checks run in the same CBMC run. CBMC only proposes inputs: whichever check it says can fail, the old and the new version run on that input, and what the two do tells whether the change adds a crash, fixes one, leaves one in place, or changes a result.
7. **Fallback.** If step 5 ends without a result, fuzz the same harness for a fixed time.
   *As built:* not built. A time cap gives `unknown: time cap`.
8. **Replay.** Turn each counterexample into concrete inputs for the same harness, compiled with `-fsanitize=address,undefined`, run it in the sandbox and capture both outputs. Only a difference that reproduces is reported as `changed`. When a difference needs an outside function to return a value it may not return, the result goes in a separate, lower group, and it never counts as `changed`.
   *As built:* the old and the new version are two programs, each built from its own unit alone, and shipm compares what they report. A program can write only to an in-memory `/tmp` that ends with it, so nothing a pull request's code does reaches the old version's run or a file that a later step reads. Before a finding counts, the old version runs once more and must do the same, so code that reads the clock shows no difference. Each program reads its inputs by name, so a counterexample needs no translation. Each finding is replayed first against the real C library with no stand-ins, when the code links without them, and then with the stand-ins. What only the stand-ins' answers show is `conditional`. The linker drops the functions a program never reaches, so the rest of a real file may call code from other files. The project's own outside code is not linked yet.
   **Determinism:** the same commits give the same receipt, byte for byte. Wall-clock time is an outer safety cap, and reaching it gives `unknown: time cap`. One finding rests on it: a version still running after 10 seconds of replay where the other one ended, which the report words as just that. No cap ends shipm's own reading of a file, so a check that has not ended 60 seconds after its run cap is given up: its programs are killed, the receipt keeps what was found by then, and every changed `.c` file counts as not checked (`run cap`). What a check runs in the sandbox may hold 5 GB at one time, all of it together.
   **Nothing in a pull request ends the run:** a `.c` file that cannot be read (a symbolic link, a Git LFS pointer, more than 32 MB, 30 seconds of parsing) is listed in the receipt's `unchecked_files` with the reason, and so is one whose change touches lines that do not read as C. Every other function is still checked, and the run still ends with exit code 0 and a receipt.
9. **Report and receipt.** Write the receipt and a short Markdown report with details collapsed, and exit with a code a CI step can map to a check result.

### The local model's job (milestone 3)

- It drafts **preconditions** that the deterministic path cannot see (buffer lengths tied to other arguments, non-null fields, valid enum ranges) and **stand-ins** for outside code whose effect matters to the comparison.
- It runs on the CI machine with llama.cpp: a small code model, quantized to 4 or 8 bits, with output forced into a fixed grammar (GBNF) so that drafts always parse, at temperature 0, with the prompt prefix shared by all functions of one file kept in the KV cache. Drafts are cached by a hash of their input, so a rerun is byte-identical.
- A hosted model may be used only when a maintainer supplies a key **and** the run is trusted (not a fork pull request). It is off by default.
- Everything the model adds is checked (it compiles, it is satisfiable, its differences replay) and is printed under "assumptions drafted by a model".

### Intent notes

A pull request description may contain a short block that names the functions the author means to change (for example a `shipm-intent:` list). The report then puts `changed` results in two groups: listed by the author, and **not listed**. The second group is the one a maintainer should read first. Matching is plain text; no model reads the description.

### Trust boundaries

- **The GitHub Action uses two workflows.** Workflow 1 runs on `pull_request` (a fork pull request gets a read-only token and no secrets), checks the untrusted code, and uploads the receipt and report as an artifact. Workflow 2 runs on `workflow_run` with write permission. It never checks out or runs pull-request code, reads the artifact only as data (size-capped, schema-validated, with Markdown escaped), and posts the summary. This is GitHub's documented pattern for fork pull requests.
- **The network during the build.** In the Action, the project's own build step runs the way the project's CI already runs a fork pull request: network on, no secrets, read-only token. Everything after the build runs in shipm's container with `--network none`.
- **The command line on a developer's machine.** *As built:* the preprocessor, CBMC and every replay run inside bubblewrap with no network. The model checker's tools and the compiler get one work folder, the only place they can write; a replayed program gets none and sees only its own binary. Everything else in the sandbox is read-only: the system's program folders, header folders the build names outside the repository, and from the user's checkout only the headers the build generated. Those are a folder git tracks nothing in, or an untracked header beside the sources. Home folders, keys, the checkout's `.git` and its other untracked files are not there to read. Every tool that reads the pull request's code has its memory capped: the preprocessor, goto-cc and CBMC by address space, the sanitizer replays by resident memory. Every job is also capped at 64 processes and 1 GB for each file it writes, and git, which reads the pull request's commits outside the sandbox, starts no hook, filter, file system monitor or diff program and enters no submodule. In a partial clone it still fetches missing objects from the remote the user cloned.
- **A pinned toolchain.** CBMC is installed from its release package and checked against a SHA-256 hash, and shipm refuses any other version. The Action will run in a container image referenced by digest.

### Rust (milestone 6)

The same pipeline with Kani: the old and the new function are copied into one harness crate under two module names, `kani::any()` drives the inputs, and the replay runs the concrete input under Miri or a sanitizer build. Unsafe code is where this matters most.

## Evaluation

Every number in the README comes from a CI run that can be linked. Sets:

1. **Merged fixes:** real upstream C fixes, each with a known failing input. The question is whether shipm reports `changed` with an input that shows the fixed defect. *As built:* three cases so far, all merged pull requests by this repository's author, in [`evals/`](../evals/README.md). They are a development set: shipm gained features after reading them. A held-out set is next.
2. **Embedded fixes:** Betaflight, INAV and Zephyr fixes in C, then PX4 and ArduPilot fixes built through their SITL targets once C++ support exists.
3. **Equivalence set:** EqBench-C (published pairs labelled equivalent or not), plus commits whose message says they change nothing ("no functional change intended"). It measures false alarms. A `changed` found on such a commit is checked by hand: either a shipm false alarm, or a real change the author did not intend.
4. **Safety fixtures:** pull requests written to attack the runner (build scripts that try the network, read tokens, write outside the tree, fork-bomb or hang). All must be contained and end as `unknown` with the reason.
5. **Agent-fix grading (shipm-bench):** coding agents get the bugs from sets 1 and 2, and each agent's fix is graded by comparing it with the merged human fix using shipm itself.

For each set: outcome counts, recall and false alarms where ground truth exists, time per function, and receipt determinism (two runs, identical bytes).

## Milestones

*As built:* milestone 1 is done and milestone 2 ends with the release of v0.2.0. The MCP server came early, from milestone 6. Pointers to structures come next, before milestone 3, because most `unknown` answers on real projects have that reason.

1. **Command line for C:** changed functions, two copies, harness, CBMC, new-crash check, replay, report and receipt, evaluated on real merged fixes and on refactors (the first five of the equivalence set).
2. **GitHub Action for fork pull requests:** the two-workflow setup, a released program pinned by its hash, no network after the build, and the public attack suite in shipm's own CI. A larger equivalence set.
3. **A small local model on the runner:** preconditions and stand-ins drafted on the free GitHub runner, with its speed, memory and change in `unknown` counts published.
4. **shipm-bench v0:** coding agents fix the merged C bugs, and each fix is graded against the human fix by shipm, next to what the project's tests alone would have said.
5. **Embedded C:** Zephyr `native_sim`, Betaflight and INAV SITL builds, and their fixes in shipm-bench.
6. **Rust with Kani**, old against new for unsafe code, and the **MCP server**.
7. **C++ (the subset CBMC handles), PX4 and ArduPilot** through their SITL builds.
8. **QLoRA:** tune the small model on replay-checked preconditions, and publish the result either way.
9. **Real users:** the author's own outgoing pull requests carry receipts; then offers to maintainers.
