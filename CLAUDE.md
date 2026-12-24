# shipm: rules for AI helpers

You are a builder, reviewer or test runner. You see only this file and the code. Follow it exactly.

## What this is

shipm is a Rust command line tool. `shipm check BASE..HEAD` compares the old and new version of every changed C function. CBMC proposes differing inputs. gcc with sanitizers replays them inside bubblewrap. Milestone 1 (the CLI) is done. Milestone 2 is the GitHub Action for fork pull requests: two workflows, one comment, hardened core.

## Commands CI runs

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
bash tools/install-linux-deps.sh
cargo test --all
cargo test --release --test rename -- --ignored large_unit
bash spike/run.sh                      # only on manual dispatch with spike=true
cargo build --release                  # eval.yml, weekly and on demand
./target/release/shipm eval evals/cases --out eval-out
```

Run `cargo test --all --no-fail-fast` to see every failing test binary. Plain `cargo test` stops at the first failing binary.

## Tools and versions

- CBMC 6.11.0, SHA-256 checked. `shipm` refuses any other CBMC version. `goto-cc` and `goto-instrument` come with it.
- gcc 13.3 (Ubuntu 24.04). Not clang: clang and goto-cc cannot read each other's preprocessed headers.
- bubblewrap 0.9.0. It needs unprivileged user namespaces. On Ubuntu 24.04 AppArmor can block them (`kernel.apparmor_restrict_unprivileged_userns`).
- `prlimit` from util-linux. Rust: `stable` (`rust-toolchain.toml`).
- Runner is `ubuntu-24.04`. `tools/install-linux-deps.sh` installs the Linux tools and needs sudo, so you must not run it. The one exception is a throwaway cloud container where you are already root: run it there.

Without `cbmc` on PATH the tests do not skip. They fail: 73 of 244 on 2026-12-20, in the binaries build, e2e, harness, rename, replay, sandbox, stubs, tools and verdict (`cbmc not found on PATH`, or `goto-cc` missing). Before you run the suite, check `cbmc --version` (6.11.0) and `bwrap --unshare-net --ro-bind / / true`. If either fails, say so in your report and run only what does not need them. If the sandbox cannot start, `shipm check` stops with exit 2.

## Rules of the design. Never break them.

- A difference that does not replay is never reported as `changed`.
- No AI model decides any verdict. Verdicts come from CBMC proposals plus replay of old and new as real programs.
- Outcomes are exactly `same`, `changed`, `conditional`, `new_crash`, `both_misbehave`, `unknown`. `unknown` always carries a reason.
- `same` is the claim a hostile pull request wants. Any new rule may turn a result into `unknown`, never into `same`.
- `same` always carries its bounds. Never write "verified" without them.
- Exit codes: 0 when the check finished, whatever the outcomes. 2 for a missing tool, a sandbox that cannot start, or bad input. 3 only with `--fail-on-change`, when a function changed or newly crashes.
- Code from the pull request runs only inside the bubblewrap sandbox: no network, one writable work folder, everything else read-only. Only base-revision code runs outside it.
- Milestone 2 plan: the write-token workflow never checks out, builds or runs pull request code. It reads the receipt as untrusted data and renders the report again from a validated receipt.
- Every third-party GitHub action is pinned by full commit SHA, with its version in a comment. CI runs `actionlint` and `zizmor` over the workflows and actions.
- Receipts are byte-identical across runs on the same commits: sorted keys, no times, no machine paths.
- Text from tools or from the pull request must not change the report's Markdown.
- Precision beats recall. Prefer `unknown` to a guess.

## Conventions

- Commit subject: `type: lowercase summary`, no final period. Types seen: `fix`, `feat`, `docs`, `test`, `perf`, `style`, `eval`. Most are `fix:`. The body explains why.
- `rustfmt.toml`: `max_width = 120`, `use_small_heuristics = "Max"`. Run `cargo fmt` before you report.
- Clippy warnings are errors.
- Golden files in `tests/golden` are the generator's real output. When the output changes on purpose, regenerate them and read the diff. Never hand-edit one to make a test pass.

## Rules for helpers

- Work only in the directory your brief names. Do not touch other checkouts.
- Commit only on the branch your brief names, in the worktree it names: that is how your work is handed back. Never commit on `main` and never push. The manager reviews, puts the work on `main` and pushes. The one exception is a cloud session, whose container is thrown away: push the branch the session names, and no other.
- A pull request written to fool or stop the check is a folder under `tests/attacks/`; the format is at the top of `tests/attacks.rs`, and that file's one test runs every folder, so adding a case needs no Rust. A case that needs more than two files gets a test in a new file of your own (`tests/attacks_<topic>.rs`), built on the helpers at the end of `tests/common/mod.rs`, so that two helpers never edit the same test file.
- Never add an assistant attribution or `Co-Authored-By` line anywhere.
- No new dependency, tool or GitHub action without saying so in your report.
- Report the exact commands you ran and their exact results: pass, fail and skip counts, the failing test names, the decisive error line. Say plainly what you did not run.
- No sudo. If a tool is missing, say so and stop that part.
