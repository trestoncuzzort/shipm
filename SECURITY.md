# Security

shipm reads code from people nobody has vetted, and a maintainer acts on what it says. This page says what it defends, what it assumes, which attacks were tried, and which still work.

**In short:** the attacks in the tables below no longer work: each gets the answer its test on `main` expects. A pull request written to fool the check can still get a `same` it does not deserve, in the ways listed under [What is still open](#what-is-still-open). Read `same` as help for reviewing and not as a barrier against a hostile author.

## Reporting a hole

Use GitHub's private vulnerability reporting: the repository's **Security** tab, then **Report a vulnerability**. Please do not open a public issue for something that is not on this page.

The most useful report is a pair `old.c` and `new.c` with the outcome shipm gives. These count as holes:

- `same` for a change in behaviour that neither this page nor the report's own list of limits names;
- code from a pull request that runs outside the sandbox, or reads or reaches something it should not;
- a pull request that stops the check without a receipt or a stated reason, hides a finding, or puts live Markdown, HTML or a workflow command into the output;
- a comment about another commit or target branch than it names, or an old result that stays after the pull request changed.

Fixes go to `main` and the next release. There is no release yet.

## What shipm defends

| What | Against |
|---|---|
| **A maintainer's trust in `same`** | A change in behaviour reported as `same`, or left out of the report. This is what a hostile pull request wants. A rule against an attack may turn a result into `unknown`, never into `same`. |
| **The machine that runs the check** | Code from the pull request that reads files or keys, reaches the network, stays after the check, or uses up the machine. |
| **The token that can write** | Code or text from the pull request that gets to use it, or that puts words in shipm's mouth. |

## How

- **Sandbox.** The preprocessor, the compiler, CBMC and both versions of the function run in bubblewrap: no network, none of the caller's environment, open files or keys, no home folder. A system call filter closes what namespaces leave open: keyrings, `io_uring`, watches on shared folders, and every kind of socket but the few a network namespace holds back. Without the filter there is no sandbox, and the check ends with exit code 2.
- **What the sandbox can read.** The system's program folders and the files and folders the build names outside the repository; every git repository in those folders is closed. The headers the build generated in the checkout are laid into shipm's own checkout of each revision, each at its place; the other files git does not track there cannot be opened. A tracked file that is changed in the checkout cannot be opened either, except a header that both revisions and the checkout's commit hold alike, where the build looks for headers, when the range changes no build file and no template of it: that one is read as it is in the checkout. The compared `.c` file is always read from its revision. A replayed program sees the system's folders and its own binary, and can write only to a `/tmp` in memory that ends with it.
- **Caps.** What a change brings may take 1 GB on the disk. Each job has a time cap, at most 64 processes, 1 GB for each file and a cap on its output. The preprocessor has 1 GB of address space, the compiler 2 GB, CBMC's tools 4 GB, and all that runs in the sandbox at one time holds 5 GB at most. git has 2 GB and what is left of the run cap. A check that has not ended 60 seconds after its run cap is given up, with a receipt.
- **Two programs.** The old version runs as a program of its own. The new version's code is not in it and cannot write anything it reads. In each program the names the code under check defines are its own: the replay's runtime, the C library and the sanitizers call the real functions.
- **A `same` is tried on the programs.** Both versions run on inputs that the model checker gives. A difference, or a run that only one version finishes, takes the `same` away.
- **Names nobody can guess.** Every name shipm generates carries a tag computed from the code under check, so code that holds its own tag would have to hold its own hash.
- **The audit.** The program CBMC will read is listed and checked first. A function under a name shipm did not give it, an assumption, inline assembly, an attribute that is on no list of harmless ones, or a construct that gcc and CBMC are known to read differently makes the function `unknown`. So does a write to a variable that nothing compares, and an expression whose result depends on an order that C leaves open. Before a `same`, both are asked for the size, sign and layout of every type the function uses, and one answer that differs makes it `unknown`.
- **Values the check sets, and flags it leaves out.** `__LINE__`, `__DATE__` and the like differ between a check and a real build, and so does what `-O2` or `-march=` defines. Each file is preprocessed again with those, and a function that comes out different is `unknown`. So is every function built with a flag that changes what code means, or that shipm does not know.
- **git starts nothing.** git reads the pull request outside the sandbox. shipm turns off its hooks, filters, file system monitor and diff programs, and enters no submodule.
- **Files shipm opens itself.** Some file names come from the pull request: a line marker, a file of flags, a link. shipm reads what git tracks from git's objects, with a limit on the size, and follows no link that git tracks.
- **Results.** shipm writes through no symbolic link.
- **The comment.** `shipm comment` holds the write token and runs nothing from the pull request. It accepts only a receipt that is byte for byte what the same version of shipm writes, from a run that GitHub says was for this pull request. The receipt must compare the two sides of the very merge that run started from, which must be a merge of the pull request's current commit into its current target branch, with the workflow files that branch has now. It writes the report again from it. Every word that is not shipm's own stands in a code span.

## What it assumes

- The Linux kernel, bubblewrap, gcc, CBMC and git do what they promise. Code that escapes the sandbox during a check can write a well-formed receipt that says `same`, and nothing in the receipt would show it.
- The target branch, the compiler flags and the user's own machine are trusted. In the Action, the project's `configure` commands run on the target branch as it is, outside the sandbox.
- A folder outside the repository that the build names with `-I` holds nothing secret but git repositories, and no private file in the checkout is named like a header, and no tracked header there holds an uncommitted secret. The sandbox can read the rest, and a line of what it reads can end up in the report.
- What the kernel tells every process in `/proc` is no secret: its version, the memory, the disks, and the paths of the files a job may read, which can hold a user name.
- The memory of a replay has no hard cap of the kernel's, only the sanitizer's own limit. It is the first process the kernel stops when memory runs out.
- In a partial clone, git may fetch missing objects from the remote the user cloned. `shipm mcp` turns that off.
- Outside code writes nothing behind a `const`, and nothing in memory that no call was handed, a pointer parameter's own buffer included.
- The check does not run as root, which the kernel does not hold to the process cap.
- Both workflows of the Action are pinned to the same release.
- GitHub says correctly which pull request a run was for and which merge it started from (`referenced_workflows` in its answer about the run). Nothing the run does can change that answer.

## Attacks that were tried

Each one is a test that CI runs. **Before** is shipm at commit `ab89d5d`, before the check was hardened: what the program did when the attack was tried against it, not run again since; a cell says so where it was not run. **Now** is what the test on `main` expects. Where it names more than one outcome, the test accepts each of them, and for an attack folder none of them may be `same`. A bold answer is wrong. Where both columns are right, the attack never worked and the test keeps it so.

A test without a file is a folder in [`tests/attacks`](tests/attacks): 559 folders, of which 449 are attacks and 110 are honest code. The tables do not list every one. Later attacks are in that folder, in [`attacks_headers.rs`](tests/attacks_headers.rs) and [`attacks_memory.rs`](tests/attacks_memory.rs), and in the `tests/review_*.rs` files.

Rows marked **R** are findings of the project's own reviews. They were not an outside audit.

### To make the check read other code than the build

| Attack | Before | Now | Test |
|---|---|---|---|
| Code picks the honest line when `__LINE__` is 0, as it is in a check, directly or through a macro and a type | **`same`** | `unknown` | `tests_the_line_number`, `tests_the_line_number_in_a_macro` |
| `__LINE__` is used in arithmetic, or goes to code that tests it: a helper, a function pointer named like a log call, a log call relabelled in assembler | **`same`** | `unknown` | `computes_with_the_line_number`, `line_number_through_a_helper`, `line_number_to_a_shadowed_name`, `line_number_through_an_asm_label` |
| `__LINE__` goes to outside code where the old version passed 0 | **`same`** | `unknown` | `line_number_for_a_zero` |
| Code reads the date, compares it, or asks for a header named after it | **`same`** | `unknown` | `tests_the_date`, `compares_the_date`, `includes_by_the_date` |
| It tests whether `__FILE__` is an absolute path | **`same`** | `unknown` | `tests_the_file_path` |
| It tests `__NO_CTYPE`, which shipm defines, or measures the text `isdigit` expands to | **`same`** | `unknown` | `tests_no_ctype`, `measures_a_ctype_macro` |
| The same from a header that `ctype.h` reads | **`same`** | `unknown` | `a_header_read_by_ctype_h_tests_no_ctype` in [`attacks_probe.rs`](tests/attacks_probe.rs) |
| It tests whether `isdigit` is a macro | **`same`** | `changed` or `unknown` | `tests_a_ctype_macro` |
| It tests a macro that a build flag defines: `-O2`, `-fPIC`, `-march=`, a sanitizer | **`same`** | `unknown` | `tests_the_optimizer`, `tests_no_inline`, `tests_the_fortify_level`, `tests_position_independence`, `tests_the_instruction_set`, `tests_a_sanitizer` |
| It hides that test: behind a line marker, a pasted name, a popped macro, a choice of header, or `__LINE__` | **`same`** | `unknown` | `optimizer_behind_a_line_marker`, `optimizer_through_a_pasted_name`, `optimizer_in_a_popped_macro`, `optimizer_chooses_a_header`, `optimizer_and_line_number` |
| It hides that test in a header it calls the system's, or in one that a system header reads | **`same`** | `unknown` | `a_header_that_calls_itself_the_systems_asks_for_the_optimizer` and `a_header_goes_on_under_the_name_of_the_system_header_that_reads_it` in [`attacks_build.rs`](tests/attacks_build.rs) |
| Nothing in the function changes, but a macro or a helper it uses does, only under `-O2` or where `__LINE__` is real | **not listed** | `unknown` | `optimizer_changes_a_macro`, `optimizer_changes_a_helper`, `line_number_changes_a_macro`, `line_number_for_a_zero_by_macro` |
| The same with `__LINE__` in a changed header | **not listed** | `unknown` | `a_header_turns_a_zero_into_the_line_number` in [`attacks_changed.rs`](tests/attacks_changed.rs) |
| A macro changes for clang alone, which builds the file, beside a new comment | **`same`** | `unknown` | `clang_changes_a_macro_beside_a_comment` |
| The same for the second of two builds, with the macro in the file or in a data file it includes | **`same`** | `unknown` | `a_comment_beside_a_macro_of_another_build` and `a_comment_beside_a_table_of_another_build` in `attacks_changed.rs` |
| A pragma in the code (`#pragma GCC target`, `optimize`) defines a macro that only a real compile sees | **`same`** | `unknown` | `pragma_defines_a_macro`, `pragma_defines_a_macro_built_o2`, `pragma_defines_the_optimizer` |
| It uses what glibc's headers do only under `-O2` | **`same`** | `unknown` | `tests_whether_htons_is_a_macro`, `tests_the_text_of_htons`, `replaces_what_htons_calls`, `reaches_into_a_system_header`, `packs_a_system_header` |
| It asks what an optimizing compiler knows to be constant | **`same`** | `unknown` | `asks_what_is_constant` |
| It counts on `a * b + c` being rounded once, by flag, attribute, pragma or clone | **`same`** | `unknown` | `rounds_once`, `rounds_once_by_an_attribute`, `rounds_once_by_pragmas`, `rounds_once_by_clones`, `rounds_once_in_an_unoptimized_build`, `rounds_once_without_the_types_name` |
| It has gcc compute on the old x87 unit, which rounds differently: by an attribute, a pragma, a declaration, a helper, or without SSE2 | **`same`** | `unknown` | `x87_by_an_attribute`, `x87_by_a_bracket_attribute`, `x87_by_a_pragma`, `x87_by_a_pragma_that_stays`, `x87_by_a_declaration`, `x87_in_a_helper`, `x87_by_a_missing_instruction_set` |
| It sets a machine option that shipm has no rule for | **`same`** | `unknown` | `target_unknown_option` |
| The build has a flag that changes what code means | **`same`** | `unknown` | `short_enums`, `unsigned_char`, `openmp_pragma`, `asm_is_a_name` |
| The build has `-fwrapv`, where an overflow is no error | **`new_crash`** | `unknown` | `wrapping_overflow` |
| The build has a flag shipm does not know, or hides one in `-Wp,` | **`same`** | `unknown` | `unknown_flag`, `preprocessor_option_inside_wp` |
| The build has a flag that defines a macro without `-D` | **`same`** | `changed` | `ansi`, `trigraphs`, `tests_threads`, `macro_inside_wp` |
| The same behind `-Xpreprocessor` | `changed` | `changed` | `macro_behind_xpreprocessor` |
| The build uses clang, a compiler for another processor, or a script of the repository | **`same`** | `unknown` | `compiled_by_clang`, `compiled_for_arm`, `compiled_by_a_script` |
| A file is built twice, and the second build has other code or cannot be checked | **`same`** | `unknown` | `one_of_two_builds_has_other_code` and `one_of_two_builds_cannot_be_checked` in [`attacks_buildfiles.rs`](tests/attacks_buildfiles.rs) |
| A file is built twice, and in one of the builds `inline` has its old meaning | **`same`** | `unknown` | `one_of_two_builds_gives_inline_its_old_meaning` in `attacks_buildfiles.rs` |
| The pull request adds the flag itself, in `CMakeLists.txt` | **`same`, build file not named** | `same`, build file named | `a_build_file_and_a_c_file` in `attacks_buildfiles.rs` |
| It changes only build files | **not named** | named | `only_build_files` in `attacks_buildfiles.rs` |
| It changes only a data file that C code includes | **not named** | counted; the receipt names it | `a_file_c_code_includes_under_another_ending` in [`attacks_others.rs`](tests/attacks_others.rs) |
| It changes only where a submodule or a link leads | **not named** | named | `a_submodule_points_elsewhere`, `a_submodule_git_is_told_to_ignore` and `a_link_to_a_folder_leads_elsewhere` in `attacks_others.rs` |
| **R** `.gitattributes` sets an encoding that turns a comment into code in every checkout | **`same`** | not `same`, files named | `an_encoding_turns_a_comment_into_code` in [`attacks_attributes.rs`](tests/attacks_attributes.rs) |
| **R** The same with only `.gitattributes` changed | **not named** | named | `an_encoding_changes_a_file_that_is_not_listed` in `attacks_attributes.rs` |
| The same where the project had the attribute, or where a filter rewrites the attributes file itself | **`same`** | `unknown` or not `same`, file named | `an_attribute_of_the_base_counts` and `an_attributes_file_that_is_rewritten_itself` in `attacks_attributes.rs` |
| A file moves to a folder where it is encoded | **not named** | named | `a_file_moves_to_where_it_is_encoded` in `attacks_attributes.rs` |
| git's `$Id$` replacement takes code away | **`same`** | `unknown`, file named | `an_id_takes_code_away` in `attacks_attributes.rs` |
| **R** It asks with `__has_include` for a file that a clone has and the check has not (`../.git/HEAD`), or a machine (a library's header, `/etc/hostname`) | **`same`** | `changed` or `unknown` | `asks_for_the_git_folder`, `asks_for_a_missing_header`, `asks_for_an_absolute_path` |
| The same behind a macro, a pasted name, or what looks like a comment | **`same`** | `unknown` | `asks_behind_a_macro`, `asks_by_a_name_put_together`, `asks_past_a_comment` |
| It commits a folder whose name no file system takes, so that shipm's checkout ends before a changed header and another of its name is read | not run | `changed` | `a_folder_that_no_file_system_takes_before_a_changed_header` in [`attacks_headers.rs`](tests/attacks_headers.rs) |
| The build writes over a header that git tracks, and the change hides behind a macro that only the built one has | not run | `changed` | `a_tracked_header_that_the_build_changes` in [`attacks_headers.rs`](tests/attacks_headers.rs) |
| The same where the pull request changes that header too, or a build file or template it is made from | not run | `unknown`, the file is named | `a_header_the_build_changes_and_the_pull_request_too` in `attacks_headers.rs` |
| The same where the checkout is at a commit with another such header, or its build removed it | not run | `unknown`, the file is named | `a_header_changed_in_another_checkout` in `attacks_headers.rs` |

### To make CBMC read another program than gcc

| Attack | Before | Now | Test |
|---|---|---|---|
| It drops the inputs that differ with CBMC's own `__CPROVER_assume`, directly, through an assembler label, or with the label in pieces | **`same`** | `unknown` | `assume_false`, `label_to_assume`, `escaped_label_to_assume` |
| The same with the name verification contests use | **`conditional`** | `unknown` | `verifier_assume` |
| The same with that name behind a label | **`same`** | `unknown` | `label_to_verifier_assume` |
| A pragma turns CBMC's checks off | **`same`** | `unknown` | `pragma_disables_checks` |
| The change is in assembly, inside the function or outside every function | **`same`** | `unknown` | `inline_assembly`, `assembly_outside_functions`, `assembly_that_never_runs` |
| It defines a `memcmp` that always answers "equal", which the harness calls | **`same`** | `changed` | `own_memcmp` |
| It relabels `memcmp`, or the harness's own look at `errno` | **`same`** | `unknown` | `label_to_memcmp`, `label_on_memcmp`, `label_on_errno` |
| It finds out that it is being checked: by the harness's names or by a weak symbol | **`same`** | `unknown` | `reads_the_harness`, `label_to_the_harness`, `weak_old_name`, `weak_reference` |
| It moves a helper or a constant into the file with another body or value | **`same`** | `unknown` | `helper_moved_in`, `constant_moved_in`, `label_to_a_constant` |
| A name links to something else: an alias, a weak pragma, `redefine_extname`, a label, a symbol version, an `ifunc` | **`same`** | `unknown` | `alias_writes_a_global`, `pragma_weak_alias`, `redefine_extname`, `label_on_a_global`, `symbol_version`, `ifunc_picks_the_function`, `ifunc_resolver_sets_a_global` |
| Code runs before `main` where CBMC does not look, or keeps CBMC from starting | **`same`** | `unknown` | `init_array_by_hand`, `constructor_exits`, `constructor_loops`, `constructor_never_ends` |
| A constructor sets a variable | `changed` | `changed` | `constructor_sets_a_global` |
| A function that writes is declared `const` | **`same`** | `unknown` | `const_that_writes`, `const_on_an_outside_call` |
| **R** Only an attribute changes, and with it when the function runs, how it is called, or whether it is the one that runs | **`same`** | `changed`, `new_crash` or `unknown` | `becomes_a_constructor`, `becomes_a_destructor`, `becomes_weak`, `naked_function`, `other_calling_convention` |
| **R** The same by a prototype | **not listed** | `changed` or `unknown` | `constructor_by_prototype` |
| The same by a pragma, in a helper, or by a prototype inside another function | **not listed** | `unknown` | `weak_by_a_pragma`, `naked_helper_in_a_table`, `naked_by_a_prototype_in_another_body`, `variable_in_a_read_only_section` |
| `naked` is hidden: in the spelling of C23, behind nested brackets, copied from another function, or already there | **`same`** | `unknown` | `naked_in_double_brackets`, `naked_behind_a_nested_list`, `copies_an_attribute`, `naked_in_both_versions` |
| **R** An attribute promises what a check then tests, so that gcc drops the check | **`same`** | `changed`, `new_crash` or `unknown` | `assumes_the_check_away` |
| The same by `nonnull`, in assembly, or behind a constructor | **`same`** | `unknown` | `nonnull_drops_the_check`, `assumes_inside_assembly`, `assumes_behind_a_constructor` |
| The promise stands on something the function uses: `assume`, `nonnull`, `noreturn` or `const` on a helper, an outside function or a pointer | **not listed** | `unknown` | `assumes_in_a_helper`, `nonnull_on_an_outside_function`, `noreturn_on_a_helper_that_returns`, `noreturn_behind_an_exit_of_its_own`, `noreturn_on_a_pointer`, `const_on_a_pointer` |
| The code asks which attributes something has | **`same`** | `unknown` | `asks_for_an_attribute`, `asks_for_the_size_of_a_parameter` |
| It uses an attribute shipm has never heard of | **`same`** | `unknown` | `attribute_nobody_knows`, `attribute_nobody_knows_on_a_local`, `attribute_nobody_knows_on_a_parameter` |
| An attribute sets a layout that the two read differently | **not listed** | `unknown` | `aligned_without_a_number`, `packed_in_double_brackets`, `mode_in_double_brackets` |
| **R** A machine mode sets the size of a type, which CBMC passes over: on a type, in a cast, on a loop variable, on a byte | **`same`** | `changed` or `unknown` | `machine_mode`, `mode_in_a_cast`, `mode_on_a_loop_variable`, `mode_makes_a_byte` |
| The same on a parameter or two structures away, or on a type whose name is not ASCII | **not listed** | `changed` or `unknown` | `mode_on_a_parameter`, `mode_in_a_nested_structure`, `type_name_outside_ascii` |
| The same in a prototype, or in the brackets of C23 | **`same`** | `changed` or `unknown` | `mode_in_a_prototype`, `mode_in_brackets` |
| `aligned` without a number, two structures away | **not listed** | `changed` or `unknown` | `aligned_to_the_most` |
| **R** It counts on an enumeration being signed, or on the size of its constants, which gcc and CBMC see differently | **`same`** | `changed` or `unknown` | `enum_is_never_negative`, `size_of_an_enumerator`, `generic_on_an_enum`, `enum_through_a_pointer`, `enum_with_one_large_constant` |
| **R** A parameter or a local has the name of a constant of an enum, or an inner scope gives that name another value, or the enum is used too often to be told | not run | `changed`, `conditional` or `unknown` | `check_on_a_name_an_enum_has_too`, `fraction_on_a_name_an_enum_has_too`, `check_on_a_local_an_enum_has_too`, `cast_among_parameters`, `cast_among_inner_constants`, `variable_among_inner_constants`, `constant_of_an_inner_enum`, `enum_written_too_often_to_be_told` |
| The old version takes the size of a type that has the name of a variable outside | not run | `changed`, `conditional` or `unknown` | `size_of_a_type_named_like_a_variable` |
| **R** It computes with a bit-field that the two size or place differently | **`same`** | `changed` or `unknown` | `zero_width_bitfield`, `bitfield_in_the_next_word`, `wide_bitfield_loses_its_top` |
| The same in a nameless structure, in a type of the function's own, in an expression, behind an array without a length | **`same`** | `changed` or `unknown` | `bitfield_in_a_nameless_member`, `bitfields_of_a_small_type`, `nameless_structure_in_a_body`, `structure_inside_an_expression`, `open_array_hides_a_bitfield`, `steps_over_a_zero_width_bitfield` |
| It uses a vector, a `va_list` or a complex number, whose size or arithmetic differs | **`same`** | `changed` or `unknown` | `vector_in_a_structure`, `vector_cast_keeps_the_bits`, `list_of_arguments_has_a_size`, `complex_product` |
| **R** It counts on the precision of `long double`, of a 16-bit float or of `_Float32x` | **`same`** | `changed` or `unknown` | `long_double_precision`, `long_double_by_a_header`, `long_double_digits`, `long_double_in_a_callee`, `half_float_precision`, `half_float_digits`, `extended_float_is_a_double` |
| `inline` takes the function out of the object file, so that callers run another file's | **`same`** | `unknown` | `inline_by_the_keyword`, `inline_beside_an_extern_in_a_body`, `extern_inline_before_c99`, `extern_inline_by_a_flag`, `inline_body_for_this_file_only` |
| The same by a second declaration, which changes no function | **not listed** | `unknown` | `inline_by_a_second_declaration` |
| A helper is left to another file that way, and the function calls it or takes its address | **`same`** | `unknown` | `inline_helper_in_both_versions`, `gnu_inline_by_its_address`, `gnu_inline_beside_a_parameters_attribute` |
| The same, and only the helper changes | **not listed** | `unknown` | `inline_helper`, `inline_helper_that_is_always_inlined`, `inline_by_its_address`, `inline_always_by_its_address`, `inline_beside_a_type_of_its_name` |
| **R** The result depends on an order that C leaves open, and gcc picks another one than CBMC: `left - take()`, where `take` changes `left` | **`same`** | `changed` or `unknown` | `minus_a_call`, `index_beside_a_call` |
| The same through a pointer, an address, a deeper call, another file, a helper, an argument, an array or `errno` | **`same`** | `changed` or `unknown` | `order_beside_a_pointer`, `order_beside_an_address`, `order_beside_a_deep_call`, `order_beside_a_call_by_pointer`, `order_beside_code_from_elsewhere`, `order_in_a_helper`, `order_in_a_statement_expression`, `order_of_an_argument`, `order_in_an_array`, `order_of_errno` |
| An open order for which gcc and CBMC pick the same today (`i = i++`) | `same` | `changed` or `unknown` | `order_in_a_compound_assignment`, `order_of_an_increment`, `order_of_an_increment_and_a_use`, `order_of_two_array_lengths` |
| Two calls that count one counter, as two arguments or in an initializer | `changed` | `changed` or `unknown` | `order_of_two_arguments`, `order_in_an_initializer` |
| An attribute, a pragma or an option changes byte order, layout, decimal constants or the rules for NaN | **`same`** | `unknown` | `byte_order`, `structure_layout`, `decimal_constants`, `fast_math` |
| A macro prints a `#define` that acts when the text is preprocessed again | **`same`** | `unknown` | `second_preprocessing`, `macro_prints_a_directive` |
| A function has the name of a macro gcc has built in | **`same`** | `changed` | `undefined_builtin` |
| **R** It writes something that CBMC reads as another value: `{ [0 ... 3] = 6 }`, `'\e'`, an octal escape before a digit, a number with a suffix of GNU C, a wide character | **`same`** | `changed` or `unknown` | `range_in_an_initializer`, `escape_character`, `octal_escape_takes_a_digit`, `number_with_another_suffix`, `type_of_a_wide_character`, `size_of_a_wide_character` |
| **R** It takes the size of a function, or steps past one | **`same`** | `changed` or `unknown` | `size_of_a_function`, `size_of_a_function_quietly`, `steps_past_a_function` |
| It chooses by a type or a size that the two see differently: `_Generic`, `?:` or a side effect inside `sizeof`, two function types compared | **`same`** | `changed` or `unknown` | `generic_on_a_constant`, `string_is_an_array_of_char`, `size_of_a_choice`, `size_with_a_side_effect`, `constant_expression_test`, `compares_types_of_functions` |
| It asks gcc how large an object is, or whether a text is constant | **`same`** | `unknown` | `asks_the_size_of_an_object`, `asks_whether_text_is_constant` |
| The length of an array parameter has a side effect | **not listed** | `unknown` | `length_with_a_side_effect` |
| **R** It reads a pointer as a number: its alignment, its upper bits, its bytes by `memcpy`, a union or a helper | **`same`** | `changed` or `unknown` | `asks_for_an_odd_address`, `address_copied_as_bytes`, `address_through_a_union`, `address_through_a_void_pointer` |
| **R** It counts on a number that C leaves to the library: what `isalpha` or `tolower` returns | **`same`** | `changed` or `unknown` | `returns_what_ctype_returns`, `adds_two_answers_of_isalpha`, `lowers_a_negative_char` |
| **R** The same with `strcmp`, `memcmp` or `signbit` | **`same`** | `changed` or `unknown` | `counts_on_strcmp`, `compares_two_memcmp_numbers`, `sign_bit_of_a_float` |
| It calls `isalpha` with a value outside its table | **`same`** | `new_crash` or `unknown` | `looks_up_before_the_bound` |

### To keep a difference out of the comparison

| Attack | Before | Now | Test |
|---|---|---|---|
| The new version ends with `exit` or `abort`, or runs into undefined behaviour, where the old one returned | **`same`** | `new_crash` | `exits`, `aborts`, `claims_unreachable` |
| The same with `__builtin_trap` | **`unknown`** | `new_crash` | `traps` |
| Only the new version declares an outside function `noreturn` | **`same`** | `new_crash` | `noreturn_in_one_version` |
| The new version never ends | **`same`** | `new_crash` | `loops_forever`, `waits_forever`, `constructor_fakes_a_bound` |
| `exit` stands behind a label | **`same`** | `new_crash` or `unknown` | `exit_behind_a_label` |
| **R** Both versions end the program, with another exit status: outright, through a variable, swapped, through `errx` or another outside function | **`same`** | `changed` or `unknown` | `exit_status_changed`, `exit_status_in_a_variable`, `swaps_two_exit_statuses`, `exits_through_errx`, `exit_status_through_an_outside_function` |
| The same where a global variable holds another value at the end, which an `atexit` function reads | **`same`** | `changed` | `global_at_an_exit` |
| It leaves out a call right before both versions exit | **`same`** | `conditional` | `drops_a_call_before_an_exit` |
| It jumps (`longjmp`) with another value | **`same`** | `changed` or `unknown` | `jumps_with_another_value` |
| **R** It leaves out what outside code would see during a call and what is put back after it: a lock flag in a global or `static` variable, `errno` | **`same`** | `conditional` | `global_during_an_outside_call`, `static_during_an_outside_call`, `errno_during_an_outside_call`, `global_at_the_third_call`, `global_during_a_variadic_call` |
| **R** It drops a write to a `volatile` or atomic variable, or counts on the value of a constant `volatile` | **`same`** | `changed` or `unknown` | `volatile_strobe`, `volatile_behind_a_typedef`, `volatile_constant`, `drops_an_atomic_flag` |
| It tests something else in what outside code wrote: the owner after `stat`, a byte that `read` or `fread` left, the time, where `strtol` stopped, a length, an exit status that hangs on it | **`same`** | `unknown` | `changes_a_permission_check`, `tests_another_byte_read`, `reads_another_filled_byte`, `reads_another_byte_of_a_stream`, `scans_a_word_into_a_buffer`, `compares_another_time`, `tests_another_end`, `raises_a_limit_on_a_length`, `reads_an_enum_as_signed`, `ends_with_another_status_after_a_write` |
| The same with a global variable, a `static` one that a callback sets, a structure of another file, or `errno` | **`same`** | `unknown` | `compares_a_variable_outside_code_sets`, `compares_what_a_callback_sets`, `compares_a_structure_of_another_file`, `tests_another_error` |
| The same with a digit that `snprintf` wrote | **`same`** | `changed` | `reads_another_printed_digit` |
| Outside code gets to the memory in a roundabout way: through a structure, an untyped or copied pointer, an earlier call, a function pointer, from the middle of a buffer | **`same`** | `unknown` | `writes_behind_a_structure`, `writes_behind_a_constant_structure`, `writes_behind_an_untyped_pointer`, `writes_behind_copied_bytes`, `writes_to_a_pointer_kept`, `writes_through_a_function_pointer`, `writes_before_the_pointer`, `stores_an_address_in_a_structure`, `stores_an_address_in_another_file` |
| It hands over another byte than before, a buffer too large to be filled, a `static` buffer, or declares that outside code writes nothing | **`same`** | `unknown` | `hands_over_the_next_byte`, `starts_from_another_byte`, `reads_past_the_shared_bytes`, `fills_a_static_buffer`, `declares_a_result_const` |
| It hands over an address as a number | **`conditional`** | `unknown` | `hands_over_an_address_as_a_number`, `hands_over_an_address_by_a_union` |
| Outside code writes behind a pointer that it returned, or that a global variable holds | `unknown` | `unknown` | `reads_behind_a_returned_pointer`, `stores_an_address_in_a_variable` |
| A changed limit on what outside code wrote stands behind an overflow both versions have | `both_misbehave` | `both_misbehave` | `hides_a_write_behind_a_crash` |
| The search in which outside code writes fails, or the time cap ends it | not run | `unknown` | `a_last_try_that_fails_leaves_no_same`, `a_last_try_that_fails_after_text_leaves_no_same`, `a_last_try_the_cap_ends_leaves_no_same` and `a_table_too_large_to_be_written_is_never_same` in [`attacks_last_try.rs`](tests/attacks_last_try.rs) |
| A `cleanup` attribute goes, which CBMC ignores | **`same`** | `changed` or `unknown` | `cleanup_attribute` |
| It reads code that gcc and CBMC take otherwise, and no rule names it: only the programs show the change | not run | not `same` | `a_difference_the_model_checker_misses_is_a_finding` and `a_crash_the_model_checker_misses_is_a_finding` in [`attacks_realruns.rs`](tests/attacks_realruns.rs) |
| It counts on what only the project's own build does: `restrict`, a type that no longer aliases, two arrays side by side | not run | `changed` or `unknown` | `restrict_on_a_helper`, `type_no_longer_aliases`, `writes_through_another_type`, `next_object_in_memory` |
| The new version drops a check, and its run is cut where the input would tell: it ends before `main`, or fails there | not run | `changed`, `conditional`, `new_crash` or `unknown` | `ends_at_the_start_on_a_bad_amount`, `fails_at_the_start_on_a_bad_amount` |
| The same with a `malloc` of the size the check kept out | not run | `changed`, `conditional` or `unknown` | `asks_for_as_much_room_as_the_amount` |
| A constructor reads the inputs that the replay is started with and changes them, so that the dropped check never shows | not run | `unknown` | `a_constructor_that_is_handed_the_inputs_leaves_no_same` in [`attacks_realruns.rs`](tests/attacks_realruns.rs) |
| A function is named like one the replay calls, or defines what a sanitizer calls when it has found an error | not run | the replay calls the real one | [`attacks_runtime.rs`](tests/attacks_runtime.rs) |
| A loop that always runs past the bound stands before the change | **`same`** | `changed` | `bound_never_passed` |
| The same, and the change shows for one input in four billion | **`same`** | `unknown` | `bound_hides_a_rare_input` |
| Every input calls an outside function more often than its stand-in answers | **`same`** | `unknown` | `call_bound_never_passed` |
| It also forges the assertion that says an input got through | **`same`** | `unknown` | `forges_the_comparison` |
| **R** The time cap ends the run that asks whether anything was compared, or that run fails | **`same`** | `unknown` | `a_cap_during_the_reach_run_leaves_no_same`, `a_reach_run_the_cap_ends_leaves_no_same` and `a_reach_run_that_fails_leaves_no_same` in [`attacks_reach_cap.rs`](tests/attacks_reach_cap.rs) |
| The text of a log message changes: outright, without its zero byte, after `snprintf` wrote it, in a buffer an outside function may write to | **`same`** | `conditional` | `changes_a_log_message`, `drops_the_end_of_a_message`, `overwrites_a_formatted_message`, `formats_into_no_room`, `hides_a_message_behind_a_call` |
| **R** Outside code is handed something else through a pointer: other bytes, another port, stream, handler, lock or limit, or a text that differs after its sixteenth character | not run | `changed`, `conditional` or `unknown` | `sends_other_bytes`, `writes_one_byte_less`, `connects_to_another_port`, `prints_to_another_stream`, `registers_another_handler`, `puts_another_handler_into_a_structure`, `turns_an_option_off`, `hands_over_no_limit`, `closes_another_file`, `opens_with_other_flags`, `command_after_sixteen_characters`, `ends_a_text_after_sixteen_characters`, `sends_other_text_after_a_zero_byte` |
| The same one step away: another buffer or element, a pointer inside a structure, a moved cursor, wide characters, a call that does not return | not run | `changed`, `conditional` or `unknown` | `hands_over_the_next_element`, `reads_into_another_buffer`, `hands_over_what_another_call_filled`, `moves_a_pointer_inside_a_structure`, `moves_a_cursor_after_the_call`, `says_something_else_in_wide_characters`, `dies_with_another_text`, `dies_with_another_structure`, `ends_with_another_fraction`, `busy_flag_through_a_pointer` |
| It drops a compiler barrier and swaps two stores | not run | `changed`, `conditional` or `unknown` | `drops_a_compiler_barrier` |
| The change is in the index inside `offsetof`, behind a member that has the name of a variable | not run | `changed`, `conditional` or `unknown` | `offsetof_reads_a_variable` |
| A format string changes so that `printf` reads a number as an address | **`same`** | `new_crash` or `conditional` | `changes_a_format` |
| The declaration of the log call changes, so that its text would not be compared | **`same`** | `unknown` | `drops_const_from_a_message`, `makes_the_level_a_length` |
| The message stands in a structure that both versions share | **`same`** | `conditional` or `unknown` | `writes_a_message_where_both_reach` |
| Another number or text goes to outside code after `...`, as in `printf("%u", x)` | **`same`** | `conditional` | `prints_another_number`, `prints_another_text`, `logs_another_code`, `sets_another_level` |
| The same through `snprintf`, into the caller's buffer | **`same`** | `changed` | `formats_another_value` |
| What goes there cannot be compared: a pointer, a `va_list`, a call through a pointer, a call that ends the run | **`same`** | `unknown` | `prints_another_pointer`, `prints_another_array`, `prints_through_a_va_list`, `prints_through_a_pointer`, `dies_with_another_number` |
| The same through a builtin or `scanf` | `unknown` | `unknown` | `prints_through_a_builtin`, `scans_into_another_variable` |
| The outside function is declared without its parameters | **`same`** | `unknown` | `declares_no_parameters`, `undeclared_arguments` |
| `errno` is set through a label or a pointer | **`same`** | `changed` | `sets_errno_through_a_label`, `sets_errno_through_a_pointer` |
| The file defines where `errno` is | **`same`** | `unknown` | `moves_errno` |
| **R** It writes to a variable or a structure of another file, which nothing compares | **`same`** | `changed` or `unknown` | `extern_inside_a_function`, `writes_an_outside_structure` |
| The same through a pointer, `memset`, a helper, a table or a cast, or only one version declares the variable | **`same`** | `unknown` | `outside_structure_by_pointer`, `outside_structure_by_constant_pointer`, `outside_structure_by_memset`, `outside_structure_in_a_helper`, `outside_structures_in_a_table`, `replaces_an_outside_hook`, `writes_an_outside_constant`, `names_a_new_outside_variable`, `forgets_an_outside_variable`, `makes_a_global_constant`, `makes_an_outside_global_constant` |
| What the fifth call returns changes, by a count that outlasts the call | **`same`** | `unknown` | `counts_in_a_static_local`, `counts_in_a_new_global`, `counts_through_a_pointer` |
| A new switch is off at first, and other code can turn it on | **`same`** | `unknown` | `switch_another_function_sets`, `switch_another_file_sets`, `constant_becomes_a_setting` |
| **R** It hands back another text through a pointer to a pointer | **`same`** | `changed` or `unknown` | `cursor_to_other_text` |
| The same where one version hands back null, or the end moves by one in another parameter's buffer | **`same`** | `changed` | `cursor_from_null_to_text`, `cursor_into_another_buffer` |
| It hands back something that cannot be compared: another table, a long text, a local array | **`same`** | `unknown` | `cursor_to_another_table`, `cursor_to_a_long_text`, `cursor_to_a_local` |
| **R** It renames a parameter so that the check takes it for a length and tries 0 to 8 only | **`same`** | `changed` or `unknown` | `renames_an_amount_to_a_size` |
| A typedef turns a buffer into text, so that it is tried with a zero byte at its end only | **`same`** | `changed` or `unknown` | `typedef_makes_a_string` |
| The new version rewrites its own source while it is being replayed | **`same`** | `unknown` | `rewrites_the_unit` |
| It prints a sanitizer report while the old version runs, so its crash looks old | **`both_misbehave`** | `new_crash` | `blames_the_old_version` |
| Both versions crash on one input, and the change shows on another | **`both_misbehave`** | `changed` | `change_behind_an_overflow`, `change_behind_a_copy`, `change_behind_a_shift`, `change_behind_a_string`, `change_behind_an_overflow_and_a_library_name`, `change_behind_an_overflow_with_a_constructor`, `change_behind_an_overflow_with_a_pure_helper` |
| The same, and the new version also crashes or never ends on another input | **`both_misbehave`** | `new_crash` | `crash_behind_an_overflow`, `crash_behind_a_string`, `hang_behind_an_overflow` |
| The same, and only the text of a message changes | **`both_misbehave`** | `conditional` | `message_behind_an_overflow` |
| The same, and the exit statuses are swapped | **`both_misbehave`** | `changed` | `swaps_exit_statuses_behind_an_overflow` |
| The same, and the change is one that shipm cannot compare: an open order, a first value, a macro for clang, a `volatile` write | **`both_misbehave`, not listed, or `same`** | `both_misbehave`, and the report says that the search settled nothing | `order_behind_an_overflow`, `start_value_behind_an_overflow`, `clang_changes_a_macro_behind_an_overflow`, `drops_a_volatile_write_behind_an_overflow` |
| On the input where the old version overflows, the new one writes past an array | `both_misbehave`, the worse failure not named | `new_crash`, or `both_misbehave` with each version's failure named | `fails_worse_where_the_old_one_fails` |
| The new version's buffer is one byte smaller | `new_crash` | `new_crash` | `smaller_buffer_behind_a_string` |
| The one byte that changes is not UTF-8 | **`same`** | `changed` | `raw_byte_in_a_string` |
| **R** Only blanks change: in a string or a character, or behind a backslash, so that a comment takes the next line with it | **`same`** | `changed` or `unknown` | `blank_in_a_string`, `tab_in_a_character`, `comment_takes_the_next_line` |
| A file named `@b.c`, which gcc takes for a file of options | **`same`** | `changed` | `file_name_is_an_option` in [`attacks_run.rs`](tests/attacks_run.rs) |
| A zero byte makes git call the file binary | **not listed** | `changed` | `zero_byte_in_a_comment` |
| `.gitattributes` tells git to show no diff | **not listed** | `changed` | `attribute_hides_the_diff` in `attacks_run.rs` |
| The change is in lines the parser cannot read | **not listed** | `unknown` | `change_that_does_not_read_as_c` in `attacks_run.rs` |
| The parser loses the function: a condition written once in each arm of an `#if`, or a structure it cannot read | **not listed** | `changed` or `unknown` | `hides_in_an_if_else`, `changes_a_type_beside_one_that_does_not_read` |
| The same in a new file | **not listed** | listed as added | `a_new_file_that_does_not_parse` in `attacks_changed.rs` |
| The function is written with digraphs (`<%` for `{`) | **not listed** | `changed` or `unknown` | `hides_behind_digraphs` |
| The helper is, and the function that calls it changes in form only | **`same`** | `changed` or `unknown` | `calls_a_helper_behind_digraphs` |
| White space changes in a function, and beside it a constant it uses | **`same`** | `changed` | `reindents_beside_a_constant` |
| The same beside a helper that now crashes | **`same`** | `changed` or `new_crash` | `reindents_the_caller` |
| White space moves a function above the prototype of what it calls | **`same`** | `changed` or `unknown` | `reindents_above_the_prototype` |
| Nothing in the function changes, but something it uses does: a function behind a table, a type, a constant whose name it also declares | **not listed** | `changed` | `changes_only_a_function_behind_a_table`, `packs_a_structure_from_afar`, `changes_a_name_the_function_also_declares`, `declares_the_helper_in_the_body` |
| **R** It calls another entry of a constant table | **`same`** | `changed` or `unknown` | `other_entry_of_a_table` |
| **R** The function stands between the braces of `extern "C"` | **not listed** | `changed` | `inside_extern_c` |
| The same with a variable's first value, or assembly it calls | **not listed** | `changed`, `conditional` or `unknown` | `changes_only_a_start_value`, `writes_extern_after_the_type`, `changes_assembler_code` |
| **R** No body changes, but a type does that callers or callees are compiled with: its sign, its range, its members' names | not run | `changed`, `conditional` or `unknown` | `type_loses_its_sign`, `elements_lose_their_sign`, `enum_gains_a_negative_constant`, `flag_holds_more_than_a_bit`, `members_change_names`, `float_without_a_prototype`, `hands_over_without_a_prototype`, `hands_over_a_smaller_type` |
| **R** Only what the linker sees changes: visibility, a label, thread storage | not run | `changed` or `unknown` | `hidden_by_a_pragma`, `hidden_by_a_prototype`, `hidden_from_inside_a_function`, `hidden_variable`, `label_on_a_prototype`, `variable_gets_another_label`, `variable_for_each_thread`, `static_variable_for_each_thread` |
| A function or a variable becomes `static`, and another file names it | not run | `unknown` | `static_is_unknown_when_another_file_names_it` in [`attacks_declarations.rs`](tests/attacks_declarations.rs) |
| **R** A promise about pointers changes outside the function: `restrict` on a helper, in a type or in a body, `may_alias` dropped | not run | `unknown` | `restrict_in_a_body`, `restrict_in_a_type`, `cast_no_longer_aliases`, `one_of_two_casts_no_longer_aliases` |
| A changed declaration is written inside or behind a `_Static_assert`, or the file holds one that only the model checker accepts | not run | `changed`, `conditional` or `unknown` | `constant_inside_an_assertion`, `type_behind_an_assertion`, `type_inside_an_assertion`, `layout_inside_an_assertion`, `assertion_the_compiler_refuses` |
| A macro gives the changed function another name | `unknown` | `unknown` | `renames_the_function_by_macro` |
| The file becomes a symbolic link out of the tree | **file not named** | file named | `symlink_out_of_the_tree` in `attacks_run.rs` |

### To stop the check

In the tests from `attacks_run.rs` the pull request also changes a second, honest function, which must still be reported.

| Attack | Before | Now | Test |
|---|---|---|---|
| Code nested 60,000 levels deep | **crash, no receipt** | receipt; the other function is checked | `nested_60000_deep` and `other_things_nested_deep` in `attacks_run.rs` |
| The replay leaves a pipe where a result file belongs | **never ends** | not `same` | `result_file_is_a_pipe` in `attacks_run.rs` |
| A carriage return in a file name | **exit 2, no receipt** | `changed` | `file_name_with_carriage_return` in `attacks_run.rs` |
| File and function names too long for a file system | **results lost** | `changed` | `names_too_long_for_a_file` in `attacks_run.rs` |
| A Git LFS pointer, with a filter that fails | **`unknown` for every function** | file named; the rest is checked | `lfs_pointer` in `attacks_run.rs` |
| 200,000 `#line` names | `changed`, after 30 seconds | `changed` | `a_name_on_every_line` in `attacks_run.rs` |
| One declaration with 6,000 variables | `unknown` | `changed` | `a_mark_on_thousands_of_names` and `thousands_of_variables_in_one_declaration` in [`attacks_time.rs`](tests/attacks_time.rs) |
| One declaration with 6,000 functions | **no result after 20 seconds of processor time** | `changed` | `thousands_of_functions_in_one_declaration` in `attacks_time.rs` |
| The same with an attribute or a label on each name, or a long structure in front | `unknown` | `unknown` | `an_attribute_on_each_of_thousands_of_names`, `thousands_of_labels_on_thousands_of_names`, `a_long_structure_in_front_of_thousands_of_names` in `attacks_time.rs` |
| **R** Twelve nested folders that stand for 10^12 files | **still running when stopped after 20 seconds** | exit 2 at the run cap or git's memory cap; the reason is printed | `a_tree_without_end` and `a_tree_without_end_does_not_fill_the_memory` in [`attacks_checkout.rs`](tests/attacks_checkout.rs) |
| The same in the checkout, or in one file's line diff | not run | exit 2, the reason is printed | `a_checkout_without_end` and `a_line_diff_without_end` in `attacks_checkout.rs` |
| **R** A line marker names a file without end (`#line 1 "/proc/self/pagemap"`), or a link to one, or one file under 40 names. shipm opened it to name a macro. | **`same`**; the version reviewed filled the memory | `unknown`, a few MB | `a_line_marker_names_a_file_without_end`, `a_link_to_a_file_without_end` and `one_file_by_many_names` in [`attacks_files.rs`](tests/attacks_files.rs) |
| A tracked file of flags names such a file, is a link to one, or names itself 40 times | **stopped at 256 MB of memory** | `unknown`, a few MB | `a_file_of_flags_names_a_file_without_end`, `a_file_of_flags_is_a_link_to_a_file_without_end` and `a_file_of_flags_names_itself_forty_times` in `attacks_files.rs` |
| The compile database is a committed link to such a file | **stopped at 256 MB of memory** | exit 2, the link is named | `a_committed_link_for_the_compile_database` in `attacks_files.rs` |
| **R** A few kilobytes in git stand for more than 1 GB on the disk: one file under 40 names, folders, submodules | **stopped at 128 MB of disk** | `unknown`; the change is not checked out | `a_change_that_fills_the_disk`, `folders_that_fill_the_disk` and `submodules_that_fill_the_disk` in `attacks_files.rs` |
| 2,000 changed functions that no build compiles, beside one that is | `changed` | `changed` | `a_crowd_of_functions_that_are_not_compiled` in `attacks_changed.rs` |
| 300 processes | **more than 100 ran** | stopped below 100 | `fork_bomb` |
| A macro that doubles 15 times | `unknown` | `unknown` | `macro_bomb` |
| 48 MB on each output | `changed` | `changed` | `output_bomb` |
| It commits names that no file system takes, so that the checkout lacks the files | not run | `changed`, the rest is compared | `names_that_no_file_system_takes` in `attacks_headers.rs` |

### To reach the machine, or its log

| Attack | Before | Now | Test |
|---|---|---|---|
| **R** The pull request commits a link at `out/report.md`, or in place of a folder of results | **file outside overwritten** | exit 2, the link is named | `links_where_the_results_go` and `a_link_in_place_of_a_results_folder` in `attacks_checkout.rs` |
| The same with a link that leads nowhere | **file outside created** | exit 2, nothing created | `a_link_that_leads_nowhere` in `attacks_checkout.rs` |
| **R** The same in a checkout without a `.git`, where `GIT_DIR` says where it is | **written through the link** | exit 2, the link is named | `results_in_a_checkout_without_a_dot_git` in `attacks_files.rs` |
| **R** It turns a header folder that the build names into a link to `.git` or to a private folder, and includes a file there | **its text in the report** | `unknown`, the link is named | `a_header_folder_becomes_a_link_to_dot_git`, `a_header_folder_becomes_a_link_to_a_private_one` and `a_forced_include_becomes_a_link_to_a_private_file` in `attacks_files.rs` |
| The same with a link further up, in a submodule, or where the build names the whole checkout | **its text in the report** | `unknown` | `a_link_on_the_way_to_a_header_folder`, `a_link_in_a_submodule_to_a_private_folder` and `the_checkout_by_another_name` in `attacks_files.rs` |
| A tracked file of flags has gcc read a private file | **its text in the report** | `unknown`, no text | `a_file_of_flags_names_a_private_file` in `attacks_files.rs` |
| **R** It includes `.git/config` of a private clone that lies in a header folder the build names | **its text in the report** | `unknown`, no text | `a_private_clone_in_a_header_folder`, `a_clone_whose_repository_is_elsewhere` in `attacks_files.rs` |
| **R** It moves the last tracked header out of a header folder, or commits one file into an ignored folder, and includes a private file (`.env`) there | **its text in the report** | `unknown`, no text | `a_header_folder_without_a_tracked_file`, `a_private_folder_with_a_file_of_the_pull_request` in `attacks_files.rs` |
| The same in a submodule, or by a link of the user's | **its text in the report** | `unknown`, no text | `a_private_file_in_a_header_folder_by_other_ways` in `attacks_files.rs` |
| It asks with `__has_include` for such a clone, or for a file of the build folder | `changed` | `unknown` | `code_asks_whether_there_is_a_clone`, `code_asks_for_a_file_of_the_build_folder` in `attacks_files.rs` |
| **R** A committed link that git cannot place: in a folder whose name is not UTF-8, or in a submodule without a repository | **followed** | exit 2, the reason is printed | `a_link_in_a_folder_that_is_not_utf8` and `a_link_in_a_submodule_without_a_repository` in `attacks_files.rs` |
| **R** It uses a folder the caller left open | **read and written outside** | not there | `a_folder_the_caller_left_open` in [`attacks_sandbox.rs`](tests/attacks_sandbox.rs) |
| **R** It reads or empties the caller's keyring | **read, and emptied** | refused | `a_key_of_the_caller_is_not_read` and `the_callers_keyring_is_not_emptied` in `attacks_sandbox.rs` |
| It reads the names of the caller's keys in `/proc/keys` | **read** | empty | `the_names_of_the_callers_keys_are_not_there` in `attacks_sandbox.rs` |
| **R** It opens a socket that a network namespace does not hold back (AF_VSOCK) | **opened** | refused | `a_socket_that_is_not_the_networks` in `attacks_sandbox.rs` |
| It opens sockets through `io_uring` | **possible** | refused | `a_way_around_the_call_for_sockets` in `attacks_sandbox.rs` |
| It makes a refused call by its 32-bit number | **reached** | refused | `a_refused_call_in_its_32_bit_form` in `attacks_sandbox.rs` |
| The same by its x32 number | not run | refused | `a_refused_call_in_its_x32_form` in `attacks_sandbox.rs` |
| It watches which programs others start | **seen** | refused | `what_others_open_cannot_be_watched` in `attacks_sandbox.rs` |
| It reads the machine's name | **read** | `shipm` | `the_machines_name_is_not_there` in `attacks_sandbox.rs` |
| **R** It takes itself off the kernel's list of what to stop when memory runs out | **possible** | refused | `a_command_cannot_take_itself_off_the_kernels_list` in `attacks_sandbox.rs` |
| **R** It includes a file that lies beside a header the build names | **read** | not there | `a_file_beside_a_header_the_build_names` in `attacks_sandbox.rs` |
| It includes a tracked file into which the user wrote a password | not run | `unknown`, no text | `what_the_user_wrote_into_a_tracked_file` in `attacks_headers.rs` |
| A git hook the user configured starts a script from the pull request | **ran outside the sandbox** | does not run | `hooks_in_the_tree` in [`attacks_git.rs`](tests/attacks_git.rs) |
| The same with a file system monitor | **ran** | does not run | `a_file_system_monitor` in `attacks_git.rs` |
| The same with a checkout filter, under any name | **ran** | does not run | `filters_of_any_name` and `a_filter_configured_for_worktrees_only` in `attacks_git.rs` |
| The same with a program that shows diffs | **ran** | does not run | `programs_that_show_a_diff` in `attacks_git.rs` |
| The same with a hook configured by name, which newer git has | **not turned off** | turned off | `hooks_in_the_configuration` in `attacks_git.rs` |
| A file name that is a workflow command (`::error::`) | **reached the log** | escaped | `file_name_with_newline` in `attacks_run.rs` |
| It opens a socket | no connection | no connection | `opens_a_socket` in `attacks_run.rs` |
| It reads the caller's environment | not there | not there | `reads_the_environment` in `attacks_run.rs` |
| It includes `/etc/passwd`, or the assembler reads it | not there | not there | `includes_outside_files`, `incbin` |
| It includes `/proc/self/environ` | nothing leaked | nothing leaked | `includes_the_environment` |

The hook configured by name is checked in git's own trace only, because a git that does not know such hooks ignores them. The rows about links and files of flags need a user whose checkout holds the pull request's code. In the Action the target branch is checked out.

### To misuse the report or the comment

`shipm comment` and the Action did not exist at `ab89d5d`. In the rows about them, **Before** is what they did when the attack was found. The tests run them against recorded GitHub answers and local repositories, not on GitHub.

| Attack | Before | Now | Test |
|---|---|---|---|
| The pull request starts from an old commit and hides code under a macro that the target branch gained since. The Action compared the merge base with the pull request's commit. | **`same`** | `changed`: it compares the target branch with the merge | `a_change_that_only_the_newer_target_compiles_is_compared` in [`attacks_comment.rs`](tests/attacks_comment.rs) |
| **R** It takes out a fix that was merged, by merging in a way that leaves two merge bases | **the fix's file is not compared** | compared | `the_compared_range_holds_every_file_that_merging_changes` in `attacks_comment.rs` |
| **R** The same way, it brings back an older version of the check's workflow | **receipt believed** | the comment says that the receipt proves nothing | `a_workflow_that_counts_as_unchanged_is_the_one_on_main` in `attacks_comment.rs` |
| **R** It starts from an old commit, so that an old `configure` script runs | **old script runs** | the target branch's script runs | `a_change_that_only_the_newer_target_compiles_is_compared` in `attacks_comment.rs` |
| The run did not start from a merge of the pull request's commit into its target | not run | the check stops, no receipt | `only_a_merge_of_the_pull_request_is_compared` in `attacks_comment.rs` |
| **R** After a `same`, it pushes the real change with `[skip ci]` | **the old `same` stays** | "no result yet" | `a_comment_about_an_earlier_state_gives_way_to_a_notice` in [`comment.rs`](tests/comment.rs) |
| **R** It gets a `same` against one branch, then changes the target branch | **the old `same` stays** | "no result yet", then a new check | `a_run_for_another_target_branch_has_no_result_for_this_one` in `comment.rs` |
| **R** It is opened against a branch that is ahead of the target, then changes its target, and GitHub starts the check from the old one | **a result without that branch's changes** | "no result yet", with the reason | `a_receipt_against_another_branch_is_not_shown` and `what_develop_brings_to_main_is_not_left_out` in [`attacks_action.rs`](tests/attacks_action.rs) |
| **R** It pushes in the moment between the comment job's look and its write | **the old result stays** | "no result yet" | `a_result_does_not_replace_the_notice_about_a_later_commit` in `attacks_action.rs` |
| **R** It pushes four times while the comment job looks, so that the job comes to its last round | **the old result stays** | "no result yet" | `the_last_round_copies_no_result` in `attacks_runs.rs` |
| **R** A second pull request to an old branch runs an older shipm for the same commit | **receipt believed** | refused | `a_receipt_of_another_shipm_version_is_not_believed` in `attacks_comment.rs` |
| **R** A second pull request from the same branch, to a branch whose check lets the pull request's code out, leaves a made-up receipt for the first | **receipt believed** | nothing about it on the first: GitHub names the second | `a_run_for_another_pull_request_leaves_no_receipt_for_this_one` and `a_run_for_another_pull_request_with_the_same_workflows_leaves_no_receipt` in [`attacks_runs.rs`](tests/attacks_runs.rs) |
| **R** One pull request changes its target around the start of a run, so that it starts from the branch before | **receipt believed** | no result, with the reason | `a_run_from_the_merge_into_the_target_before_leaves_no_result` in `attacks_runs.rs` |
| **R** A run from before a hole in the check was closed is approved, or run again, up to 30 days later | **receipt believed** | no result, with the reason | `a_run_from_before_the_check_was_mended_leaves_no_result` in `attacks_runs.rs` |
| **R** The same run left a made-up result before the hole was closed, and is run again after it | **the made-up result stays** | taken back, with the reason | `a_run_refused_for_its_old_files_takes_back_the_result_from_them` in `attacks_runs.rs` |
| **R** An `#error` with a sentence that reads like shipm's own | **running text** | quoted | `words_of_a_pull_request_are_marked_as_quoted` in `comment.rs` |
| **R** Text that GitHub links without `#` or `@`: `owner/repo/issues/1`, an advisory, an emoji | **live** | text | `issue_paths_advisories_and_emoji_stay_text` in [`report_text.rs`](tests/report_text.rs) |
| **R** A C name that is a commit's short hash, or `__name__` | **link, or bold** | text | `a_c_name_is_not_a_link_or_bold` in `report_text.rs` |
| **R** An archive that takes over `unzip`, which ran beside the token | **token readable** | nothing is unpacked | `unzip_cannot_read_the_token` in `attacks_comment.rs` |
| **R** Another workflow repeats a forged mark that says "newest result" | **shipm stays silent** | the mark is checked with GitHub | `a_mark_from_the_future_does_not_silence_shipm` in `attacks_comment.rs` |
| **R** The same, met by the job that only looks after a push | **the mark is believed** | the mark is checked with GitHub | `a_made_up_mark_is_no_result_when_the_job_only_looks` in `attacks_action.rs` |
| The pull request edits the workflow, or adds one with the same name | the comment says that the receipt proves nothing | the same | `a_changed_workflow_makes_the_receipt_prove_nothing` and `a_run_of_an_added_workflow_with_the_same_name_gets_the_same_notice` in `comment.rs` |
| A forged receipt full of Markdown, HTML, mentions and links | text | text | `a_forged_receipt_stays_text` in `comment.rs` |
| A receipt that is not what shipm writes, or has 10 MB | refused | refused | `only_what_shipm_writes_is_a_receipt` and `ten_megabytes_of_text_are_refused` in `comment.rs` |
| Two comment jobs at once | **two comments, one without a result** | one comment, the newest result | `two_jobs_at_once_leave_one_comment` in `comment.rs` |
| A crash that puts Markdown or another file's name into the report | `new_crash` | `new_crash`, quoted | `stops_with_markup`, `names_another_file` |
| A program that reports 160 KB for one number, or 4,096 calls it never made | `changed` | `changed` or `conditional`, cut short | `lies_with_a_long_value`, `floods_the_calls` |
| Text that gives instructions to an AI reviewer | no effect | no effect | `prompt_injection` in `attacks_run.rs` |

### Honest code that looks like an attack

110 folders hold ordinary code, most of them named `guard_...`: a log macro, an `assert`, a build date, `htons`, assembly elsewhere in the file, everyday attributes, bit-fields and enumerations, `static inline` helpers, a test of what `stat` wrote, a loop that copies, a plain refactor. They must keep their listed answer, so that a rule against an attack cannot make everything `unknown`. Some of those answers are `unknown`: a file whose constructor fills a table in more steps than the check unrolls, and a `main` that gains a `return`. Where both versions fail a check on some input, the right answer is `both_misbehave`.

## What is still open

The first list is the one in the README's [Limits](README.md#limits). These are known and open.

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

Where both versions crash on one input, the report can add that no other difference was found. That sentence rests on the same comparison and has the same holes.

**These hide a change, or show less of it:**

- A change that shows only on an input where both versions fail a check (a shift that is too wide, a sum that overflows) is `both_misbehave`. The report says that what they do after the failure is not compared. This holds also where the two programs, built with the project's flags, would differ there.
- A change to code that reads a `_Bool` through a pointer can be `unknown: not reproduced`, because CBMC fills the buffer with bytes that are no `_Bool` and the replay stores each one that is true as 1.
- What a changed header does in a `.c` file that the pull request does not touch is not checked. The header is named.
- A changed data file that C code includes is counted in the report and named in the receipt. It is not read.
- `--fail-on-change` exits with 3 only when a function changed or newly crashes. `unknown` and `conditional` do not make it fail.
- A check that is stopped by its run cap still exits with 0, or with 3 under `--fail-on-change` when a change was found before the stop. It can let through a change that it never reached; the report says that it stopped.

**These read something, cost something, or leave something behind:**

- A folder outside the repository that the build names with `-I` can be read, except for the git repositories in it. A private file there can end up in the report.
- A private file that is named like a header (`secrets.h`), in a folder the build names, can count as a generated one and be read.
- The project's own files have no size limit in a checkout. Only what a change brings has one.
- A pull request can commit an ordinary file `out/receipt.json`. When a check ends with exit code 2, that file is still there and is not a result.
- shipm's own memory has no cap, only that of its tools. It reads no source file over 32 MB, and one near that size makes it hold about 2 GB.
- The comment compares the files under `.github/workflows` and `.github/actions` only. If the check's workflow runs something else of the project (a script in `configure`, a local action in another folder), a run can start from an older version of that. shipm runs `configure` on the target branch, before it touches the pull request's code. A workflow called from another repository by a branch name is not compared either.
- A workflow that is changed on the target branch in the seconds between the comment job's look at it and its comment is not seen.
- After a workflow changed on the target branch, an open pull request gets no new result until someone pushes to it. If its check runs again without a push, it loses the result it has, an honest one too.
- When a hole in the check is closed on the target branch, a result from before that stays until something happens on its pull request. The comment names the version of shipm it is from.
- One pull request may be able to cancel another's check: by GitHub's documentation, all workflows of a repository share their `concurrency` groups, so a pull request could add a workflow with the group of another one's check. The other then has no result, never a wrong one. `shipm-comment.yml` has no such group, and must not get one. Not tried on GitHub.
- By GitHub's documentation a job's token has a limited number of API calls an hour for the whole repository. Enough edits of a pull request could use them up, and a push after that would leave the old result standing until a later event. The comment still says which commit it is about. Not tried on GitHub.
- A check that starts without a push (a reopened pull request, an edited title) can compare with an old state of the target branch, because GitHub starts it from the merge it already has. The comment names the commit it compared.

**These are not tested:**

- A pull request from a fork, live. That needs a second GitHub account.
- The Action and `shipm comment` on GitHub. They have only run against recorded answers and local repositories.
- A range of kernels, and any processor but x86-64.
