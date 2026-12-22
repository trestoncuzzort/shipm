//! What each declaration of a unit uses, and which functions a difference
//! between two units reaches.
//!
//! A function can change without a token of its own changing: a constant it
//! compares with, a field of a structure it holds, a helper three calls away.
//! So the two units are compared one file-scope item at a time, and every
//! item that differs is followed to the items that use what it declares, and
//! from there on. What is not understood counts as a use of every word in it:
//! a gap here costs a comparison and never hides a change.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;

use sha2::{Digest, Sha256};
use tree_sitter::{Node, Tree};

use crate::audit::inline_definitions;
use crate::cfuncs::next_node;
use crate::changed::is_file;
use crate::definitions::Definition;
use crate::parsed::ParsedUnit;
use crate::probe::{tokens, TokenKind};
use crate::rename::declarator_name;

/// A name in a unit. Tags have a name space of their own: `struct s` and a
/// variable `s` are two things.
#[derive(Debug, Clone, Copy)]
struct Name {
    start: u32,
    end: u32,
    /// `struct`, `union` or `enum` before a tag, else nothing.
    tag: &'static str,
}

/// A name as it is looked up: whether it is a tag, and its text.
type Key<'a> = (bool, &'a str);

/// The same with the word before a tag, for a reader.
type Shown<'a> = (Key<'a>, &'static str);

impl Name {
    fn at(range: Range<usize>, tag: &'static str) -> Name {
        Name { start: range.start as u32, end: range.end as u32, tag }
    }

    fn key<'a>(&self, text: &'a str) -> Key<'a> {
        (!self.tag.is_empty(), &text[self.start as usize..self.end as usize])
    }
}

/// One declaration, definition or directive at file scope.
#[derive(Debug, Default)]
pub struct Item {
    span: Range<usize>,
    /// What it gives a meaning to, tags and enumerators included.
    names: Vec<Name>,
    /// What it depends on, each name once.
    uses: Vec<Name>,
    is_directive: bool,
    is_function: bool,
    /// It is not understood, so what of it uses what is not known.
    is_unread: bool,
    /// It says how a structure or union is laid out.
    has_layout: bool,
    /// It only declares what is defined elsewhere, with no attribute.
    only_declares: bool,
    /// A function in it says what it takes: not `f()`, not the old style.
    has_types: bool,
    /// Code outside the unit can reach it, or it is not understood.
    is_exported: bool,
    /// It defines a variable that other files can use.
    is_shared_variable: bool,
    /// A typedef, a structure, a union or an enum, and nothing else.
    is_type: bool,
    /// Assembler code outside every function.
    is_assembly: bool,
}

/// Attributes that keep something no code names, or give it another name.
const KEEPS: &[&str] =
    &["used", "retain", "constructor", "destructor", "section", "alias", "ifunc", "weakref", "interrupt", "asm"];

/// Words that no declaration can give a meaning to.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else", "enum", "extern", "float",
    "for", "goto", "if", "inline", "int", "long", "register", "restrict", "return", "short", "signed", "sizeof",
    "static", "struct", "switch", "typedef", "union", "unsigned", "void", "volatile", "while", "_Alignas", "_Alignof",
    "_Atomic", "_Bool", "_Complex", "_Generic", "_Noreturn", "_Static_assert", "_Thread_local", "__alignof__",
    "__asm", "__asm__", "__attribute", "__attribute__", "__const", "__extension__", "__inline", "__inline__",
    "__restrict", "__restrict__", "__signed__", "__thread", "__typeof", "__typeof__", "__volatile__", "asm", "typeof",
];

/// Every item of a unit, in order. `definitions` are its functions as their
/// shape shows them: one the parser read otherwise is cut out of whatever
/// the parser made of that text.
pub fn items(tree: &Tree, text: &str, definitions: &[Definition]) -> Vec<Item> {
    let root = tree.root_node();
    let mut cursor = root.walk();
    let nodes: Vec<Node> = root.children(&mut cursor).collect();
    let read = |d: &Definition| {
        let at = nodes.partition_point(|n| n.end_byte() < d.span.end);
        nodes.get(at).is_some_and(|n| {
            n.kind() == "function_definition"
                && n.end_byte() == d.span.end
                && !n.has_error()
                && crate::cfuncs::function_name(*n, text.as_bytes()).as_deref() == Some(d.name.as_str())
        })
    };
    let misread: Vec<&Definition> = definitions.iter().filter(|d| !read(d)).collect();

    let mut items: Vec<Item> = misread.iter().map(|d| unread_function(d, text)).collect();
    for node in nodes {
        let first = misread.partition_point(|d| d.span.end <= node.start_byte());
        let cut: Vec<&Definition> =
            misread[first..].iter().take_while(|d| d.span.start < node.end_byte()).copied().collect();
        let known = matches!(
            node.kind(),
            "function_definition"
                | "declaration"
                | "type_definition"
                | "struct_specifier"
                | "union_specifier"
                | "enum_specifier"
        );
        if node.kind().starts_with("preproc") {
            items.push(Item { span: node.byte_range(), is_directive: true, ..Item::default() });
        } else if known && cut.is_empty() && !node.has_error() {
            items.push(read_item(node, text));
        } else {
            let mut start = node.start_byte();
            for d in cut {
                items.extend(unread(start..d.span.start.max(start), text));
                start = d.span.end;
            }
            items.extend(unread(start..node.end_byte().max(start), text));
        }
    }
    items.sort_by_key(|item| item.span.start);

    // What is defined where it can be read is not defined a second time.
    let read = |item: &&Item| !item.is_unread && !item.only_declares;
    let defined: HashSet<Key> = items.iter().filter(read).flat_map(|item| &item.names).map(|n| n.key(text)).collect();
    let kept = |names: &[Name]| names.iter().filter(|n| !defined.contains(&n.key(text))).copied().collect();
    let names: Vec<Option<Vec<Name>>> =
        items.iter().map(|item| (item.is_unread && !item.is_function).then(|| kept(&item.names))).collect();
    for (item, names) in items.iter_mut().zip(names) {
        item.names = names.unwrap_or_else(|| std::mem::take(&mut item.names));
    }
    items
}

/// The words of a stretch, each as a name of both kinds.
fn all_words(span: &Range<usize>, text: &str) -> Vec<Name> {
    let mut seen = HashSet::new();
    let words = tokens(&text[span.clone()]).filter(|t| t.kind == TokenKind::Word && !KEYWORDS.contains(&t.text));
    let words =
        words.filter(|t| seen.insert(t.text)).map(|t| span.start + t.start..span.start + t.start + t.text.len());
    words.flat_map(|range| [Name::at(range.clone(), ""), Name::at(range, "struct")]).collect()
}

/// The words of a string, each as a name of both kinds. `start` is where the
/// string's first quote is.
fn words_of_string(start: usize, string: &str, text: &str) -> Vec<Name> {
    let inner = start + 1..(start + string.len()).saturating_sub(1).max(start + 1);
    all_words(&inner, text)
}

/// Text at file scope that is not understood: it may declare every word in
/// it that nothing else defines, and assembler code the words in its strings.
/// `None` when it holds none.
fn unread(span: Range<usize>, text: &str) -> Option<Item> {
    let mut names = all_words(&span, text);
    let all = || tokens(&text[span.clone()]);
    let is_assembly = all().any(|t| t.kind == TokenKind::Word && t.text.trim_matches('_') == "asm");
    for t in all().filter(|t| is_assembly && t.kind == TokenKind::Text) {
        names.extend(words_of_string(span.start + t.start, t.text, text));
    }
    (!names.is_empty()).then(|| Item {
        span,
        uses: names.clone(),
        names,
        is_unread: true,
        is_exported: true,
        is_assembly,
        ..Item::default()
    })
}

/// A function the parser did not read.
fn unread_function(d: &Definition, text: &str) -> Item {
    let name = tokens(&text[d.span.clone()]).find(|t| t.text == d.name).map(|t| d.span.start + t.start);
    let name = name.map(|start| Name::at(start..start + d.name.len(), ""));
    Item {
        span: d.span.clone(),
        names: name.into_iter().collect(),
        uses: all_words(&d.span, text),
        is_function: true,
        is_unread: true,
        is_exported: true,
        ..Item::default()
    }
}

fn read_item(node: Node, text: &str) -> Item {
    let mut item =
        Item { span: node.byte_range(), is_function: node.kind() == "function_definition", ..Item::default() };
    let mut cursor = node.walk();
    let declarators: Vec<Node> = node.children_by_field_name("declarator", &mut cursor).collect();
    let mut storage = Vec::new();
    for child in node.children(&mut cursor).filter(|c| c.kind() == "storage_class_specifier") {
        storage.push(&text[child.byte_range()]);
    }
    let is_static = storage.contains(&"static");
    let is_extern = storage.contains(&"extern");

    let (mut functions, mut variables, mut set) = (0, 0, false);
    item.has_types = true;
    for d in &declarators {
        let inner = if d.kind() == "init_declarator" { d.child_by_field_name("declarator") } else { Some(*d) };
        set |= d.kind() == "init_declarator";
        match inner.and_then(declarator_name) {
            Some((name, function)) if !KEYWORDS.contains(&&text[name.byte_range()]) => {
                item.names.push(Name::at(name.byte_range(), ""));
                functions += usize::from(function.is_some());
                variables += usize::from(function.is_none());
                item.has_types &= function.is_none_or(has_typed_parameters);
            }
            // Not a shape known here: whatever it names.
            _ => item.names.extend(all_words(&d.byte_range(), text)),
        }
    }

    let body = node.child_by_field_name("body").filter(|_| item.is_function);
    let local = Locals::of(&declarators, body, text);
    let mut seen: HashSet<Key> = HashSet::new();
    let mut tags = HashSet::new();
    let mut has_attributes = false;
    let mut inside = node.walk();
    let mut next = Some(node);
    while let Some(n) = next {
        next = next_node(&mut inside, false).then(|| inside.node());
        let in_body = body.is_some_and(|b| n.start_byte() >= b.start_byte());
        match n.kind() {
            kind @ ("struct_specifier" | "union_specifier" | "enum_specifier") => {
                let tag = match kind {
                    "struct_specifier" => "struct",
                    "union_specifier" => "union",
                    _ => "enum",
                };
                let defines = n.child_by_field_name("body").is_some();
                item.has_layout |= defines && tag != "enum";
                let Some(name) = n.child_by_field_name("name") else { continue };
                tags.insert(name.start_byte());
                let name = Name::at(name.byte_range(), tag);
                if defines && !in_body {
                    item.names.push(name);
                }
                if seen.insert(name.key(text)) {
                    item.uses.push(name);
                }
            }
            "enumerator" if !in_body => {
                item.names.extend(n.child_by_field_name("name").map(|name| Name::at(name.byte_range(), "")));
            }
            "identifier" | "type_identifier" | "primitive_type" if !tags.contains(&n.start_byte()) => {
                let name = Name::at(n.byte_range(), "");
                let key = name.key(text);
                if seen.insert(key) && local.0.get(key.1) != Some(&n.start_byte()) {
                    item.uses.push(name);
                }
            }
            "attribute_specifier" | "attribute_declaration" | "ms_declspec_modifier" | "gnu_asm_expression" => {
                has_attributes = true;
                item.is_exported |= n.kind() == "gnu_asm_expression" && !in_body;
                for t in tokens(&text[n.byte_range()]) {
                    match t.kind {
                        TokenKind::Word => item.is_exported |= KEEPS.contains(&t.text.trim_matches('_')),
                        // `alias("impl")`, `asm("call impl")`.
                        TokenKind::Text => item.uses.extend(words_of_string(n.start_byte() + t.start, t.text, text)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    let is_type = node.kind() != "declaration" && !item.is_function;
    item.is_type = is_type;
    if item.is_function {
        item.is_exported |= !is_static;
    } else if !is_type {
        item.only_declares = !has_attributes && (variables == 0 && functions > 0 || is_extern && !set);
        item.is_shared_variable = variables > 0 && !is_static && !(is_extern && !set);
        item.is_shared_variable |= item.is_exported && variables > 0 && !item.only_declares;
        item.is_exported |= item.is_shared_variable;
    }
    item
}

/// Whether a function declarator says what the function takes.
fn has_typed_parameters(function: Node) -> bool {
    let Some(list) = function.child_by_field_name("parameters") else { return false };
    let mut cursor = list.walk();
    let mut parameters = list.named_children(&mut cursor).peekable();
    parameters.peek().is_some() && parameters.all(|p| p.kind() != "identifier")
}

/// The names a function's parameters and the declarations directly in its
/// body give a meaning of their own, with where they do. From there to its end
/// such a name is not the file's, so a function that writes the name there
/// first never uses the file's. A function or an `extern` variable declared
/// in the body is the file's.
struct Locals<'a>(HashMap<&'a str, usize>);

impl<'a> Locals<'a> {
    fn of(declarators: &[Node], body: Option<Node>, text: &'a str) -> Locals<'a> {
        let mut found = HashMap::new();
        let Some(body) = body else { return Locals(found) };
        let mut add = |declaration: Node| {
            let mut cursor = declaration.walk();
            for d in declaration.children_by_field_name("declarator", &mut cursor) {
                let inner = if d.kind() == "init_declarator" { d.child_by_field_name("declarator") } else { Some(d) };
                if let Some((name, _)) = inner.and_then(declarator_name) {
                    found.entry(&text[name.byte_range()]).or_insert(name.start_byte());
                }
            }
        };
        let function = declarators.first().and_then(|d| declarator_name(*d)).and_then(|(_, function)| function);
        if let Some(list) = function.and_then(|f| f.child_by_field_name("parameters")) {
            let mut cursor = list.walk();
            list.named_children(&mut cursor).filter(|p| p.kind() == "parameter_declaration").for_each(&mut add);
        }
        let mut cursor = body.walk();
        body.named_children(&mut cursor).filter(|d| declares_objects(*d, text)).for_each(&mut add);
        Locals(found)
    }
}

/// Whether a declaration in a body gives each of its names a new object. With
/// a typedef for its type it can declare a function: `fn helper;`.
fn declares_objects(declaration: Node, text: &str) -> bool {
    let word = |n: Node| &text[n.byte_range()];
    let mut cursor = declaration.walk();
    if declaration.kind() != "declaration"
        || declaration.children(&mut cursor).any(|c| c.kind() == "storage_class_specifier" && word(c) == "extern")
    {
        return false;
    }
    let Some(kind) = declaration.child_by_field_name("type") else { return false };
    let is_object = match kind.kind() {
        "struct_specifier" | "union_specifier" | "enum_specifier" | "sized_type_specifier" => true,
        _ => KEYWORDS.contains(&word(kind)),
    };
    let mut declarators = declaration.children_by_field_name("declarator", &mut cursor);
    declarators.all(|d| match d.kind() {
        "init_declarator" => true,
        kind => {
            declarator_name(d).is_some_and(|(_, function)| function.is_none())
                && (is_object || matches!(kind, "pointer_declarator" | "array_declarator"))
        }
    })
}

/// The tokens of a stretch of a unit. A value only a check has carries the
/// macro it came from: in a check `0` and `__LINE__` are the same text. The
/// file's own `path`, when given, is left out of such a value, so that a
/// renamed file does not differ in every `assert`.
pub(crate) fn code(unit: &ParsedUnit, path: Option<&str>, span: &Range<usize>) -> String {
    let mut out = String::with_capacity(span.len());
    for token in tokens(&unit.unit.text()[span.clone()]) {
        match unit.probe.value_at(span.start + token.start) {
            Some(name) => {
                match path {
                    Some(path) => out.push_str(&token.text.replace(path, "")),
                    None => out.push_str(token.text),
                }
                out.push('@');
                out.push_str(name);
            }
            None => out.push_str(token.text),
        }
        out.push('\n');
    }
    out
}

/// What must be equal for an item to mean the same in another unit.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Meaning {
    code: String,
    /// The pragmas that hold for it.
    pragmas: String,
    /// The names it uses before anything declares them: a function called
    /// above its prototype returns `int`.
    early: String,
}

/// The pragmas in force at a place in a unit.
#[derive(Default)]
struct Pragmas {
    pack: String,
    packs: Vec<String>,
    options: String,
    all_options: Vec<String>,
    /// Every other one so far, hashed.
    other: String,
}

impl Pragmas {
    /// Reads a directive; one in a function may hold for that function alone.
    fn read(&mut self, line: &str, in_function: bool) {
        let words: Vec<&str> = tokens(line).map(|t| t.text).collect();
        let and = |before: &str| hex::encode(Sha256::digest(format!("{before}\n{line}")));
        match words.as_slice() {
            // About warnings, or for an editor.
            ["#", "pragma", "GCC", "diagnostic" | "warning" | "error" | "poison" | "system_header" | "dependency", ..]
            | ["#", "pragma", "clang" | "message" | "once" | "region" | "endregion" | "mark", ..] => {}
            ["#", "pragma", "omp" | "acc" | "STDC", ..]
            | ["#", "pragma", "GCC", "ivdep" | "unroll" | "novector", ..]
                if in_function => {}
            ["#", "pragma", "pack", "(", ")"] => self.pack.clear(),
            ["#", "pragma", "pack", "(", "push", ")"] => self.packs.push(self.pack.clone()),
            ["#", "pragma", "pack", "(", "push", ",", n, ")"] if is_number(n) => {
                self.packs.push(std::mem::replace(&mut self.pack, n.to_string()));
            }
            ["#", "pragma", "pack", "(", "pop", ")"] => self.pack = self.packs.pop().unwrap_or_default(),
            ["#", "pragma", "pack", "(", n, ")"] if is_number(n) => self.pack = n.to_string(),
            ["#", "pragma", "GCC", "push_options"] => self.all_options.push(self.options.clone()),
            ["#", "pragma", "GCC", "pop_options"] => self.options = self.all_options.pop().unwrap_or_default(),
            ["#", "pragma", "GCC", "optimize" | "target", ..] => self.options = and(&self.options),
            _ => self.other = and(&self.other),
        }
    }
}

fn is_number(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit())
}

fn meanings(unit: &ParsedUnit, path: &str) -> Vec<Meaning> {
    let text = unit.unit.text();
    let mut declared: HashMap<Key, usize> = HashMap::new();
    for (i, item) in unit.items.iter().enumerate() {
        for name in &item.names {
            declared.entry(name.key(text)).or_insert(i);
        }
    }
    let mut pragmas = Pragmas::default();
    let mut all = Vec::with_capacity(unit.items.len());
    for (i, item) in unit.items.iter().enumerate() {
        let early: BTreeSet<Key> =
            item.uses.iter().map(|n| n.key(text)).filter(|k| declared.get(k).is_some_and(|first| *first > i)).collect();
        let held = [
            pragmas.other.as_str(),
            if item.has_layout { &pragmas.pack } else { "" },
            if item.is_function { &pragmas.options } else { "" },
        ];
        // The path matters to what does more with it than hand it on.
        let name = item.names.first().filter(|_| item.is_function);
        let hands_on = name.is_some_and(|n| unit.probe.reason(n.key(text).1).is_none());
        all.push(Meaning {
            code: code(unit, hands_on.then_some(path), &item.span),
            pragmas: held.join("\n"),
            early: early.into_iter().map(|(_, name)| name).collect::<Vec<_>>().join(" "),
        });
        // One inside a function holds for what follows it too.
        let inside = &text[item.span.clone()];
        if inside.contains('#') {
            let directives = inside.lines().filter(|l| l.trim_start().starts_with('#'));
            directives.for_each(|l| pragmas.read(l, item.is_function));
        }
    }
    all
}

/// How a function comes to depend on a difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    /// How many uses lie between: 1 when it uses what changed itself.
    pub distance: usize,
    /// Why it counts as changed, for a reader.
    pub why: String,
}

/// What the differences between two units of a file reach.
#[derive(Debug, Default)]
pub struct Spread {
    /// The functions they reach. One whose own tokens differ is here only
    /// when it reaches another difference too.
    pub functions: HashMap<String, Reached>,
    /// The variables that may start with another value.
    pub starts: BTreeSet<String>,
    /// Variables other files can use that changed and that no function of the
    /// file uses.
    pub unused: BTreeSet<String>,
    /// The words of the assembler code outside every function that differs:
    /// what it defines, and what it uses.
    pub assembly: BTreeSet<String>,
    /// What itself differs, for [`Differs::behind`].
    pub differs: Differs,
}

/// The differences themselves, as the new unit has them.
#[derive(Debug, Default)]
pub struct Differs {
    /// The places of the new unit's items that differ, each with whether its
    /// own code does, and not only what comes before it.
    items: BTreeMap<usize, bool>,
    /// The names, and whether each is a tag, that only the old unit declares.
    gone: HashSet<(bool, String)>,
}

/// What a function of the new version runs and reads in its file.
#[derive(Debug, Default)]
pub struct Behind {
    /// Every function, those of headers too.
    pub functions: BTreeSet<String>,
    /// Those the file itself defines and the variables it gives a value, each
    /// with whether that definition differs from the old version's.
    pub definitions: BTreeMap<String, bool>,
    /// It uses something else that differs: a type, an enumerator, a
    /// declaration that is gone, anything in a header.
    pub others: bool,
}

impl Differs {
    /// What `name` runs and reads in `unit`, the new version of the file at
    /// `path`, and what of it differs.
    pub fn behind(&self, unit: &ParsedUnit, path: &str, name: &str) -> Behind {
        let text = unit.unit.text();
        let ends: Vec<usize> = text.match_indices('\n').map(|(at, _)| at).collect();
        let is_here = |item: &Item| {
            let line = ends.partition_point(|end| *end < item.span.start) as u32 + 1;
            unit.origins.at(line).is_some_and(|(file, _)| is_file(file, path))
        };
        let function = |item: &Item| item.names.first().filter(|_| item.is_function).map(|n| n.key(text).1);
        let roots: Vec<usize> = (0..unit.items.len()).filter(|i| function(&unit.items[*i]) == Some(name)).collect();
        let mut used = used_by(unit, roots.clone());
        used.extend(roots);
        let used: Vec<(usize, &Item)> = used.into_iter().map(|i| (i, &unit.items[i])).collect();

        let mut out = Behind::default();
        // Used outside every function: `enum { N = sizeof table };`
        let mut in_declarations: HashSet<Key> = HashSet::new();
        for (_, item) in &used {
            out.functions.extend(function(item).map(String::from));
            let keys = item.uses.iter().map(|n| n.key(text));
            out.others |= keys.clone().any(|(is_tag, name)| self.gone.contains(&(is_tag, name.to_string())));
            if !item.is_function {
                in_declarations.extend(keys.filter(|key| item.names.iter().all(|n| n.key(text) != *key)));
            }
        }
        for (i, item) in used {
            let differs = self.items.get(&i);
            let variable = match item.names.as_slice() {
                [name] if !item.is_function && !item.is_unread => Some(name.key(text)).filter(|key| !key.0),
                _ => None,
            };
            let variable = variable.filter(|key| {
                let value = unit.unit.initial_value(key.1);
                value.is_some_and(|value| item.span.contains(&value.start))
                    && !(differs.is_some() && in_declarations.contains(key))
            });
            match function(item).or(variable.map(|key| key.1)) {
                Some(name) if differs != Some(&false) && !item.is_unread && is_here(item) => {
                    out.definitions.insert(name.to_string(), differs.is_some());
                }
                _ => out.others |= differs.is_some(),
            }
        }
        out
    }
}

/// Follows every difference between the two units, each with the path of its
/// file. A static function that nothing in either unit can call is left out:
/// the compiler drops it, and a header brings many.
pub fn spread(old: (&ParsedUnit, &str), new: (&ParsedUnit, &str)) -> Spread {
    let units = [old.0, new.0];
    let all = [meanings(old.0, old.1), meanings(new.0, new.1)];
    let known: [HashSet<&Meaning>; 2] = [all[0].iter().collect(), all[1].iter().collect()];
    let shared = |version: usize, i: usize| known[1 - version].contains(&all[version][i]);

    // What both versions declare alike, types and all: one more declaration
    // of it says nothing new.
    let mut settled: HashSet<Key> = HashSet::new();
    for (version, unit) in units.into_iter().enumerate() {
        for (i, item) in unit.items.iter().enumerate().filter(|(_, item)| item.has_types) {
            if shared(version, i) || item.is_function {
                settled.extend(item.names.iter().map(|n| n.key(unit.unit.text())));
            }
        }
    }
    let names_in_new = new.0.items.iter().flat_map(|item| &item.names);
    let declared_in_new: HashSet<Key> = names_in_new.map(|n| n.key(new.0.unit.text())).collect();
    let mut differs = Differs::default();
    let mut changed: BTreeMap<Key, &'static str> = BTreeMap::new();
    let mut assembly = BTreeSet::new();
    let mut same_code: HashMap<&str, &'static str> = HashMap::new();
    let by_code: [HashMap<&str, &Meaning>; 2] = [&all[0], &all[1]].map(|v| v.iter().map(|m| (&*m.code, m)).collect());
    for (version, unit) in units.into_iter().enumerate() {
        let text = unit.unit.text();
        for (i, item) in unit.items.iter().enumerate().filter(|(_, item)| !item.is_directive) {
            if shared(version, i) || item.only_declares && item.names.iter().all(|n| settled.contains(&n.key(text))) {
                continue;
            }
            changed.extend(item.names.iter().map(|n| (n.key(text), n.tag)));
            if version == 1 {
                differs.items.insert(i, !by_code[0].contains_key(all[1][i].code.as_str()));
            } else {
                let gone = item.names.iter().map(|n| n.key(text)).filter(|key| !declared_in_new.contains(key));
                differs.gone.extend(gone.map(|(is_tag, name)| (is_tag, name.to_string())));
            }
            if item.is_assembly {
                assembly.extend(item.uses.iter().map(|n| n.key(text).1.to_string()));
            }
            if let Some(name) = item.names.first().filter(|_| item.is_function) {
                let meaning = &all[version][i];
                if let Some(other) = by_code[1 - version].get(meaning.code.as_str()) {
                    let why = match other.pragmas == meaning.pragmas {
                        true => "uses a name before one of the versions declares it",
                        false => "comes after a #pragma that changed",
                    };
                    same_code.insert(name.key(text).1, why);
                }
            }
        }
    }
    // What only a build compiles, and what a value of a real build chooses.
    let hidden = old.0.probe.hides_other_code(&new.0.probe);
    for name in &hidden {
        changed.entry((false, name)).or_insert("");
    }
    for unit in units.into_iter().filter(|_| !hidden.is_empty()) {
        let names = unit.items.iter().flat_map(|item| &item.names).map(|n| (n.key(unit.unit.text()), n.tag));
        for (key, tag) in names.filter(|(key, _)| hidden.contains(key.1)) {
            changed.entry(key).or_insert(tag);
        }
    }
    let marked = marked_differently(old.0, new.0);
    for (name, _) in &marked {
        changed.entry((false, name)).or_insert("");
    }
    let mut out = Spread { assembly, differs, ..Spread::default() };
    if changed.is_empty() {
        return out;
    }

    let mut live: HashSet<&str> = HashSet::new();
    for unit in units {
        live.extend(live_functions(unit));
    }
    let mut touched: HashSet<Key> = changed.keys().copied().collect();
    // The new version last: where both are as near, it says why.
    for unit in units {
        let reached = follow(unit, &changed);
        for item in unit.items.iter().filter(|item| item.is_function) {
            let Some(name) = item.names.first().map(|n| n.key(unit.unit.text())) else { continue };
            let Some(way) = reached.get(&name).filter(|_| live.contains(name.1)) else { continue };
            let known = out.functions.get(name.1);
            if known.is_none_or(|known| way.distance <= known.distance) {
                out.functions.insert(name.1.to_string(), Reached { distance: way.distance, why: way.why() });
            }
        }
        out.unused.extend(unused_variables(unit, &changed, &reached));
        touched.extend(reached.keys());
    }
    for (name, why) in same_code.into_iter().filter(|(name, _)| live.contains(name)) {
        out.functions.insert(name.to_string(), Reached { distance: 1, why: why.to_string() });
    }
    for (name, why) in marked.into_iter().filter(|(name, _)| live.contains(name)) {
        out.functions.insert(name.to_string(), Reached { distance: 1, why: why.to_string() });
    }
    let of_all = hidden.contains("");
    for name in live.iter().filter(|name| of_all || hidden.contains(**name)) {
        let why = "its code changed where a check does not read it".to_string();
        out.functions.entry(name.to_string()).or_insert(Reached { distance: 1, why });
    }
    out.starts = changed_starts(units, &touched);
    out
}

/// The way from a difference to a name.
#[derive(Clone, Copy)]
struct Way<'a> {
    distance: usize,
    /// What changed.
    from: Shown<'a>,
    /// What on the way is used directly.
    through: Shown<'a>,
}

impl Way<'_> {
    fn why(&self) -> String {
        let shown = |((_, name), tag): Shown| match tag {
            "" => name.to_string(),
            tag => format!("{tag} {name}"),
        };
        match self.distance {
            1 => format!("uses {}, which changed", shown(self.from)),
            _ => format!("reaches {}, which changed, through {}", shown(self.from), shown(self.through)),
        }
    }
}

/// Every name that `changed` reaches in `unit`, nearest first.
fn follow<'a>(unit: &'a ParsedUnit, changed: &BTreeMap<Key<'a>, &'static str>) -> HashMap<Key<'a>, Way<'a>> {
    let text = unit.unit.text();
    let mut users: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, item) in unit.items.iter().enumerate() {
        for name in &item.uses {
            users.entry(name.key(text)).or_default().push(i);
        }
    }
    let mut reached: HashMap<Key, Way> = HashMap::new();
    let mut queue: VecDeque<(Shown, usize, Shown)> =
        changed.iter().map(|(key, tag)| ((*key, *tag), 0, (*key, *tag))).collect();
    let mut seen = HashSet::new();
    // A name comes up once for each item that declares it, and the first time
    // is the nearest and reaches all its users.
    let mut followed = HashSet::new();
    while let Some((name, distance, from)) = queue.pop_front() {
        if !followed.insert(name.0) {
            continue;
        }
        for &i in users.get(&name.0).into_iter().flatten() {
            // One more declaration of the name, or a function that calls
            // itself, is no user of it.
            let item = &unit.items[i];
            let own = item.is_function || item.names.len() == 1;
            let own = own && !item.is_unread && item.names.iter().any(|n| n.key(text) == name.0);
            if own || !seen.insert(i) {
                continue;
            }
            for declared in &item.names {
                let key = declared.key(text);
                reached.entry(key).or_insert(Way { distance: distance + 1, from, through: name });
                if !changed.contains_key(&key) {
                    queue.push_back(((key, declared.tag), distance + 1, from));
                }
            }
        }
    }
    reached
}

/// Everything the items `from` use, through any number of others: the items
/// that declare it.
fn used_by(unit: &ParsedUnit, from: Vec<usize>) -> HashSet<usize> {
    let text = unit.unit.text();
    let mut declares: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, item) in unit.items.iter().enumerate() {
        for name in &item.names {
            declares.entry(name.key(text)).or_default().push(i);
        }
    }
    let mut used = HashSet::new();
    let mut queue = from;
    // The names followed so far. An item does not use itself, so the first
    // that used a name is left out until another one does; then all that
    // declare it are in, and there is nothing more to follow. Every item can
    // use one name that every item declares, as `aligned` in code that is
    // not understood.
    let mut followed: HashMap<Key, Option<usize>> = HashMap::new();
    while let Some(i) = queue.pop() {
        for name in &unit.items[i].uses {
            let key = name.key(text);
            let Some(declaring) = declares.get(&key) else { continue };
            let next: Vec<usize> = match followed.get_mut(&key) {
                None => {
                    followed.insert(key, Some(i));
                    declaring.iter().filter(|other| **other != i).copied().collect()
                }
                Some(first) => match first.take_if(|first| *first != i) {
                    Some(first) => declaring.binary_search(&first).map(|_| first).into_iter().collect(),
                    None => continue,
                },
            };
            queue.extend(next.into_iter().filter(|other| used.insert(*other)));
        }
    }
    used
}

/// Where in the unit's text everything stands that the function `name` uses,
/// itself among it, and what a constructor uses, which runs before it.
pub fn reached_by(unit: &ParsedUnit, name: &str) -> Vec<Range<usize>> {
    let text = unit.unit.text();
    let starts = |item: &Item| {
        item.names.iter().any(|n| n.key(text) == (false, name)) || text[item.span.clone()].contains("constructor")
    };
    let roots: Vec<usize> = (0..unit.items.len()).filter(|i| starts(&unit.items[*i])).collect();
    let mut reached = used_by(unit, roots.clone());
    reached.extend(roots);
    reached.into_iter().map(|i| unit.items[i].span.clone()).collect()
}

/// A declaration or definition that a function is or uses, through any number
/// of others.
#[derive(Debug)]
pub struct Part {
    pub span: Range<usize>,
    /// What it declares, tags included.
    pub names: Vec<String>,
}

/// Every part of what `names` are and use in `unit`, in order.
pub fn parts(unit: &ParsedUnit, names: &HashSet<&str>) -> Vec<Part> {
    let text = unit.unit.text();
    let is_named = |n: &Name| Some(n.key(text)).is_some_and(|(is_tag, name)| !is_tag && names.contains(name));
    let roots = (0..unit.items.len()).filter(|i| unit.items[*i].names.iter().any(is_named));
    let roots: Vec<usize> = roots.collect();
    let mut found: Vec<usize> = used_by(unit, roots.clone()).into_iter().chain(roots).collect();
    found.sort_unstable();
    found.dedup();
    let part = |item: &Item| Part {
        span: item.span.clone(),
        names: item.names.iter().map(|n| n.key(text).1.to_string()).collect(),
    };
    found.into_iter().map(|i| part(&unit.items[i])).collect()
}

/// The names the unit gives to types and enumerators, and to nothing else.
pub fn type_names(unit: &ParsedUnit) -> BTreeSet<&str> {
    let types = unit.items.iter().filter(|item| item.is_type);
    types.flat_map(|item| &item.names).map(|n| n.key(unit.unit.text())).filter(|key| !key.0).map(|key| key.1).collect()
}

/// The functions both units define that carry other attributes in one than in
/// the other, or are an inline definition in one alone, and which of the two:
/// what a prototype says changes the function, and none of its own tokens.
fn marked_differently<'a>(old: &ParsedUnit, new: &'a ParsedUnit) -> Vec<(&'a str, &'static str)> {
    let (was_inline, is_inline) = (inline_definitions(old), inline_definitions(new));
    let before: HashSet<&str> = old.functions.iter().map(|f| f.name.as_str()).collect();
    let (was, is) = (old.source.marks(&before), new.source.marks(&before));
    let both = new.functions.iter().map(|f| f.name.as_str()).filter(|name| before.contains(name));
    both.filter_map(|name| match was_inline.contains(name) == is_inline.contains(name) {
        false => Some((name, "is declared inline in another way")),
        true => (was.get(name) != is.get(name)).then_some((name, "carries an attribute that changed")),
    })
    .collect()
}

/// The functions that code outside the unit can reach.
fn live_functions(unit: &ParsedUnit) -> HashSet<&str> {
    let text = unit.unit.text();
    let roots: Vec<usize> = (0..unit.items.len()).filter(|i| unit.items[*i].is_exported).collect();
    let mut live = used_by(unit, roots.clone());
    live.extend(roots);
    let functions = live.into_iter().map(|i| &unit.items[i]).filter(|item| item.is_function);
    functions.filter_map(|item| item.names.first()).map(|n| n.key(text).1).collect()
}

/// The variables other files can use that changed, or depend on something
/// that did and is no function, and that no function of the unit uses.
fn unused_variables(
    unit: &ParsedUnit,
    changed: &BTreeMap<Key, &'static str>,
    reached: &HashMap<Key, Way>,
) -> BTreeSet<String> {
    let text = unit.unit.text();
    let functions: Vec<usize> = (0..unit.items.len()).filter(|i| unit.items[*i].is_function).collect();
    let names: HashSet<Key> = functions.iter().flat_map(|i| &unit.items[*i].names).map(|n| n.key(text)).collect();
    let used = used_by(unit, functions);
    let variables = unit.items.iter().enumerate().filter(|(i, item)| item.is_shared_variable && !used.contains(i));
    let differs =
        |key: &Key| changed.contains_key(key) || reached.get(key).is_some_and(|way| !names.contains(&way.from.0));
    let keys = variables.flat_map(|(_, item)| &item.names).map(|n| n.key(text));
    keys.filter(|key| !key.0 && differs(key)).map(|(_, name)| name.to_string()).collect()
}

/// The variables of both units whose initial value may differ: written
/// differently, in one unit only, or in a declaration that uses a name in
/// `touched`, as a value or as its type.
fn changed_starts(units: [&ParsedUnit; 2], touched: &HashSet<Key>) -> BTreeSet<String> {
    let [old, new] = units;
    let is_zero = |code: &str| code.lines().all(|token| matches!(token, "0" | "0.0" | "{" | "}" | ","));
    let start = |unit: &ParsedUnit, name: &str| match unit.unit.initial_value(name) {
        Some(span) => code(unit, None, &span),
        None => String::new(),
    };
    let depending = |unit: &ParsedUnit| -> HashSet<String> {
        let text = unit.unit.text();
        let mut names = HashSet::new();
        for item in unit.items.iter().filter(|item| !item.is_function) {
            // A set: a declaration of thousands of names uses thousands too.
            let own: HashSet<Key> = item.names.iter().map(|n| n.key(text)).collect();
            if item
                .uses
                .iter()
                .map(|n| n.key(text))
                .any(|key| touched.contains(&key) && (item.is_unread || !own.contains(&key)))
            {
                names.extend(item.names.iter().map(|n| n.key(text).1.to_string()));
            }
        }
        names
    };
    let depending = [depending(old), depending(new)];
    let (in_old, in_new) = (old.unit.file_scope_variables(), new.unit.file_scope_variables());
    let (defined_in_old, defined_in_new) = (old.unit.defined_variables(), new.unit.defined_variables());
    let both = in_old.into_keys().filter(|name| in_new.contains_key(name));
    both.filter(|name| {
        match (defined_in_old.contains(name), defined_in_new.contains(name)) {
            (false, false) => return false,
            (true, true) => {}
            // The other version's value is in another file.
            _ => return true,
        }
        let (before, after) = (start(old, name), start(new, name));
        !(is_zero(&before) && is_zero(&after)) && (before != after || depending.iter().any(|d| d.contains(name)))
    })
    .collect()
}
