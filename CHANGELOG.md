# Changelog

## Unreleased

What is on `main` since milestone 1, for 0.2.0. 0.2.0 is not released. It will be the first release: milestone 1, the command line, was never tagged, and its part is under 0.1.0.

### Added

- The GitHub Action, in two halves and three workflow files. One half checks a pull request without secrets or a token that can write; the other posts the result with `shipm comment`, as one comment, and treats the receipt as data that may be forged. It compares the target branch with the pull request merged into it, and takes an old result back when the pull request changes. A receipt counts only from a run that GitHub says was for this pull request, with the workflow files the target branch has now.
- A release workflow that builds the program twice and publishes it from a version tag only when both builds give the same bytes, with the hash the Action pins. No hash is pinned yet.
- `new_crash` covers every way a run ends: `exit`, `abort`, `__builtin_unreachable`, a call that does not return, and a version still running after 10 seconds where the other one ended.
- `errno`, what outside code is handed (numbers, texts, structures by their bytes, any other pointer by what it leads into, how far, and the bytes there) and the numbers and texts after `...`, as in `printf("%u", x)`, are compared, and so is what the buffers behind the parameters hold at each call. So is what the global variables hold when outside code is called.
- Outside code may write into what it is handed, into global variables and `errno`. A function is `same` only when that makes no difference; a changed test of what `stat` filled in is `unknown`.
- When both versions end the program, the way it ends, the exit status, the calls before it and the global variables are compared.
- Before a `same`, gcc and CBMC are asked for the size, sign and layout of every type the function uses. CBMC is told what gcc takes an enumeration for; any other type they see differently makes the function `unknown`.
- After `both_misbehave`, shipm searches the inputs on which the old version fails no check. A difference it finds there replaces the answer; otherwise the report says what the search came to.
- `same` names the changed lines that no input got through within the bounds. When no input got through at all, the answer is `unknown`.
- A `same` is also tried on the two real programs: both versions run on up to 64 inputs that the model checker gives, under the sanitizers and once more built with the project's own flags. A difference that holds up replaces the `same`. The function is `unknown` when no run confirms the answer, when not every input ran, or when only one version's run was cut short on an input. The receipt has `real_runs`.
- `shipm mcp` offers the check to coding agents over the Model Context Protocol.
- `shipm eval` runs sets of cases, pairs of files and shards, can check each case twice, and writes its own results pages.
- Three evaluation sets: 41 merged fixes, 20 commits that claim no functional change, and the 272 C pairs of EqBench. Two small sets for development stand beside them. The README's [Evaluation](README.md#evaluation) section has the published results.
- `examples/ringbuf`, a small C library to try shipm on.
- `tests/attacks`: pull requests written to fool or stop the check, run in CI. [SECURITY.md](SECURITY.md) has the table and what is still open.
- The receipt has `unchecked_files`, with the reason for each: a changed `.c` file that could not be read in whole or in part, a changed build file or `.gitattributes`, a `.c` file that a git attribute rewrites on checkout, a submodule, a link, and every other changed file, which shipm does not read as C. No changed path is left out.

### Changed

- Changed functions are read from what the compiler sees, not from the text of the diff. A function is also compared when something it reaches in its file and headers changed: a macro, a type, a constant, a variable's first value, a function it calls. So a pull request that changes a popular helper lists many functions.
- The old and the new version are replayed as two programs. What they do decides the outcome; CBMC only proposes inputs.
- A function that depends on `__LINE__`, `__DATE__`, `__TIME__`, `__TIMESTAMP__`, `__FILE__` or `__NO_CTYPE`, beyond handing it to outside code, is `unknown`. These differ between a check and a real build.
- The report shows what each version did, in the words of the C code, and places name the project's own file and line. Everything that is not shipm's own words stands in a code span. The receipt's schema is `shipm.receipt/2`.
- Every flag of the build is applied, compared, known to have no effect, or refused by name. A function that comes out different under `-O2`, `-fPIC` or `-march=` is `unknown`, and so is every function of a file built with a flag that changes what code means, such as `-fwrapv`. When the build uses another compiler, or builds a file in two ways that differ, finding no difference is `unknown`.
- The program CBMC reads is audited first, and generated names carry a tag that code cannot guess. What gcc and CBMC read differently is `unknown`: inline assembly, aliases, weak names, machine options in the code, `long double`, complex numbers, a pointer read as a number, `_Generic`, `'\e'`, and every attribute that is on no list of harmless ones.
- An expression whose result depends on an order that C leaves open is `unknown` when no difference is found. So is a function that reaches a `volatile` or an atomic variable.
- Where the C standard leaves a library function's number open (`isalpha`, `strcmp`), any number it allows is tried.
- A failure that both versions have on a stand-in's answer is `both_misbehave`, not `conditional`, and the report names each version's failure when the two are not the same.
- When the difference found first needs a stand-in's answer, shipm looks once more for one that needs none. What the replay shows there takes its place, as `changed` or `new_crash`.
- When no difference is found, a function whose change is about what no input shows is `unknown`, and the reason names it: a test for NULL or for a negative length that only one version has, other long texts, another function handed to outside code, another number to compare with past the bounds.
- The headers a build generated are laid into shipm's checkout of each revision, each at its place, so that they are found in the build's order. Other files git does not track there cannot be opened, and a committed file where the checkout has another that git does not track is not read. A generated file whose name does not end like a header's is not read.
- A tracked header that the build changes is read as the build has it, for both versions, when both versions and the checkout's commit hold the same file there and the pull request changes no build file or template of it. Other code that includes a tracked file changed in the checkout is `unknown`, and the file is named. It was read as committed, which could give a wrong `same`.
- All that a check runs in the sandbox holds at most 5 GB at one time. A preprocessor has 1 GB, a compiler 2 GB, CBMC's tools 4 GB.
- A function that other files see differently, or that uses something they do (a type, visibility, thread storage, a label, `restrict`, `may_alias`, or `static` where another file git tracks names it), is `unknown` when no difference is found, and the reason names the declaration. A function whose only change is its prototype is listed.
- A function that may change something nothing compares is `unknown`: a structure of another file, a `static` local variable, a variable only one version has.
- A parameter is tried as a length only when both versions name it like one.
- A file with a constructor that takes parameters leaves no `same`: the C library hands it the replay's inputs.
- In a replay, a `_Bool` input that is true is stored as 1, and `malloc` gives a null pointer for a size it has no room for, as the C library's does.
- A sanitizer's report from before the function was called is no finding about the function.
- shipm follows no symbolic link that git tracks on the way to a header folder, a file of flags or the compile database. A build that names such a link has to name the real folder.
- A replay may take 10 seconds, where it was 60.
- `unknown: not reproduced` names the input that was tried.
- An evaluation case for a fix counts as found by any `changed`, whether or not the old version crashes on the input.

### Fixed

- `_Static_assert` at file scope was read as a declaration, so a function with an assertion in its body was `unknown`.
- A type inside a function, a member in `offsetof` or an attribute that had the name of a file's variable or function was renamed with it: honest code could be `changed`, and `offsetof(struct job, wq)` beside a variable `wq` left every function of the file without an answer.
- A call to outside code was compared by its numbers and the first 16 characters of a `const char *`, so a change could hand `write` other bytes, `connect` another port or `fprintf` another stream and get `same`. A dropped `asm` barrier is `unknown` now.
- The model checker was told an enumeration's type by a cast at each use of a constant's name, so a parameter or a local variable of that name got the cast too, and a removed `if (amount < 0)` was `same`. The type is now told at the enum's declaration.
- A stand-in named like a function the replay itself calls (`close`, `dup2`, `fputs`, `fflush`) was called by the replay too: a change that only closes a file was `new_crash`, and a real difference beside such a call was not reproduced. Each replay program now keeps the unit's names to the unit.
- A folder with a name too long for the file system ended shipm's checkout of a revision, so that the files after it were missing and a header of the same name elsewhere could be read in place of a changed one, with a wrong `same`.
- A check that has not ended 60 seconds after its run cap is given up with a receipt, which names every changed `.c` file as not checked. No cap ended shipm's own reading of a file before.
- Deep nesting, odd file names, symbolic links, Git LFS pointers and files git calls binary no longer stop the check or hide a change.
- git starts no hook, filter, file system monitor or diff program from a pull request. It has a time cap and a memory cap, and a check it does not finish ends with exit code 2.
- The sandbox no longer reaches the caller's keyring and open folders, sockets that a network namespace does not hold back, or files beside a header the build names.
- Results are written through no symbolic link.
- A time cap that ends the last step of a search no longer leaves a `same`.
- shipm opens no file by a name the pull request chose, and what a change brings may take 1 GB on the disk.
- Code cannot include a file of a git repository that lies in a header folder, or ask with `__has_include` for a file that only some machines have and get a `same`.
- A declaration with thousands of names is read once, not once for each name.
- A file that defines `main` can be checked.
- White space in a function, a structure the parser cannot read, or digraphs no longer hide a change.
- A changed byte that is not UTF-8 is seen.
- Text from a pull request cannot leave its code span in the report, become a link, or give the CI runner a command.
- A failed link or assembler run, or a crash of CBMC or gcc, gives the same reason in every run.

## 0.1.0 (never released)

`shipm check BASE..HEAD` for C: changed functions, a generated harness, CBMC, replay under sanitizers in a sandbox, a report and a receipt.
