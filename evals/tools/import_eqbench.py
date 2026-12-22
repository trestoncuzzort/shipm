#!/usr/bin/env python3
"""Writes evals/cases/eqbench from a clone of EqBench.

    git clone https://github.com/shrBadihi/EqBench /tmp/EqBench
    python3 evals/tools/import_eqbench.py /tmp/EqBench evals/cases/eqbench

Everything is read from the pinned commit, not from the working tree, so local
edits and line-ending settings do not matter. The output folder must not exist
or must be one this script wrote; it is replaced as a whole. Needs Python 3.9
or later and git, nothing else.

The rules (which pairs, which name, which function) are in this file and are
explained in the README it writes. There are no exceptions for single pairs.
"""

import argparse
import io
import json
import re
import shutil
import subprocess
import sys
import tarfile
from collections import Counter
from pathlib import Path

REPO = "https://github.com/shrBadihi/EqBench"
COMMIT = "3724fce5b287cc63165028444daf904f25b0158b"
CFLAGS = "-std=gnu17"
LABELS = {"Eq": "same", "Neq": "changed"}
RECORD = "record.tsv"

# https://github.com/shrBadihi/EqBench/issues/15: pairs published as `Eq` that
# the issue says are `Neq`, with its reason. Only the README uses this list.
ISSUE_15 = [
    ("CLEVER/fib/Eq", "the new loop doubles `b` instead of advancing the Fibonacci sequence: `fib(4)` is 3, then 8"),
    ("CLEVER/is_prime2/Eq", "the guard `x < 19` lets 19 through: `client(19)` is 0, then 1"),
    ("CLEVER/ltfive/Eq", "signed overflow of `(x+1)*5`: `client(858993459)` is 0, then -1"),
    ("CLEVER/multiple/Eq", "signed overflow of `x*5*6`: `client(782936748)` is 1, then 0"),
    ("CLEVER/oneN2/Eq", "signed overflow of `x - 1`: `client(INT_MIN)` is `INT_MIN`, then `INT_MAX`"),
    ("airy/MAX/Eq", "`a` is NaN and `b` is not: NaN, then `b`"),
    ("airy/Sign/Eq", "`a < 0` and `b` is NaN: `a`, then `-a`"),
    ("airy/airy/Eq", "the same change to `MAX` as in `airy/MAX/Eq`"),
    ("bess/SIGN/Eq", "`a < 0` and `b` is NaN: `a`, then `-a`"),
]

TOKEN = re.compile(
    r"""(?P<skip>\s+|//[^\n]*|/\*.*?\*/|^[ \t]*\#(?:\\\n|[^\n])*)
      | (?P<text>"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')
      | (?P<word>[A-Za-z_]\w*)
      | (?P<number>\.?\d(?:[eEpP][+-]|[\w.])*)
      | (?P<other>.)""",
    re.X | re.S | re.M,
)


class Function:
    """A function definition: its tokens, and whether it returns a value."""

    def __init__(self, head, body):
        self.tokens = head + body
        self.calls = {a for a, b in zip(body, body[1:]) if b == "(" and re.match(r"[A-Za-z_]", a)}
        before_name = head[: head.index("(") - 1]
        self.returns_value = "void" not in before_name or "*" in before_name


def functions(source):
    """The function definitions of a C file, by name, in file order."""
    tokens = [m.group() for m in TOKEN.finditer(source) if m.lastgroup != "skip"]
    found, head, depth, start = {}, [], 0, 0
    for i, token in enumerate(tokens):
        if token == "{":
            if depth == 0:
                start = i
            depth += 1
        elif token == "}":
            depth -= 1
            if depth == 0 and len(head) > 2 and head[-1] == ")" and "=" not in head:
                found[head[head.index("(") - 1]] = Function(head, tokens[start : i + 1])
                head = []
        elif depth == 0:
            head = [] if token == ";" else head + [token]
    return found


def choose(description, old, new):
    """The function a pair's label is about, and the rule that says so."""
    both = [name for name in old if name in new]
    if description is not None:
        program = description.get("program name", "").rpartition(".")
        if program[1] and program[2] in both:
            return program[2], "program"
        if description.get("function name") in both:
            return description["function name"], "function"
        return None, "the function its C-Desc.json names is not defined in both versions"
    called = {callee for side in (old, new) for name, f in side.items() for callee in f.calls - {name}}
    roots = [name for name in both if name not in called and old[name].tokens != new[name].tokens]
    if not roots:
        return None, "it has no C-Desc.json, and no function that nothing calls was changed"
    return next((name for name in roots if new[name].returns_value), roots[0]), "whole program"


def read_commit(clone):
    """The files under benchmarks/ and the licence, at the pinned commit."""
    archive = subprocess.run(
        ["git", "-C", str(clone), "archive", "--format=tar", COMMIT, "benchmarks", "LICENSE.md"],
        stdout=subprocess.PIPE,
    )
    if archive.returncode != 0:
        sys.exit(f"{clone} is not a clone of EqBench that has commit {COMMIT}")
    with tarfile.open(fileobj=io.BytesIO(archive.stdout)) as tar:
        return {m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}


def one_version(files, folder, version):
    """`oldV.c` or `old.c` (EqBench uses both spellings), likewise for new."""
    found = [f"{folder}/{name}" for name in (f"{version}V.c", f"{version}.c") if f"{folder}/{name}" in files]
    if len(found) != 1:
        sys.exit(f"{folder}: expected one C file for the {version} version, found {len(found)}")
    return files[found[0]]


def import_pairs(files):
    """One row per C pair, in name order."""
    folders = {path.rsplit("/", 1)[0] for path in files if path.endswith(".c")}
    pairs = []
    for folder in folders:
        path = folder.removeprefix("benchmarks/")
        label = path.rsplit("/", 1)[1]
        if path.count("/") != 2 or label not in LABELS:
            sys.exit(f"{folder}: not benchmarks/<benchmark>/<program>/<Eq or Neq>")
        name = re.sub(r"[^a-z0-9]+", "-", path.lower())
        old, new = one_version(files, folder, "old"), one_version(files, folder, "new")
        old_functions, new_functions = functions(old.decode()), functions(new.decode())
        text = files.get(f"{folder}/C-Desc.json")
        function, rule = choose(json.loads(text) if text else None, old_functions, new_functions)
        own_text = "-"
        if function:
            changed = old_functions[function].tokens != new_functions[function].tokens
            own_text = "changed" if changed else "unchanged"
        pairs.append(
            dict(name=name, path=path, label=label, old=old, new=new, function=function, rule=rule, own_text=own_text)
        )
    pairs.sort(key=lambda p: p["name"])
    repeated = [name for name, count in Counter(p["name"] for p in pairs).items() if count > 1]
    if repeated:
        sys.exit(f"two pairs share a name: {', '.join(repeated)}")
    return pairs


def case_toml(pair):
    return (
        f'function = "{pair["function"]}"\n'
        f'expect = "{LABELS[pair["label"]]}"\n'
        f'source = "{REPO}/tree/{COMMIT}/benchmarks/{pair["path"]}"\n'
        f'cflags = "{CFLAGS}"\n'
    )


def record(pairs):
    lines = ["case\teqbench path\tlabel\tfunction\trule\tfunction's own text"]
    for p in pairs:
        kept = p["function"] is not None
        lines.append(
            "\t".join(
                [
                    p["name"] if kept else "(left out)",
                    p["path"],
                    p["label"],
                    p["function"] or "-",
                    p["rule"],
                    p["own_text"],
                ]
            )
        )
    return "\n".join(lines) + "\n"


def readme(pairs, licence):
    kept = [p for p in pairs if p["function"]]
    left_out = [p for p in pairs if not p["function"]]
    by_path = {p["path"]: p for p in kept}
    labels = Counter(p["label"] for p in kept)
    rules = Counter(p["rule"] for p in kept)
    unchanged = Counter(p["label"] for p in kept if p["own_text"] == "unchanged")
    benchmarks = {}
    for p in kept:
        benchmarks.setdefault(p["path"].split("/")[0], Counter())[p["label"]] += 1
    for path, _ in ISSUE_15:
        if by_path.get(path, {}).get("label") != "Eq":
            sys.exit(f"{path}, which issue 15 names, was not imported as Eq")

    count_rows = "\n".join(
        f"| {name} | {c['Eq']} | {c['Neq']} |" for name, c in sorted(benchmarks.items(), key=lambda b: b[0].lower())
    )
    issue_rows = "\n".join(
        f"| `{by_path[path]['name']}` | `{path}` | `Eq` | `Neq` | {why} |" for path, why in ISSUE_15
    )
    if left_out:
        fits = f"{len(left_out)} of the {len(pairs)} pairs fit no rule and are left out:\n\n" + "\n".join(
            f"- `{p['path']}`: {p['rule']}" for p in left_out
        )
    else:
        fits = f"All {len(pairs)} pairs fit a rule; none is left out."
    notice = "\n".join(f"> {line}".rstrip() for line in licence.strip().splitlines())
    return f"""\
# The `eqbench` set: EqBench's C pairs

EqBench is a published set of program pairs that its authors labelled equivalent or not equivalent. It exists in Java and in C; this folder is all of the C half. The labels are the authors' own, not shipm's, so other equivalence checkers can be compared with shipm on the same pairs.

- **Repository:** {REPO}
- **Commit:** `{COMMIT}`
- **Paper:** Sahar Badihi, Yi Li, Julia Rubin. "EqBench: A Dataset of Equivalent and Non-equivalent Program Pairs". 18th International Conference on Mining Software Repositories (MSR), data showcase, pp. 610-614, 2021.
- **Licence:** MIT, at the end of this file and in [`LICENSE.md`](LICENSE.md). It covers every `old.c` and `new.c` in this folder.

## Counts

| Benchmark | Equivalent (`Eq`) | Different (`Neq`) |
|---|---|---|
{count_rows}
| **Total: {len(kept)}** | **{labels['Eq']}** | **{labels['Neq']}** |

## Rules of the import

[`evals/tools/import_eqbench.py`](../../tools/import_eqbench.py) writes this whole folder, this file included. Nothing here is edited by hand, and the script has no exceptions for single pairs.

1. **Pairs.** Every folder of EqBench that holds C files is one case.
2. **Files.** `old.c` and `new.c` are EqBench's files, byte for byte. The `.gitattributes` here keeps git from converting the line ends of the few that use CRLF.
3. **Name.** `<benchmark>-<program>-<label>` in lowercase, with `-` for every other character: `CLEVER/is_prime1/Neq` is `clever-is-prime1-neq`.
4. **Label.** `Eq` is `expect = "same"`, `Neq` is `expect = "changed"`. The published label is kept even where it is disputed (see below).
5. **Flags.** `{CFLAGS}` for every pair. EqBench names no flags, and this is what gcc 13 uses when given none. `-std=c11` would hide `M_PI`, which some of the files use.
6. **Function.** EqBench labels a pair of programs, and `shipm` compares one function, so each case names the function the label is about. The first rule that fits decides:
   - **`program`** ({rules['program']} pairs): `C-Desc.json` gives a program name of the form `<program>.<function>`, such as `divide.client`. The label is about that function. The descriptor's "function name" is then the helper that was edited, and the label need not hold for the helper: in `CLEVER/Comp/Eq` the two versions of `foo` differ, and `main` returns the same.
   - **`function`** ({rules['function']} pairs): otherwise, the "function name" in `C-Desc.json`.
   - **`whole program`** ({rules['whole program']} pairs): the pair has no `C-Desc.json`. These are the pairs the paper describes as having all their methods changed together, so the label is about each changed function. The case names the first function in the file that was changed, that no other function in the file calls, and that returns a value; if none of them returns a value, the first that was changed and that no other calls.

{fits}

[`{RECORD}`]({RECORD}) lists each pair with its label, its function and the rule that chose it. Its last column says whether the text of that function differs between the two versions. In {sum(unchanged.values())} pairs ({unchanged['Eq']} `Eq`, {unchanged['Neq']} `Neq`) it does not: only a function that it calls was edited.

## Labels disputed in issue 15

[Issue 15]({REPO}/issues/15) of EqBench reports nine pairs labelled `Eq` that are not equivalent, each with an input that shows it. The issue was open on 2026-12-21, and the commit above is older than it. **The case files keep the published label**, so on these nine a finding counts as a false alarm although the issue says it is right.

| Case | EqBench path | Published | Issue 15 proposes | Its reason (old result, then new) |
|---|---|---|---|---|
{issue_rows}

The three overflow pairs differ only if signed overflow wraps around, which C leaves undefined. The issue also notes that `REVE/triangularMod/Neq` differs only in that the old version does not terminate.

## Making it again

```sh
git clone {REPO} /tmp/EqBench
python3 evals/tools/import_eqbench.py /tmp/EqBench /tmp/eqbench-again
diff -r /tmp/eqbench-again evals/cases/eqbench
```

`diff` prints nothing when the two are the same.

## EqBench's licence

{notice}
"""


def main():
    parser = argparse.ArgumentParser(description="Writes the eqbench evaluation set from a clone of EqBench.")
    parser.add_argument("clone", type=Path, help=f"a clone of {REPO}")
    parser.add_argument("out", type=Path, help="the folder to write, normally evals/cases/eqbench")
    args = parser.parse_args()

    files = read_commit(args.clone)
    pairs = import_pairs(files)
    if args.out.exists():
        if not (args.out / RECORD).is_file():
            sys.exit(f"{args.out} exists and was not written by this script")
        shutil.rmtree(args.out)
    args.out.mkdir(parents=True)
    for pair in pairs:
        if pair["function"] is None:
            print(f"left out: {pair['path']}: {pair['rule']}", file=sys.stderr)
            continue
        folder = args.out / pair["name"]
        folder.mkdir()
        (folder / "old.c").write_bytes(pair["old"])
        (folder / "new.c").write_bytes(pair["new"])
        (folder / "case.toml").write_bytes(case_toml(pair).encode())
    licence = files["LICENSE.md"]
    (args.out / "LICENSE.md").write_bytes(licence)
    # Some of EqBench's files have CRLF line ends, which git may otherwise convert.
    (args.out / ".gitattributes").write_bytes(b"* -text\n")
    (args.out / RECORD).write_bytes(record(pairs).encode())
    (args.out / "README.md").write_bytes(readme(pairs, licence.decode()).encode())

    kept = [p for p in pairs if p["function"]]
    labels = Counter(p["label"] for p in kept)
    print(f"{len(kept)} of {len(pairs)} pairs written: {labels['Eq']} Eq, {labels['Neq']} Neq")


if __name__ == "__main__":
    main()
