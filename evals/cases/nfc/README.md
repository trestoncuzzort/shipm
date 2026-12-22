# The `nfc` set: commits that claim no functional change

Twenty upstream commits whose own message says they change no behaviour. For each, the right answer from `shipm check` is `same`. A finding on one of them is either a false alarm of shipm's or a change the author did not intend, and both are worth knowing. The set measures how often shipm cries wolf on refactoring by other people, and how often it has to say `unknown`.

The answer is known only through the author's claim. Nobody here checked that the claim is true, and a commit is not dropped when it looks false.

The rule below was committed before any commit was searched for, and the selection was committed before shipm ran on any of them.

## Repositories

Twelve C projects on GitHub with a CMake build, in alphabetical order of repository name:

1. `c-ares/c-ares`
2. `curl/curl`
3. `libarchive/libarchive`
4. `libevent/libevent`
5. `libexpat/libexpat`
6. `libgit2/libgit2`
7. `pnggroup/libpng`
8. `libssh2/libssh2`
9. `libuv/libuv`
10. `nghttp2/nghttp2`
11. `zlib-ng/zlib-ng`
12. `facebook/zstd`

Reserve, used only if the twelve cannot supply twenty cases, in this order: `DaveGamble/cJSON`, `json-c/json-c`, `lz4/lz4`, `msgpack/msgpack-c`, `madler/zlib`.

## Search

In a clone of the default branch, two searches of the commit messages, joined, newest committer date first:

```sh
git log --no-merges --until='2026-12-20T23:59:59Z' -i -E \
  --grep='no[ -](intended |intentional |real |actual |observable |user.visible |externally.visible )?(functional|functionality|function|behaviou?r|behaviou?ral|semantic|logic|logical)[ -]changes?' \
  --grep='non.?functional (code )?changes?' \
  --grep='no changes? (in|to) (the )?(functionality|behaviou?r|semantics|logic)' \
  --grep='(does not|doesn.t|should not|shouldn.t|will not|won.t) (change|alter|affect) (the |any )?(existing )?(functionality|behaviou?r|semantics)'
git log --no-merges --until='2026-12-20T23:59:59Z' -E \
  --grep='(^|[^A-Za-z0-9_-])NFCI?([^A-Za-z0-9_-]|$)'
```

`git` matches line by line, so a phrase broken over two lines is not found. The record names the head of each clone.

## Which commits are candidates

A commit that the search finds is a candidate when both hold.

**The claim covers the whole commit.** The phrase is about this commit and nothing narrows it. It is not a candidate when:

- the phrase is limited to a part of the commit, to a platform or build configuration, or to some callers or inputs;
- the message also says that the commit changes what the program does (fixes a wrong result or a crash, adds a feature, changes output or errors); a change in speed, in compiler warnings or in layout alone does not count against it;
- the phrase is about something else: another commit, quoted text, or a question.

Hedged claims ("should be no functional change", "no functional change intended") are claims.

**It changes a function.** At least one function in a `.c` file exists under the same name in the same file before and after, and the C tokens of its body differ (comments and white space do not count). The file is not a test or a copy of another project: no directory in its path starts with `test`, `fuzz` or `bench` or is named `examples`, `deps`, `third_party` or `vendor`, and its name does not start with `test_` or `test-` or end in `_test.c`.

## The function a case names

The first changed function in diff order (files in `git diff`'s order, functions in their order in the new file) that can be compiled on Ubuntu 24.04 x86_64. Functions are passed over only when no configuration compiles them, for example code for Windows alone.

## Order and cap

Round-robin. A round visits the repositories in the order above; in each, it goes down that repository's hits from where it stopped until one commit is kept or the hits run out. Rounds repeat until there are 20 cases. No repository gives more than 4. If the twelve run out first, the same rounds continue over the reserve.

## Leaving a candidate out

One reason only: **no compile database can be obtained** for any of its changed functions, with what was tried written in the record. The build is the project's own CMake build with default options and tests off; an option is turned on only when the function is not compiled without it. A package that this PC lacks but Ubuntu 24.04 has is not a reason: the case is kept, names the package under `apt`, and says that it was not tried here.

Nothing about shipm is a reason. The rule does not ask whether shipm supports the function's types, and no commit is dropped for what shipm answers. `unknown` is a result.

## The record

[`CANDIDATES.md`](CANDIDATES.md) has a line for every commit looked at: kept, or why not.
