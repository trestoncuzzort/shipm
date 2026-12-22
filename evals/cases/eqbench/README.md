# The `eqbench` set: EqBench's C pairs

EqBench is a published set of program pairs that its authors labelled equivalent or not equivalent. It exists in Java and in C; this folder is all of the C half. The labels are the authors' own, not shipm's, so other equivalence checkers can be compared with shipm on the same pairs.

- **Repository:** https://github.com/shrBadihi/EqBench
- **Commit:** `3724fce5b287cc63165028444daf904f25b0158b`
- **Paper:** Sahar Badihi, Yi Li, Julia Rubin. "EqBench: A Dataset of Equivalent and Non-equivalent Program Pairs". 18th International Conference on Mining Software Repositories (MSR), data showcase, pp. 610-614, 2021.
- **Licence:** MIT, at the end of this file and in [`LICENSE.md`](LICENSE.md). It covers every `old.c` and `new.c` in this folder.

## Counts

| Benchmark | Equivalent (`Eq`) | Different (`Neq`) |
|---|---|---|
| airy | 6 | 6 |
| bess | 18 | 18 |
| caldat | 5 | 5 |
| CLEVER | 29 | 21 |
| dart | 1 | 1 |
| ej_hash | 6 | 6 |
| ell | 13 | 13 |
| frenel | 3 | 3 |
| gam | 12 | 12 |
| optimization | 3 | 3 |
| pow | 1 | 1 |
| ran | 11 | 11 |
| raytrace | 6 | 6 |
| REVE | 23 | 9 |
| sine | 1 | 1 |
| statcalc | 1 | 1 |
| tcas | 4 | 4 |
| tsafe | 4 | 4 |
| **Total: 272** | **147** | **125** |

## Rules of the import

[`evals/tools/import_eqbench.py`](../../tools/import_eqbench.py) writes this whole folder, this file included. Nothing here is edited by hand, and the script has no exceptions for single pairs.

1. **Pairs.** Every folder of EqBench that holds C files is one case.
2. **Files.** `old.c` and `new.c` are EqBench's files, byte for byte. The `.gitattributes` here keeps git from converting the line ends of the few that use CRLF.
3. **Name.** `<benchmark>-<program>-<label>` in lowercase, with `-` for every other character: `CLEVER/is_prime1/Neq` is `clever-is-prime1-neq`.
4. **Label.** `Eq` is `expect = "same"`, `Neq` is `expect = "changed"`. The published label is kept even where it is disputed (see below).
5. **Flags.** `-std=gnu17` for every pair. EqBench names no flags, and this is what gcc 13 uses when given none. `-std=c11` would hide `M_PI`, which some of the files use.
6. **Function.** EqBench labels a pair of programs, and `shipm` compares one function, so each case names the function the label is about. The first rule that fits decides:
   - **`program`** (53 pairs): `C-Desc.json` gives a program name of the form `<program>.<function>`, such as `divide.client`. The label is about that function. The descriptor's "function name" is then the helper that was edited, and the label need not hold for the helper: in `CLEVER/Comp/Eq` the two versions of `foo` differ, and `main` returns the same.
   - **`function`** (195 pairs): otherwise, the "function name" in `C-Desc.json`.
   - **`whole program`** (24 pairs): the pair has no `C-Desc.json`. These are the pairs the paper describes as having all their methods changed together, so the label is about each changed function. The case names the first function in the file that was changed, that no other function in the file calls, and that returns a value; if none of them returns a value, the first that was changed and that no other calls.

All 272 pairs fit a rule; none is left out.

[`record.tsv`](record.tsv) lists each pair with its label, its function and the rule that chose it. Its last column says whether the text of that function differs between the two versions. In 46 pairs (26 `Eq`, 20 `Neq`) it does not: only a function that it calls was edited.

## Labels disputed in issue 15

[Issue 15](https://github.com/shrBadihi/EqBench/issues/15) of EqBench reports nine pairs labelled `Eq` that are not equivalent, each with an input that shows it. The issue was open on 2026-12-21, and the commit above is older than it. **The case files keep the published label**, so on these nine a finding counts as a false alarm although the issue says it is right.

| Case | EqBench path | Published | Issue 15 proposes | Its reason (old result, then new) |
|---|---|---|---|---|
| `clever-fib-eq` | `CLEVER/fib/Eq` | `Eq` | `Neq` | the new loop doubles `b` instead of advancing the Fibonacci sequence: `fib(4)` is 3, then 8 |
| `clever-is-prime2-eq` | `CLEVER/is_prime2/Eq` | `Eq` | `Neq` | the guard `x < 19` lets 19 through: `client(19)` is 0, then 1 |
| `clever-ltfive-eq` | `CLEVER/ltfive/Eq` | `Eq` | `Neq` | signed overflow of `(x+1)*5`: `client(858993459)` is 0, then -1 |
| `clever-multiple-eq` | `CLEVER/multiple/Eq` | `Eq` | `Neq` | signed overflow of `x*5*6`: `client(782936748)` is 1, then 0 |
| `clever-onen2-eq` | `CLEVER/oneN2/Eq` | `Eq` | `Neq` | signed overflow of `x - 1`: `client(INT_MIN)` is `INT_MIN`, then `INT_MAX` |
| `airy-max-eq` | `airy/MAX/Eq` | `Eq` | `Neq` | `a` is NaN and `b` is not: NaN, then `b` |
| `airy-sign-eq` | `airy/Sign/Eq` | `Eq` | `Neq` | `a < 0` and `b` is NaN: `a`, then `-a` |
| `airy-airy-eq` | `airy/airy/Eq` | `Eq` | `Neq` | the same change to `MAX` as in `airy/MAX/Eq` |
| `bess-sign-eq` | `bess/SIGN/Eq` | `Eq` | `Neq` | `a < 0` and `b` is NaN: `a`, then `-a` |

The three overflow pairs differ only if signed overflow wraps around, which C leaves undefined. The issue also notes that `REVE/triangularMod/Neq` differs only in that the old version does not terminate.

## Making it again

```sh
git clone https://github.com/shrBadihi/EqBench /tmp/EqBench
python3 evals/tools/import_eqbench.py /tmp/EqBench /tmp/eqbench-again
diff -r /tmp/eqbench-again evals/cases/eqbench
```

`diff` prints nothing when the two are the same.

## EqBench's licence

> Copyright (c) 2021-, Sahar Badihi, The University of British Columbia, and a number of other of contributors
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
