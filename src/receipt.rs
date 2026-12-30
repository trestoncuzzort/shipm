//! The receipt: everything a check found, in a form a machine reads and a
//! second run reproduces byte for byte. It holds no time, no absolute path,
//! no user or host name; keys are sorted.

use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::harness::Bounds;
use crate::model::Outcome;
use crate::tools::PINNED_CBMC;

pub const SCHEMA: &str = "shipm.receipt/2";

/// The largest receipt read from outside: `shipm comment` gets it from a run
/// that had a stranger's code on the same machine.
pub const MAX_UNTRUSTED: usize = 5 << 20;

/// Why a changed file was not checked, or a function not compared, for which
/// the run had no time left.
pub const RUN_CAP: &str = "run cap";

/// What a "same" in this receipt does not cover. Every receipt lists them,
/// so nobody reads more into an outcome than was checked.
pub const LIMITS: &[&str] = &[
    "Only the .c files the range touches are read, as the compiler sees them with the check's flags, and a function there is compared when its own code differs or when something it reaches in the same file and its headers does: a macro, a function it calls, a global variable or its initial value, a type, an enumeration constant. A static function that nothing there can call is not. A changed header is named in the report; what it changes in other .c files is not checked.",
    "Generated headers are read from the checkout shipm runs in, the same for both versions: untracked files ending in .h, .hh, .hpp, .hxx, .inc, .inl, .def, .ipp, .tcc or .tpp, in a folder the build names, beside files the base revision tracks or in a folder it tracks nothing in. The code can read a private one (secrets.h). Code that includes another untracked file, or a committed one that is untracked or changed in the checkout, is unknown; but a changed header is read as it is there when the range leaves it and the build files alone and the checkout's commit has the same file. #import can skip one of two equal committed headers. A build can still lead to a wrong same: by writing over a compared .c file, removing a header under --assume-unchanged or --skip-worktree, or making one with a changed generator not named like a build file (tools/gen.sh).",
    "__LINE__ is 0, and __DATE__, __TIME__ and __TIMESTAMP__ are fixed, in both versions, so moving code is not a change. A function that does more with one of them, or with __FILE__, than hand it to outside code is unknown, and so is one whose code the preprocessor chooses by it; a macro that makes names from __LINE__ may then not compile, which is unknown.",
    "The code is read as gcc compiles it for x86-64 without optimization, with the build's header, macro and language flags. A function whose code comes out different under the build's other flags (-O2, -fPIC, -march=) is unknown, and so is every function of a file whose build uses a flag that changes what code means, or one shipm does not know. When the build names another compiler, finding no difference is unknown; a cc or gcc that is not on this machine is taken for the gcc used here. A file the compile database lists more than once is checked as its first entry compiles it; finding no difference is unknown unless every other entry gives the same code.",
    "Every changed path is in this receipt, a renamed .c file by its new name. A changed file that is no .c file and no header by its name is not read, also when C code includes it (a table under another ending); the report counts such files. What a submodule or a symbolic link leads to is not looked at.",
    "How a change to the build changes the flags is not checked: both versions are read with the flags and generated headers the check was given. A changed file is named in the report when its name is one a build system uses (CMakeLists.txt, Makefile, configure.ac, meson.build and others); a flag that comes from any other file goes unmentioned.",
    "A file that a git attribute rewrites on checkout (working-tree-encoding, filter, or ident where the file holds an Id keyword) is never the same, and is named; so is a changed .gitattributes. Line endings are not looked at, and neither is a header that a filter rewrites, or what git archive writes.",
    "Each pointer parameter points to its own buffer of buf_len elements: never NULL, never shared with another parameter.",
    "A pointer to a pointer is a cursor that starts at the front of its own buffer; a pointer right after it with the same element type points into that buffer, as its end, never before the cursor: unless its name says so (end, limit, last, stop, max and the like), finding no difference is unknown.",
    "Where a cursor ends is compared: in its buffer, in that of another parameter, or null. Anywhere else, a char one is compared by the text there, up to its zero byte, and what follows that is not seen; a text without one in its first 16 characters is unknown, and so is a place of any other type, when both versions end at one.",
    "A plain char buffer ends with a zero byte (a C string), unless an end pointer bounds it.",
    "An integer parameter that both versions name like a length (n, or a name ending in len, length, size, count, cap, capacity, bytes or sz) is at most buf_len when the function has a buffer, and at least 0 when its type is signed: a negative length is not tried, so a change in how one is handled is not seen.",
    "A structure or union passed by value holds arbitrary bytes; a pointer inside it points nowhere real, so when there is one a crash or a hang is unknown, not a finding. Structures behind pointers and returned structures are not supported.",
    "A function whose return or parameter types change (qualifiers aside), or that uses a type or a global variable defined differently in each version, is unknown.",
    "Code that the compiler and the model checker read differently is unknown: inline assembly the function reaches, assembly outside functions or that defines symbols, the model checker's own names, a weak name or an alias the function uses, ifunc, a section that runs before main, attributes and pragmas for byte order, layout or fast-math, a const or pure function that changes something, and any other attribute that shipm does not know to leave the comparison right (constructor, naked, weak, assume, or one it has never heard of), on the function or on anything of its file it reaches. So is a function that inline without static or extern leaves to another file's definition, and what reaches one. So is code that uses names with shipm_ in them, which belong to the check.",
    "An expression whose result depends on an order that C leaves open is unknown when no difference is found: a call beside a variable it changes (left - take()), two calls of which one changes what the other uses, i = i++. A function of another file counts as changing every global variable that is not static and what its pointer arguments lead to, numbers behind const aside, and no static variable. A store through a pointer beside a ++ through another (s->buf[s->n++] = c) is taken to come last, as gcc and the model checker both have it.",
    "A function or a constant that only one version defines in the file, while the other uses one from outside it, is unknown.",
    "Constructors run before the function in both programs. When one ends the program or loops past the unwind bound, every function of its file is unknown.",
    "Global variables start from any value their type holds, the same in both versions, so a finding can start from one the program never gives them; the report says which. Afterwards they are compared as bytes. One that only one version has, or that is const in only one, starts from its initial value: a function that reads it is unknown when other code can change it, and so is one that may change it.",
    "A global variable that can change starts from the same value, any it can hold, in both versions: a function that reaches one whose initial value may have changed is unknown when nothing else in it differs.",
    "errno is compared like a global variable when either version's file uses it: it starts from one value, any value, in both, and a call to outside code may change it, alike in both. When neither file uses it, it is not compared.",
    "Global variables defined in no version and not comparable (pointers, structures), or declared inside a function, are shared by both copies, and a function that may change one is unknown: it assigns to it, or takes its address and writes through some pointer.",
    "Static local variables start from their initial values, so what a later call does is not tried: a function that may change one is unknown when no difference is found.",
    "Code outside both versions is replaced by stand-ins that return the same answer to both copies. Before a function is the same they also write: each call leaves the same new content, or what was there before, in every object that one of its pointer arguments, or one of an earlier call's, leads into (all of the object, not only from the pointer on), in every compared global variable and in errno. A difference that needs such a write is unknown, never a finding.",
    "It is assumed that outside code writes nothing behind a const (unless only one version declares it so), nothing in a variable or a buffer that no call was handed, a pointer parameter's own buffer included; and that snprintf, read and the like write their buffer as the C library does. A function is unknown when no difference is found and outside code could write what the stand-ins do not: behind a pointer inside something it is handed (char **, a structure with a pointer in it), behind a pointer that the code turns into a number or another type, in a global variable that is not compared (stdin, stdout and stderr aside), in more than 1024 bytes of one object, or at another place in each version.",
    "A finding is replayed first against the real C library with no stand-ins, when the code links without them; only what needs a stand-in's answer is conditional.",
    "Calls to outside code are compared in order, with their integer, floating-point and const char * arguments, those after ... included, where a char * is text too, and with what the compared global variables hold when the call is made, static ones and errno among them, what the buffers behind the parameters hold and where cursors stand then, and what any other argument leads to; a difference in order is not told apart from a difference in arguments. A function is never the same when it hands an outside function a va_list, or after ... anything but an integer, a float, a double or text (another pointer, a structure, a long double), or anything at all after ... in a call that does not return, a call through a pointer, or a call to a function declared with an assembler label; nor when it hands arguments to a function declared with empty parentheses.",
    "A const char * argument of an outside call is compared by its characters, up to its zero byte, the end of its object, or the length that is the next argument (an integer named like a length, or a size_t). What follows a zero byte is not seen; when that changed in a string literal, no difference is unknown. Of text that a C library function such as snprintf wrote, only which call wrote it and where in it the argument starts are compared.",
    "Any other pointer given to an outside call is compared by whether it is null, the variable, function or parameter's buffer it leads into and how far, and the bytes there: as many as the lengths after it say, or all of the object. A structure is compared by its bytes. A pointer among the bytes is compared the same way, but not what a pointer behind it leads to. An object without such a name (a local variable, a constant, memory from malloc) is told only by what it holds, how far into it the pointer is, and which earlier call got it. A finding shows at most 128 bytes, or one element where no length is given; a difference only the model sees is unknown.",
    "A local variable handed over before it was set holds one fixed pattern in both versions, so what such memory held before is not seen.",
    "A version's run ends at exit, _exit, _Exit, quick_exit, abort, their __builtin_ forms, __builtin_trap, __builtin_unreachable, a failed assert, and a call to an outside function that version declares not to return (noreturn, such as die()). An input on which only one version ends that way is a finding, and so is one on which both do but by another function, with another exit status or other arguments handed to die(), after other outside calls, or (at exit, quick_exit and die()) with other values in the compared global variables or the parameters' buffers. What die() is handed is compared as in any outside call. An assert's condition, and what those hold where nothing of the program runs any more (_exit, abort, a failed assert), are not compared.",
    "A function that reaches a volatile or an atomic object, or an atomic operation or fence of gcc's, or an asm with a memory clobber, is unknown when no difference is found: each read and write of such an object can be seen from outside, and those are not compared. What another thread or a signal handler sees in any other variable while the function runs is not looked at.",
    "The C library's functions are taken to do what the C standard says in the \"C\" locale, which a program is in until it calls setlocale; calls to malloc, calloc, realloc and strdup may fail. Where the standard leaves a result open (which nonzero number isalpha and the like give, which number below or above zero strcmp, strncmp, strcasecmp, strncasecmp and memcmp give), any is tried, the same one for the same characters in both versions. A function that calls signbit, __builtin_powi, __builtin_object_size or a __builtin___..._chk copy is unknown when no difference is found.",
    "A version still running after 10 s of replay, where the other one ended, counts as one that never ends; on a slow machine it may only be slow. Loops that pass the unwind bound are looked at this way on one input each, and a loop is not replayed past the calls a stand-in answers (max_calls).",
    "Where both versions fail a check on the same input, the search goes on among the inputs on which the old version fails none, and the outcome's reason says what came of it. A C library call that shipm has no such rule for (free, for one) can still hide a crash that only the new version has.",
    "A function that reaches a variable with a cleanup attribute is unknown when no difference is found.",
    "A changed line of the new version is named when code on it runs for no input that then gets to the comparison: a bound, or an end in exit or abort, is in the way. Part of a condition that shares its line with code that does run is not named, and neither is a line the change removes. The lines are those of the function and of what it reaches in its file: other functions, constants, entries of a table. A function that reaches a change no such line shows (a macro, a type, anything in a header) has no list of lines: the report says so.",
    "A function is the same only when its two versions also ran as real programs and did the same: built by gcc without optimization and with sanitizers, and once more with the project's own flags and no sanitizer. They run on at most 64 inputs that the model checker gives: one for each changed line, for each place in either version's code and for several kinds of value, as far as an input gets there. real_runs says on how many: on all it gives, or the function is unknown. On some both may fail, or not end within ten seconds, which says nothing. A difference is a finding when both programs show it again, with other bytes in unset memory and at other addresses; one that only the project's flags show leaves the function unknown. This is a sample: a misreading goes unseen when it shows only on a value that no branch asks for, only after a write by outside code, only in how the function is inlined, linked, started or called, only in a result that is not compared, or only as an access that is not aligned.",
    "There is no fuzzing fallback: a model checker time-out is unknown.",
    "Replay results are read from the standard output each version's program was started with; what the code under check prints goes nowhere. Code written to find that output and forge results can misstate what its own version does, never what the other one does: the two are separate programs.",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub schema: String,
    /// Full commit SHAs.
    pub base: String,
    pub head: String,
    pub tools: Tools,
    pub bounds: Bounds,
    pub limits: Vec<String>,
    /// Functions present in both revisions whose code changed, sorted by
    /// path, then name.
    pub functions: Vec<FunctionReceipt>,
    /// Functions only in the head revision, or only in the base one: listed,
    /// never compared.
    pub added: Vec<FunctionRef>,
    pub removed: Vec<FunctionRef>,
    /// Header files the range changes, sorted: C code shipm does not check
    /// (a `static inline` function, a macro, a constant), named so that a
    /// range that changes no function in a `.c` file does not read as one
    /// that changes nothing.
    #[serde(default)]
    pub unchecked_headers: Vec<String>,
    /// Changed files that were not checked, or not in full, sorted: `.c`
    /// files that could not be read, or that git writes to disk with other
    /// text (a function changed in one may be missing from `functions`) or
    /// that changed outside their functions only, files that say how the
    /// project is built, `.gitattributes`, submodules, links, and every other
    /// changed file, which shipm does not read as C. With `functions`,
    /// `added`, `removed` and `unchecked_headers`, no changed path is left out
    /// (see [`crate::others`]).
    #[serde(default)]
    pub unchecked_files: Vec<UncheckedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncheckedFile {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tools {
    pub shipm: String,
    pub cbmc: String,
    /// The compiler that preprocessed the units and built the replay, as its
    /// `--version` names itself.
    pub cc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionRef {
    pub path: String,
    pub name: String,
}

impl FunctionRef {
    /// Where the function's harness is written under `out/harness/`: its
    /// file's path, folders kept, then `--` and its name (`src/parse.c` and
    /// `read_header` give `src/parse.c--read_header.c`). A C name holds no
    /// `-`, so no two functions share a file.
    pub fn harness_file(&self) -> String {
        format!("{}--{}.c", self.path, self.name)
    }
}

/// A parameter, or a global variable (whose type is written `int` or, for an
/// array, `int []`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub c_type: String,
    /// The built-in number type `c_type` stands for when it is a typedef
    /// name (`u32` gives `unsigned int`), or that the elements behind it
    /// have (`u8 *` gives `unsigned char`), read from the preprocessed unit;
    /// empty when `c_type` names one itself or is no number. The report reads
    /// a value's bytes by it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_type: String,
}

/// What [`StandInTypes::arguments`] has for text: the argument's bytes are its
/// characters, with the zero byte when that was reached, and there are none
/// when nothing could be read.
pub const TEXT: &str = "const char *";

/// What [`StandInTypes::arguments`] has for any other pointer, and for a
/// structure: the argument is a line of text and then bytes. The text says
/// `null`, or the name of what it points to in the source and how far into it
/// (`&table+4`), or nothing, up to a colon. The bytes are the ones there, those
/// of a pointer among them and of padding as zeros.
pub const MEMORY: &str = "memory";

/// The built-in number types of what an outside function's stand-in gives
/// and is given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StandInTypes {
    /// Empty when it returns nothing.
    pub answer: String,
    /// The arguments that are compared, in order; [`TEXT`] for text,
    /// [`MEMORY`] for any other pointer or a structure.
    pub arguments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionReceipt {
    pub path: String,
    pub name: String,
    /// The signature as the head revision writes it.
    pub return_type: String,
    /// What `return_type` stands for, as [`Parameter::base_type`] is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub return_base_type: String,
    pub parameters: Vec<Parameter>,
    /// The file-scope variables that are inputs and results of the function,
    /// sorted by name.
    pub globals: Vec<Parameter>,
    pub outcome: Outcome,
    /// SHA-256 of the generated harness and stand-ins, when one was made.
    pub harness_sha256: Option<String>,
    /// Outside functions replaced by stand-ins.
    pub stand_ins: Vec<String>,
    /// How to read the stand-ins' answers and arguments, by function.
    pub stand_in_types: BTreeMap<String, StandInTypes>,
    /// Outside C library functions left to CBMC's own models.
    pub library_models: Vec<String>,
    /// For a function that is the same: the changed lines of the head
    /// revision, in it or in what it reaches in its file, sorted, whose code
    /// no input within the bounds runs on its way to the comparison. `None`
    /// when that is not known, and for every other outcome.
    #[serde(default)]
    pub unreached_lines: Option<Vec<u32>>,
    /// For a function that was compared and is the same: on how many inputs
    /// both versions ran as real programs, which is all the model checker
    /// gave. They differed on none, and on one at least both came to the end.
    /// Never 0. `None` for every other outcome, and when nothing needed
    /// checking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_runs: Option<u32>,
}

impl Receipt {
    /// The receipt as JSON with sorted keys, two-space indents and a final
    /// newline.
    pub fn to_json(&self) -> String {
        // serde_json's map is ordered by key unless `preserve_order` is on,
        // so going through a Value sorts every object's keys.
        let value = serde_json::to_value(self).expect("a receipt always serialises");
        let mut text = serde_json::to_string_pretty(&value).expect("a JSON value always serialises");
        text.push('\n');
        text
    }

    /// Whether any function changed or newly crashes: what `--fail-on-change` fails on.
    pub fn has_change(&self) -> bool {
        self.functions.iter().any(|f| matches!(f.outcome, Outcome::Changed { .. } | Outcome::NewCrash { .. }))
    }
}

/// Whether `text` is a full commit SHA as git writes it.
pub fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Reads a receipt that anyone may have written. It must be, byte for byte,
/// what [`Receipt::to_json`] writes for the receipt it holds. That one rule
/// refuses an unknown field, a repeated one and a missing one at every
/// level, and it follows the types above when they change. It must also come
/// from this version of shipm and its CBMC: an older one can hold a mistake
/// that is fixed since. Its `limits` are replaced with this program's own.
///
/// Its strings can still hold anything: a file name in a pull request can,
/// so refusing one here would let its author keep a finding from being
/// shown. [`crate::report::markdown`] writes them so that they stay text.
pub fn from_untrusted(bytes: &[u8]) -> Result<Receipt> {
    if bytes.len() > MAX_UNTRUSTED {
        bail!("the receipt is larger than {MAX_UNTRUSTED} bytes");
    }
    // The schema first, so that a receipt from another version is called that.
    #[derive(Deserialize)]
    struct Named {
        schema: String,
    }
    let named: Named = serde_json::from_slice(bytes).context("the receipt is not JSON with a schema")?;
    if named.schema != SCHEMA {
        bail!("the receipt's schema is {:?}, not {SCHEMA:?}", named.schema);
    }
    let mut receipt: Receipt = serde_json::from_slice(bytes).context("the receipt does not have its schema's form")?;
    if receipt.to_json().as_bytes() != bytes {
        bail!("the receipt is not what shipm writes: a field is unknown or missing, or the layout is another");
    }
    for (what, sha) in [("base", &receipt.base), ("head", &receipt.head)] {
        if !is_sha(sha) {
            bail!("the receipt's {what} is not a full commit SHA");
        }
    }
    let own = env!("CARGO_PKG_VERSION");
    for (what, version, wanted) in [("shipm", &receipt.tools.shipm, own), ("CBMC", &receipt.tools.cbmc, PINNED_CBMC)] {
        if version != wanted {
            bail!("the receipt is from {what} {version:?}, and only one from {what} {wanted} is read");
        }
    }
    receipt.limits = LIMITS.iter().map(|l| l.to_string()).collect();
    Ok(receipt)
}
