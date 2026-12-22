//! Why something was not settled, with shipm's own words told apart from
//! what a tool or a pull request wrote.
//!
//! A receipt holds a reason as one string, and one that comes from outside
//! can hold any. So shipm's words are the ones listed here, and no others.

use super::inert::own_words;

/// The sentences shipm gives as a reason. `{}` stands for text that is not
/// shipm's, `{n}` for a number, `{rev}` for `base` or `head`, `{version}` for
/// `old` or `new`, `{names}` for C names joined with "or", `{value}` for one of
/// [`VALUES`], `{cut}` for one of [`CUT_SHORT`] and `{reason}` for a reason of
/// this list. The first that fits is taken, so a longer one stands before its
/// own beginning.
///
/// A reason that is missing here is shown as a quotation from end to end:
/// safe, but it does not read as shipm's.
pub const SENTENCES: &[&str] = &[
    "time cap",
    "run cap",
    "no build information",
    "no token change",
    "no difference up to unwind {n}",
    "no difference was found, but whether any input gets to the comparison was not settled",
    // What the real programs say of it.
    "no difference was found, but no run of the two real programs confirms it",
    "no difference was found, but no run of the two real programs confirms it: building the replay failed: {}",
    "no difference was found, but no run of the two real programs confirms it: building the replay took longer than {}",
    "no difference was found, but no run of the two real programs confirms it: both versions fail a check on an input \
     that the model checker finds no fault with",
    "no difference was found, but no run of the two real programs confirms it: what the programs do is not the same \
     from run to run",
    "no difference was found, but no run of the two real programs confirms it: neither version ended",
    "no difference was found, but no run of the two real programs confirms it: the sanitizer has no room for an \
     allocation as large as the input asks for",
    "no difference was found, but no run of the two real programs confirms it: built with the project's own flags, \
     neither program came to its end",
    "no difference was found, but no run of the two real programs confirms it: {cut}",
    "no difference was found, but on one input only one of the two real programs' runs was cut short: the sanitizer has no room for an allocation as large as the input asks for",
    "no difference was found, but on one input only one of the two real programs' runs was cut short: {cut}",
    "what the programs do is not the same from run to run",
    "no difference was found, but the two real programs did not get to run on every input",
    "built with the project's own flags and without a sanitizer, the two real programs differ on one input",
    "the two versions could not be built with the project's own flags: building the replay failed: {}",
    "the two versions could not be built with the project's own flags: building the replay took longer than {}",
    "the two real programs differ on one input, and running them again failed",
    "a variable of another file is all zeros when the real programs run, so a crash of one of them is not a finding",
    "shipm failed on it (a bug in shipm)",
    // A type or a declaration.
    "unsupported type: parameter {}: {}",
    "unsupported type: global {}: {}",
    "unsupported type: return type {}",
    "unsupported type: {}",
    "unsupported: outside function {} has no prototype",
    "unsupported: outside function {} returns {}",
    "unsupported: {}",
    "signature changed: a type it uses is defined differently in each version",
    "signature changed: {} became {}",
    "global {} has a different type in each version",
    "structure {} holds pointers, which shipm fills with arbitrary bytes, so a crash or a hang is not a finding",
    "outside function {} is declared differently in each version, so its calls cannot be compared",
    "no difference found, but a call to {} has an argument after the named ones that is not compared",
    "no difference found, but a call to {} hands over a va_list, whose arguments are not compared",
    // A change to what no input shows.
    "no difference found, but the file defines {}, which the compiler calls by itself, in another way",
    "no difference found, but {} runs before main and takes parameters, so it is handed the replay's inputs",
    "no difference found, but only one version tests whether parameter {n} is a null pointer, and no input has one",
    "no difference found, but the versions test in different ways whether parameter {n} is negative, and no input has \
     a negative length",
    "no difference found, but the versions use different texts of {n} characters or more, which no input holds and \
     which outside code is given in part",
    "no difference found, but the versions use different texts, and what is said before the program ends is not \
     compared",
    "no difference found, but the versions hand on different functions, and which one outside code gets is not \
     compared",
    "no difference found, but the versions compare with different numbers, and {n} is past the bounds of the check",
    // What outside code may write.
    "what outside code writes ({}) may make a difference, which no replay shows",
    "no difference found, but argument {n} of {} leads to another place in each version, which is not compared",
    "no difference found, but argument {n} of {} leads to more than the {n} bytes that outside code is taken to write",
    // After the two that go on with what it leads to: the first that fits is taken.
    "no difference found, but argument {n} of {} is not compared",
    "no difference found, but {} has more than the {n} bytes that outside code is taken to write",
    "no difference found, but {} may write through a pointer that its argument {n} leads to, which is not looked at",
    "no difference found, but {} may write through a pointer that the {version} version turns into something else, \
     which is not looked at",
    "no difference found, but {} may write to {}, which is not looked at",
    // Why the function was compared: what it reaches, after any other reason.
    "reaches {}, which changed, through {}",
    "uses {}, which changed",
    "uses a name before one of the versions declares it",
    "comes after a #pragma that changed",
    "carries an attribute that changed",
    "is declared inline in another way",
    "is declared in another way",
    "its code changed through a macro or a header",
    "its code changed where a check does not read it",
    // How other files see it.
    "no difference found, but {} is static in the {version} version only, and {} names it, so it may get another \
     definition",
    "no difference found, but each thread has its own {} in the {version} version only",
    "no difference found, but another definition of {} can take its place in the {version} version only",
    "no difference found, but the object file holds a definition of {} in the {version} version only",
    "no difference found, but the linker knows {} as {} in the old version and as {} in the new version",
    "no difference found, but to other libraries {} has the visibility {} in the old version and {} in the new \
     version",
    "no difference found, but to other files what {} returns is {} in the old version and {} in the new version",
    "no difference found, but to other files parameter {n} of {} is {} in the old version and {} in the new \
     version",
    "no difference found, but to other files {} is {} in the old version and {} in the new version",
    "no difference found, but what other files see of {} could not be found out: {}",
    "no difference found, but {} says {} in the {version} version where the other does not, a promise about \
     pointers that only the optimizer builds on",
    // What a comparison cannot see of such a change.
    "no difference while {} starts with the same value in both versions, but its initial value may not be the same",
    "assembler code outside every function changed, and it names {}, which this function reaches",
    "the definition of {} does not read as C to shipm, so what it does is not known",
    // How a run ends, and what the bounds keep from being compared.
    "nothing was compared: no input gets through both versions within the bounds (loops unwound up to {n} times)",
    "nothing was compared: no input gets through both versions within the bounds (loops unwound up to {n} times, {n} \
     answers per outside function)",
    "nothing was compared: no input gets through both versions within the bounds ({n} answers per outside function)",
    "nothing was compared: no input gets through both versions",
    // What came of the search behind a crash both versions share.
    "no other difference was found within the bounds on inputs where the old version fails no check",
    "nothing was compared: no input within the bounds gets through both versions without failing a check",
    "the search for another difference ran out of time",
    "the search for another difference settled nothing: {reason}",
    "both versions fail on the inputs left too",
    // What the comparison leaves out.
    "the code keeps the compiler from moving reads and writes across an asm with a memory clobber, and in which order \
     another thread sees them is not compared",
    "argument {n} of {} may lead to something else in the new version, and no replay shows whether it does",
    "what follows a zero byte inside a string changed, and is not compared",
    "{} is only tried as the end of the text the cursor before it goes through, never as its start",
    "both versions can point {} at something outside every buffer, which is not compared",
    "{} may be changed by the {version} version, and what is in it afterwards is not compared",
    "{} can hold another value than its first one in the {version} version, and only that one is tried",
    "outside function {} is declared without its parameters, so what it is given is not compared",
    "{} is used under another name or in a table of functions",
    "the file defines {}, which errno is read through",
    "a cleanup attribute, which the model checker ignores, runs code at the end of a scope",
    "the code uses {}: each read and write of a volatile or an atomic object can be seen from outside, and those are \
     not compared",
    "the code calls {}, whose result the model checker does not work out as gcc does",
    "the new version passes a bound of the check, and its replay was cut short: {cut}",
    "the new version passes a bound of the check, and its replay failed: {}",
    // Code that the compiler and the model checker read differently.
    "the linked program does not hold the harness",
    "the code redirects a call the harness makes to {}, so the comparison cannot be trusted",
    "{} contains an assumption in the {version} version, which hides paths from the model checker",
    "the code defines a function that links as {}, a name shipm did not give it, so calls meant for other code could \
     reach it",
    "{} contains inline assembly in the {version} version, which the model checker leaves out",
    "{} is defined in this file in the {version} version only, and the {version} version uses one from outside it",
    "{} is declared const or pure in the {version} version and may change something, so the compiler may leave out \
     calls to it that the model checker makes",
    "{} is declared const or pure in the {version} version only, so the compiler may leave out calls to it that the \
     model checker makes",
    "{} is declared weak and not defined in this file, and the model checker cannot see that it may be missing",
    "{} is an alias of something else in this file, and shipm does not follow what that uses",
    "#pragma redefine_extname gives {} another name when the program is linked, which the model checker does not read",
    "#pragma STDC FLOAT_CONST_DECIMAL64 is in the code, which the model checker does not read",
    "a .symver line in assembly picks the version of {} the program links to, which the model checker does not read",
    "the two versions link {} by different names (an assembler label)",
    "{} carries the attribute {}, which changes what the code means or does, and the model checker does not read it",
    "{} carries the attribute {}, a promise the compiler builds on and the model checker does not see",
    "{} carries the attribute {}, which shipm does not know, so the real program may do something else than the model",
    "{} uses {}, whose value depends on attributes the model checker does not read",
    "{} is declared inline in a way that leaves no definition of it in the object file, so another file's definition \
     may be the one that runs",
    "the code uses the name {}, and names with shipm_ in them belong to the check",
    "the file holds assembly outside its functions, which the model checker leaves out",
    "assembly in the code defines a symbol or changes the section, which acts even where it never runs, and the model \
     checker leaves it out",
    "a macro in the code prints a #{} line, which the compiler and the model checker read differently",
    "a #ident line in the code holds an escape, which can write assembly",
    "the code holds the text CPROVER, written out or in escapes: with the model checker's own names it can hide paths \
     and turn checks off",
    "the preprocessed code holds a backslash outside a string, which the compiler and the model checker read \
     differently",
    "the code sets a structure's byte order (scalar_storage_order), which the model checker does not read",
    "the code picks a function when the program starts (ifunc), which the model checker does not do",
    "the code lays a structure out as another compiler does (ms_struct), which the model checker does not read",
    "the text of the attribute {} in the code can write assembly",
    "the code puts something in the section {}, which runs before main, and the model checker does not run it",
    "the code sets the compiler option {}, which can change what it computes, and the model checker does not read it",
    // A type the two take for something else.
    "the types it uses could not be measured: {}",
    "the code computes with complex numbers, which the model checker does in another way",
    "the compiler and the model checker read {} differently: its size is {n} to the compiler",
    "the compiler and the model checker read {} differently: its alignment is {n} to the compiler",
    "the compiler and the model checker read {} differently: it is another kind of type",
    "the compiler and the model checker read {} differently: only one of them takes it for signed",
    "the compiler and the model checker read {} differently: it does not hold the same numbers",
    "the compiler and the model checker read {} differently: it does not have the same number of digits",
    "the compiler and the model checker read {} differently: it is not computed in the same type",
    "the compiler and the model checker read {} differently: it is {n} to the compiler",
    "the compiler and the model checker read {} differently: its member {} is at byte {n} to the compiler",
    "the compiler and the model checker read {} differently: the size of its member {} is {n} to the compiler",
    "the compiler and the model checker read {} differently: its member {} is not computed in the same type",
    "the compiler and the model checker read {} differently: its bit-field {} is not in the same place",
    "main may end without a return statement, which returns 0 from main only, and the check runs it under another \
     name: end it with return 0;",
    "a constructor in the code, which runs before main, ends the program or loops past the unwind bound, so the model \
     checker never reaches the function",
    // Expressions the two read differently, and what a file asks about others.
    "the code sets a range of elements at once ([0 ... 3] = 6), and the model checker sets the first one only",
    "a string or character holds an escape that is not ISO C, or an octal one with a digit behind it, which the model \
     checker reads as other characters",
    "the code holds a wide or Unicode string or character that the model checker reads as other characters or gives \
     another type",
    "a number in the code has a suffix or a digit separator that the model checker does not read",
    "the code chooses by a type with _Generic, and the compiler and the model checker give some expressions different \
     types",
    "the code takes the size or the type of an expression that holds a ?:, a comma or a side effect, which the \
     compiler and the model checker read differently",
    "the code compares the types of functions or of computed values (__builtin_types_compatible_p), which the \
     compiler and the model checker do differently",
    "the code asks the compiler what is a constant (__builtin_constant_p), which the model checker answers \
     differently",
    "the code computes with complex numbers, which the model checker does differently",
    "the length of an array parameter has a side effect, which the model checker leaves out",
    "the code takes the size or the alignment of a function, 1 to the compiler and 8 to the model checker",
    "the initial value of a variable uses a pointer as a number, which depends on where the machine puts things and \
     not on the inputs alone",
    "the initial value of a variable reads the bytes of a pointer, which depend on where the machine puts things and \
     not on the inputs alone",
    "the initial value of a variable computes with a pointer to a function, which the compiler and the model checker \
     do differently",
    "the initial value of a variable casts a vector to a type of another shape, which the compiler and the model \
     checker do differently",
    "the code nests sizeof, typeof and the like deeper than shipm reads",
    "the code asks with __has_include for a file by a name shipm cannot read, so a real build may find what the check \
     does not",
    "the code asks with __has_include for {}, which is neither in the commit nor a system header here, so a real \
     build may find what the check does not",
    "the compiler does not accept the preprocessed code: {}",
    "the compiler took longer than {n} s to read the code",
    "the compiler has more to say about the code than shipm reads",
    "the compiler names a place in the code that shipm cannot find",
    "{} uses a pointer as a number, which depends on where the machine puts things and not on the inputs alone",
    "{} reads the bytes of a pointer, which depend on where the machine puts things and not on the inputs alone",
    "{} computes with a pointer to a function, which the compiler and the model checker do differently",
    "{} casts a vector to a type of another shape, which the compiler and the model checker do differently",
    // An expression whose parts C does not order.
    "{} uses what a pointer leads to beside a call of {}, which can change it, and C leaves open which comes first",
    "{} changes what a pointer leads to beside a call of {}, which can use it, and C leaves open which comes first",
    "{} changes what a pointer leads to and uses what may be the same place in one expression, and C leaves open which \
     comes first",
    "{} uses {} beside a call of {}, which can change it, and C leaves open which comes first",
    "{} changes {} beside a call of {}, which can use it, and C leaves open which comes first",
    "{} changes {} and uses it again in one expression, and C leaves open which comes first",
    "{} calls {} twice in one expression, each can change what the other uses, and C leaves open which comes first",
    "{} calls {} twice in one expression, each can change {}, and C leaves open which comes first",
    "{} calls {} and {} in one expression, one can change what the other uses, and C leaves open which comes first",
    "{} calls {} and {} in one expression, one can change {}, and C leaves open which comes first",
    "cbmc does not list {}",
    "cbmc listed no symbols",
    "cbmc failed: {}",
    "the code sets the machine option {}, which can change what it computes, and the model checker does not read it",
    "the code sets the machine option {}, which stands for the machine the build runs on, so what it compiles is not \
     fixed",
    "the code sets the machine option {}, which shipm does not know, so what is compiled may not be what a check sees",
    "the code puts so many attributes, labels or pragmas on so many names that shipm does not read them all",
    "a declaration in it gives so many names one long type that shipm does not read it",
    "the enums of the file are too many to write out for the model checker",
    "a #pragma GCC target or optimize changes macros in a real build only, and the code comes out different with them",
    // The build's flags and its compiler.
    "no difference found, but {reason}",
    "the build compiles with {}, which is not the gcc shipm reads the code as: macros, type sizes and the sign of char \
     can differ",
    "the compile database compiles the file in {n} ways and only the first was compared; in another (with {}), {reason}",
    "the compile database compiles the file in {n} ways and only the first was compared; in another (without {}), \
     {reason}",
    "the compile database compiles the file in {n} ways and only the first was compared; in another, {reason}",
    "its code is not the code that was compared",
    "the run cap came before it was read",
    "the build uses {}, which changes what the code means or does, and a check works without it",
    "the build uses {}, which stands for the machine the build runs on, so what it compiles is not fixed",
    "the build uses {}, which shipm does not know, so what the build compiles may not be what a check sees",
    "a file of flags that git tracks names {}, which git does not track, and shipm does not read it",
    "the build's flags {} do not work here: {}",
    "with the build's flags {}: {reason}",
    "which code is compiled depends on {value} (through {}), which is not the same in a check as in a real build",
    "which code is compiled depends on {value}, which is not the same in a check as in a real build",
    "the behaviour depends on {value} (through {}), which is not the same in a check as in a real build",
    "the behaviour depends on {value}, which is not the same in a check as in a real build",
    "printing the macro definitions changes the code",
    "the parser stopped",
    "preprocessing stopped",
    "preprocessing {} as the build does stopped",
    "the change can take {n} MB on the disk, and a check writes at most {n} MB of one",
    "the build reads through the symbolic link {}, which git tracks, and shipm does not follow it: name what it leads \
     to instead",
    "the build reads the folder {}, and shipm does not: it holds more than {n} files, too many to look for git \
     repositories in",
    "the build reads the folder {}, and shipm does not: a folder in it cannot be listed, and could hold a git repository",
    "the build reads the folder {}, and shipm does not: it is a git repository's own",
    "the folders the build reads in the checkout hold more than {n} files",
    "the headers in the folders the build reads in the checkout take more than {n} MB",
    "the build reads folders that hold more than {n} git repositories, and shipm does not",
    "the revision has a file {} of its own, and the build writes over it",
    "git tracks {}, the checkout has it changed, and shipm cannot tell what a build of this revision reads there",
    "the build reads through the symbolic link {}, and shipm does not follow it, because it cannot tell whether git \
     tracks it",
    // The preprocessor.
    "not found in the {rev} revision after preprocessing",
    "preprocessing {} failed: {}\n(of a header the build names by its file, the folder is not there to read unless -I \
     names it)",
    "preprocessing {} failed: {}",
    "preprocessing {} took longer than {n} s",
    "preprocessing {} gave more than {n} MB",
    "preprocessing {}: {}",
    "with other values for __LINE__, __DATE__, __TIME__, __TIMESTAMP__ and __FILE__: {reason}",
    "the second preprocessing of {} stopped",
    "{} gets {} in one call and something else in another, and a check cannot tell the two apart: {} has another \
     value in a real build",
    // CBMC and the replay.
    "goto-cc failed: {}",
    "goto-instrument failed: {}",
    "cbmc exited with {}: {}",
    "cbmc reported no results: {}",
    "cbmc reported no results",
    "cbmc left {} undecided",
    "replay failed: building the replay failed: {}",
    "replay failed: building the replay took longer than {}",
    "replay failed: {}",
    "running {} in the sandbox: {}",
    "making a work folder: {}",
    "{} printed more than {n} MB",
    // After "not reproduced: ".
    "the function takes no input",
    "{n} more",
    // A whole file.
    "git writes it to disk with other text than it stores ({}), so a function changed there may not be listed",
    "git writes it to disk with other text than it stores ({})",
    "its attributes could not be read: {}, so a function changed there may not be listed",
    "its attributes could not be read: {}",
    "a changed attributes file; it changes what git writes to disk for no C file or header here",
    "a changed attributes file; it changes what git writes to disk for {} and {n} more, which was not checked",
    "a changed attributes file; it changes what git writes to disk for {}, which was not checked",
    "a changed attributes file; its attributes could not be read: {}",
    "a changed build file; both versions were read with the flags and generated headers the check was given, and what \
     this change does to those was not checked",
    "a changed symbolic link; what it leads to, which can be a whole folder, was not looked at",
    "a changed submodule; the files it brings were not looked at",
    "no function in it changed; a change outside them (a macro, a global variable, a type, a comment) is not followed \
     into other files",
    "a symbolic link in the {rev} revision, not a file of C code",
    "a submodule in the {rev} revision, not a file of C code",
    "a Git LFS pointer in the {rev} revision, not C code",
    "its name is not UTF-8",
    "larger than {n} MB",
    "reading the {rev} revision: {}",
    "reading it as C took longer than {n} s",
    "{reason}; {} and {n} more changed and no function of this file uses it; what other files do with it is not checked",
    "{reason}; {} changed and no function of this file uses it; what other files do with it is not checked",
    "{} and {n} more changed and no function of this file uses it; what other files do with it is not checked",
    "{} changed and no function of this file uses it; what other files do with it is not checked",
    "{reason}; {} and {n} more became static or stopped being so, and no other file that git tracks names it",
    "{reason}; {} became static or stopped being so, and no other file that git tracks names it",
    "{} and {n} more became static or stopped being so, and no other file that git tracks names it",
    "{} became static or stopped being so, and no other file that git tracks names it",
    "{reason}; a function changed only through a macro or a header is not listed",
    "its brackets do not pair up once it is preprocessed",
    "assembler code outside every function changed, and what it changes is not checked",
    "line {n} of the {rev} revision does not read as C, and nothing the compiler sees comes from it, so a change there \
     may not be checked",
    "line {n} of the {rev} revision does not read as C, so a function changed there is not listed",
    "lines {n} to {n} of the {rev} revision do not read as C, so a function changed there is not listed",
];

/// What the code depends on that is not the same in a build.
const VALUES: &[&str] = &[
    "the text of a ctype.h macro",
    "a macro that the build's flags together changes",
    "a macro that the build's {} changes",
    "how a * b + c is rounded (the build's flags together can do it in one step)",
    "how a * b + c is rounded (the build's {} can do it in one step)",
    "how a * b + c is rounded (the code's own optimize and target options can do it in one step)",
    "the precision of long double",
    "the precision of a 16-bit float",
    "the size of a type with the attribute mode",
    "the word {} (a name, not a keyword, in the build's ISO C)",
    "{names} (the build's flags together)",
    "{names} (the build's {})",
];

/// What cut a replay short. A program can report a problem in these words
/// itself: it then says no more than that its own run was cut short.
const CUT_SHORT: &[&str] = &[
    "memory cap of {n} MB reached",
    "stopped before the end ({})",
    "the function was not called within {}",
    "the program failed before it called the function: {}",
    "a result that cannot be read",
    "a call that cannot be read",
    "the function's time cap",
];

/// `reason` in Markdown, where `code` quotes what is not shipm's.
pub fn reason(text: &str, code: &dyn Fn(&str) -> String) -> String {
    joined(text, code).unwrap_or_else(|| or_quoted(SENTENCES, text, code)).markdown
}

/// `text` as sentences with "; " between them: "time cap; no difference up to
/// unwind 8; uses LIMIT, which changed". After a tool's text the next words
/// can be the tool's, so nothing is read as shipm's there.
fn joined(text: &str, code: &dyn Fn(&str) -> String) -> Option<Said> {
    let (before, last) = text.rsplit_once("; ")?;
    let last = one_of(SENTENCES, last, code)?;
    let before = joined(before, code).or_else(|| one_of(SENTENCES, before, code))?;
    let markdown = format!("{}; {}", before.markdown, last.markdown);
    (!before.ends_quoted).then_some(Said { markdown, ..last })
}

/// A text read as one of shipm's sentences.
struct Said {
    markdown: String,
    /// It ends in text that is not shipm's.
    ends_quoted: bool,
}

/// The first of `sentences` that `text` is.
fn one_of(sentences: &[&str], text: &str, code: &dyn Fn(&str) -> String) -> Option<Said> {
    sentences.iter().find_map(|s| fill(s, text, code))
}

fn or_quoted(sentences: &[&str], text: &str, code: &dyn Fn(&str) -> String) -> Said {
    one_of(sentences, text, code).unwrap_or_else(|| Said { markdown: code(text), ends_quoted: true })
}

/// `text` as `sentence` with its places filled, on one line, if it is that.
fn fill(sentence: &str, text: &str, code: &dyn Fn(&str) -> String) -> Option<Said> {
    let Some((words, rest)) = sentence.split_once('{') else {
        return (sentence == text)
            .then(|| Said { markdown: own_words(&sentence.replace('\n', " ")), ends_quoted: false });
    };
    let (kind, after) = rest.split_once('}')?;
    let text = text.strip_prefix(words)?;
    // The words up to the next place end what stands in this one.
    let next = after.split_once('{').map_or(after, |(words, _)| words);
    let end = match next {
        "" => text.len(),
        _ if next.len() == after.len() => text.strip_suffix(next)?.len(),
        _ => text.find(next)?,
    };
    let (held, left) = text.split_at(end);
    let own = |is_one: bool| is_one.then(|| Said { markdown: held.to_string(), ends_quoted: false });
    let quoted = |markdown: String| Some(Said { markdown, ends_quoted: true });
    let held = match kind {
        _ if held.is_empty() => None,
        "n" => own(is_number(held)),
        "rev" => own(["base", "head"].contains(&held)),
        "version" => own(["old", "new"].contains(&held)),
        "names" => quoted(held.split(" or ").map(code).collect::<Vec<_>>().join(" or ")),
        "value" => Some(or_quoted(VALUES, held, code)),
        "cut" => Some(or_quoted(CUT_SHORT, held, code)),
        "reason" => Some(or_quoted(SENTENCES, held, code)),
        _ => quoted(code(held)),
    }?;
    let rest = match after {
        "" => Said { markdown: String::new(), ends_quoted: held.ends_quoted },
        _ => fill(after, left, code)?,
    };
    Some(Said {
        markdown: format!("{}{}{}", own_words(words), held.markdown, rest.markdown),
        ends_quoted: rest.ends_quoted,
    })
}

/// Digits, and too few of them for a commit's short hash.
pub fn is_number(text: &str) -> bool {
    (1..7).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}
