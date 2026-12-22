//! A revision's translation unit, renamed so it links beside the other
//! revision's, and what a changed function can reach inside its unit.
//!
//! One tree-sitter parse per unit builds every index up front; each edit
//! then copies the text once, front to back, so the cost stays linear in the
//! size of the unit (preprocessed units carry tens of thousands of header
//! lines).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use anyhow::Result;
use tree_sitter::{Node, Tree};

use crate::cfuncs::{file_scope_items, function_name, next_node, parse};
use crate::facts::members_named_by_offsetof;

pub use crate::names::OLD_SUFFIX;

/// Identifiers that stand for the enclosing function's name (C99 and GCC).
const FUNC_NAME_IDENTS: &[&str] = &["__func__", "__FUNCTION__", "__PRETTY_FUNCTION__"];

/// Specifiers `strip_static` removes. A non-static `inline` definition
/// provides no external definition in C99, so `inline` goes too.
const LINKAGE_SPECIFIERS: &[&str] = &["static", "inline", "__inline", "__inline__", "__forceinline"];

/// What a function can reach inside its own unit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    /// The function itself and every function of the unit it names, directly,
    /// through others or through a variable's initial value (calls and uses
    /// as values alike: `ops[i](x)` calls what the table holds).
    pub functions: BTreeSet<String>,
    /// File-scope variables named in those functions' bodies and in the
    /// initial values of these variables.
    pub globals: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

/// A word that C looks up among the ordinary names: those of variables,
/// functions, typedefs and enum constants. Tags, members, labels and the names
/// of attributes are looked up elsewhere, and are not among these.
#[derive(Debug, Clone, Copy)]
struct Word {
    span: Span,
    /// It stands where a type does, and nothing at file scope that is a
    /// function or a variable has its name.
    is_type: bool,
}

#[derive(Debug)]
struct FnDef {
    name: String,
    span: Span,
    /// It gives a value, and its last statement is not a `return`.
    ends_open: bool,
}

#[derive(Debug)]
pub struct Unit {
    text: String,
    /// Every ordinary name, in source order. A function can give a type of its
    /// own the name of a variable outside, and `sizeof(size)` does not say
    /// which one it means. All of them get the new name, so each still means
    /// what it did.
    words: Vec<Word>,
    /// File-scope function definitions, in source order.
    functions: Vec<FnDef>,
    /// Where in `functions` each name stands.
    by_name: HashMap<String, Vec<usize>>,
    variables: BTreeMap<String, String>,
    /// Variables this unit defines (not only declares `extern`).
    defined: BTreeSet<String>,
    /// Where the initial value of a variable stands, for those that have one.
    initial: HashMap<String, Span>,
    /// The names inside `alias("...")` attributes, in source order.
    aliased: Vec<Span>,
    /// Byte spans of the `static`/`inline` specifiers in each file-scope
    /// declaration of a name, each with the blanks after it.
    linkage: HashMap<String, Vec<Span>>,
}

impl Unit {
    pub fn parse(text: String) -> Result<Unit> {
        let tree = parse(&text)?;
        Ok(Unit::from_tree(text, &tree))
    }

    /// [`Unit::parse`], read from `tree`, the parse of `text`.
    pub fn from_tree(text: String, tree: &Tree) -> Unit {
        let src = text.as_bytes();

        let mut words = Vec::new();
        let mut aliased = Vec::new();
        let members = members_named_by_offsetof(&text);
        // Where the names of attributes begin. Found from the attribute down:
        // the cursor counts its depth anew each time it is asked, which takes
        // hours in code that is nested deep enough.
        let mut attributes = HashSet::new();
        let mut cursor = tree.walk();
        while next_node(&mut cursor, false) {
            let node = cursor.node();
            let span = Span { start: node.start_byte(), end: node.end_byte() };
            let is_type = match node.kind() {
                "attribute_specifier" => {
                    attributes.extend(attribute_names(node));
                    continue;
                }
                "identifier" => {
                    aliased.extend(alias_target(node, src).map(|t| Span { start: t.start_byte(), end: t.end_byte() }));
                    let is_symbol = cursor.field_name() == Some("symbol");
                    if attributes.contains(&span.start) || is_symbol || members.contains(&span.start) {
                        continue;
                    }
                    false
                }
                "type_identifier" if cursor.field_name() != Some("name") => true,
                // The parser takes any `offsetof(a, b)` for the macro of that
                // name. A unit is preprocessed, so there it is a function.
                "field_identifier" if cursor.field_name() == Some("member") => false,
                _ => continue,
            };
            if !is_tag(&text, span.start) {
                words.push(Word { span, is_type });
            }
        }

        let mut index = Index::default();
        index.items(tree, src);
        let defined = index.definitions.keys().cloned().collect();
        let mut variables = index.externs;
        variables.extend(index.definitions);

        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in index.functions.iter().enumerate() {
            by_name.entry(f.name.clone()).or_default().push(i);
        }

        for word in words.iter_mut().filter(|w| w.is_type) {
            let name = &text[word.span.start..word.span.end];
            word.is_type = !by_name.contains_key(name) && !variables.contains_key(name);
        }

        Unit {
            text,
            words,
            functions: index.functions,
            by_name,
            variables,
            defined,
            aliased,
            initial: index.initial,
            linkage: index.linkage,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether a definition of `name` ends at byte `end`.
    pub(crate) fn defines_until(&self, name: &str, end: usize) -> bool {
        let at = self.functions.partition_point(|f| f.span.end < end);
        self.functions[at..].iter().take_while(|f| f.span.end == end).any(|f| f.name == name)
    }

    /// How often each identifier is written in the definitions of
    /// `functions`, a definition's own name not counted where it is defined.
    pub fn mentions(&self, functions: &BTreeSet<String>) -> HashMap<&str, usize> {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for def in self.functions.iter().filter(|f| functions.contains(&f.name)) {
            let mut own = false;
            for ident in self.idents_in(def.span) {
                let name = &self.text[ident.start..ident.end];
                if name == def.name && !own {
                    own = true;
                    continue;
                }
                *count.entry(name).or_default() += 1;
            }
        }
        count
    }

    /// File-scope variables this unit defines. The old copy renames these
    /// (or they would clash with the new unit's definitions) and leaves
    /// `extern`-only ones alone unless they are tracked: those are defined
    /// elsewhere (`stderr` in libc), and untracked code still links to them.
    pub fn defined_variables(&self) -> BTreeSet<String> {
        self.defined.clone()
    }

    /// Where the unit writes the initial value of the variable `name`.
    pub(crate) fn initial_value(&self, name: &str) -> Option<Range<usize>> {
        self.initial.get(name).map(|span| span.start..span.end)
    }

    /// Names of the functions this unit defines.
    pub fn defined_functions(&self) -> BTreeSet<String> {
        self.functions.iter().map(|f| f.name.clone()).collect()
    }

    /// Whether `main` is defined here and may end without a `return`. That
    /// returns 0 from `main` alone (C11 5.1.2.2.3): under another name, the
    /// caller gets whatever the register holds.
    pub fn main_ends_open(&self) -> bool {
        self.functions.iter().any(|f| f.name == "main" && f.ends_open)
    }

    /// Every file-scope variable, defined here or only declared `extern`,
    /// with a declaration of it standing alone: the definition when there is
    /// one (without its initializer, without `extern`), otherwise the first
    /// `extern` declaration.
    pub fn file_scope_variables(&self) -> BTreeMap<String, String> {
        self.variables.clone()
    }

    /// Every identifier written in the definitions of the functions
    /// reachable from `root` and in the initial values of the variables they
    /// use: callees outside the unit among them (and locals, which callers
    /// filter out by what they look for).
    pub fn names_used(&self, root: &str) -> BTreeSet<String> {
        let reach = self.reachable(root);
        let functions = self.functions.iter().filter(|f| reach.functions.contains(&f.name)).map(|f| f.span);
        let values = reach.globals.iter().filter_map(|g| self.initial.get(g)).copied();
        let idents = functions.chain(values).flat_map(|span| self.idents_in(span));
        idents.map(|ident| self.text[ident.start..ident.end].to_string()).collect()
    }

    /// The text of the definition of every function reachable from `root`.
    pub fn bodies(&self, root: &str) -> impl Iterator<Item = &str> {
        let reach = self.reachable(root);
        self.functions
            .iter()
            .filter(move |f| reach.functions.contains(&f.name))
            .map(|f| &self.text[f.span.start..f.span.end])
    }

    /// The text of the initial value of every variable reachable from `root`.
    pub fn initial_values(&self, root: &str) -> impl Iterator<Item = &str> {
        let reach = self.reachable(root);
        self.initial.iter().filter(move |(g, _)| reach.globals.contains(*g)).map(|(_, s)| &self.text[s.start..s.end])
    }

    /// The names [`Unit::names_used`] gives that are written at least once as
    /// something else than `name(`: a function whose address is taken.
    pub fn functions_as_values(&self, root: &str) -> BTreeSet<String> {
        let reach = self.reachable(root);
        // The name in a function's own head is followed by `(` too.
        let functions = self.functions.iter().filter(|f| reach.functions.contains(&f.name)).map(|f| f.span);
        let values = reach.globals.iter().filter_map(|g| self.initial.get(g)).copied();
        let idents = functions.chain(values).flat_map(|span| self.idents_in(span));
        let is_value = |ident: &&Span| !self.text[ident.end..].trim_start().starts_with('(');
        idents.filter(|i| is_value(i)).map(|ident| self.text[ident.start..ident.end].to_string()).collect()
    }

    /// The text of each definition of `name`.
    pub fn definitions<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        let named = self.by_name.get(name).into_iter().flatten().map(|i| &self.functions[*i]);
        named.map(|f| &self.text[f.span.start..f.span.end])
    }

    pub fn reachable(&self, root: &str) -> Reach {
        let by_name: HashMap<&str, Vec<&FnDef>> = self.functions.iter().fold(HashMap::new(), |mut map, f| {
            map.entry(f.name.as_str()).or_default().push(f);
            map
        });
        let mut reach = Reach::default();
        if !by_name.contains_key(root) {
            return reach;
        }
        let mut queue = vec![root.to_string()];
        reach.functions.insert(root.to_string());
        while let Some(name) = queue.pop() {
            let bodies = by_name.get(name.as_str()).into_iter().flatten().map(|def| def.span);
            for ident in bodies.chain(self.initial.get(&name).copied()).flat_map(|span| self.idents_in(span)) {
                let id = &self.text[ident.start..ident.end];
                let known = match by_name.contains_key(id) {
                    true => &mut reach.functions,
                    false if self.variables.contains_key(id) => &mut reach.globals,
                    false => continue,
                };
                if !known.contains(id) {
                    known.insert(id.to_string());
                    queue.push(id.to_string());
                }
            }
        }
        reach
    }

    /// The unit with `suffix` appended to every identifier that names a
    /// function defined here or a member of `globals`, and to such a name in
    /// an `alias("...")` attribute. Calls to functions defined elsewhere keep
    /// their names, so both copies reach the same stand-ins. Inside the
    /// renamed functions, `__func__` and its GCC spellings become the
    /// original name as a string literal, so neither copy sees another name
    /// than its source has.
    pub fn with_suffix(&self, suffix: &str, globals: &BTreeSet<String>) -> String {
        let functions: HashSet<&str> = self.functions.iter().map(|f| f.name.as_str()).collect();
        let mut out = String::with_capacity(self.text.len() + self.text.len() / 8);
        let mut last = 0;
        let mut current = 0; // index of the first function not ending before this identifier
        let words = self.words.iter().filter(|w| !w.is_type).map(|w| &w.span);
        let mut names: Vec<&Span> = words.chain(&self.aliased).collect();
        names.sort_by_key(|s| s.start);
        for ident in names {
            let id = &self.text[ident.start..ident.end];
            if functions.contains(id) || globals.contains(id) {
                out.push_str(&self.text[last..ident.end]);
                out.push_str(suffix);
                last = ident.end;
            } else if FUNC_NAME_IDENTS.contains(&id) {
                while current < self.functions.len() && self.functions[current].span.end <= ident.start {
                    current += 1;
                }
                if let Some(f) = self.functions.get(current).filter(|f| f.span.start <= ident.start) {
                    out.push_str(&self.text[last..ident.start]);
                    out.push('"');
                    out.push_str(&f.name);
                    out.push('"');
                    last = ident.end;
                }
            }
        }
        out.push_str(&self.text[last..]);
        out
    }

    /// The unit with every identifier `from` written as `to`.
    pub fn rename(&self, from: &str, to: &str) -> String {
        self.rename_all(&[(from, to)])
    }

    /// [`Unit::rename`] for each pair in `names`, in one pass.
    pub fn rename_all(&self, names: &[(&str, &str)]) -> String {
        let mut to: HashMap<&str, &str> = HashMap::new();
        for (from, name) in names {
            to.entry(from).or_insert(name);
        }
        let mut out = String::with_capacity(self.text.len());
        let mut last = 0;
        for ident in self.words.iter().map(|w| w.span) {
            let Some(to) = to.get(&self.text[ident.start..ident.end]) else { continue };
            out.push_str(&self.text[last..ident.start]);
            out.push_str(to);
            last = ident.end;
        }
        out.push_str(&self.text[last..]);
        out
    }

    /// The unit with `static` and `inline` removed from every file-scope
    /// declaration of each name in `names` (prototypes, definitions and
    /// variables), so code in another unit can link to them. Other names
    /// keep their specifiers.
    pub fn strip_static(&self, names: &[&str]) -> String {
        let mut spans: Vec<Span> = names.iter().filter_map(|n| self.linkage.get(*n)).flatten().copied().collect();
        spans.sort_by_key(|s| s.start);
        let mut out = String::with_capacity(self.text.len());
        let mut last = 0;
        for span in spans {
            if span.start < last {
                continue; // the same specifier listed for two names
            }
            out.push_str(&self.text[last..span.start]);
            last = span.end;
        }
        out.push_str(&self.text[last..]);
        out
    }

    /// The ordinary names inside `span`, those of types left out.
    fn idents_in(&self, span: Span) -> impl Iterator<Item = &Span> {
        let from = self.words.partition_point(|w| w.span.start < span.start);
        let to = self.words.partition_point(|w| w.span.start < span.end);
        self.words[from..to].iter().filter(|w| !w.is_type).map(|w| &w.span)
    }
}

#[derive(Default)]
struct Index {
    functions: Vec<FnDef>,
    definitions: BTreeMap<String, String>,
    externs: BTreeMap<String, String>,
    initial: HashMap<String, Span>,
    linkage: HashMap<String, Vec<Span>>,
}

/// Whether a definition that gives a value has something else than a
/// `return` as its last statement.
fn ends_open(definition: Node, src: &[u8]) -> bool {
    let field = |name| definition.child_by_field_name(name);
    let is_void = field("type").is_some_and(|t| text(src, t.start_byte(), t.end_byte()) == "void")
        && field("declarator").is_some_and(|d| d.kind() == "function_declarator");
    let Some(body) = field("body") else { return !is_void };
    let mut cursor = body.walk();
    let last = body.named_children(&mut cursor).filter(|n| n.kind() != "comment").last();
    !is_void && last.is_none_or(|n| n.kind() != "return_statement")
}

impl Index {
    fn items(&mut self, tree: &Tree, src: &[u8]) {
        for item in file_scope_items(tree) {
            match item.kind() {
                "function_definition" => {
                    if let Some(name) = function_name(item, src) {
                        self.linkage.entry(name.clone()).or_default().extend(linkage(item, src));
                        let span = Span { start: item.start_byte(), end: item.end_byte() };
                        self.functions.push(FnDef { name, span, ends_open: ends_open(item, src) });
                    }
                }
                "declaration" => self.declaration(item, src),
                _ => {}
            }
        }
    }

    fn declaration(&mut self, decl: Node, src: &[u8]) {
        let mut cursor = decl.walk();
        let declarators: Vec<Node> = decl.children_by_field_name("declarator", &mut cursor).collect();
        let Some(first) = declarators.first() else { return };
        let prefix = text(src, decl.start_byte(), first.start_byte());
        let is_extern = prefix.split_whitespace().any(|w| w == "extern");
        // Read once and not for each name: one line can declare thousands.
        let linkage = linkage(decl, src);

        for d in &declarators {
            let (inner, has_init) = match d.kind() {
                "init_declarator" => match d.child_by_field_name("declarator") {
                    Some(inner) => (inner, true),
                    None => continue,
                },
                _ => (*d, false),
            };
            let Some((name, is_function)) = declared_name(inner, src) else { continue };
            if !linkage.is_empty() {
                self.linkage.entry(name.clone()).or_default().extend(&linkage);
            }
            if is_function {
                continue;
            }
            if let Some(value) = d.child_by_field_name("value").filter(|_| has_init) {
                let span = Span { start: value.start_byte(), end: value.end_byte() };
                self.initial.entry(name.clone()).or_insert(span);
            }
            let declarator = text(src, inner.start_byte(), inner.end_byte());
            if is_extern && !has_init {
                self.externs.entry(name).or_insert_with(|| format!("{} {declarator};", prefix.trim_end()));
            } else {
                let prefix = if is_extern { prefix.replacen("extern", "", 1) } else { prefix.to_string() };
                self.definitions.entry(name).or_insert_with(|| format!("{} {declarator};", prefix.trim()));
            }
        }
    }
}

/// Where the names of the attributes in `specifier` begin: each item of its
/// list, or what that item calls.
fn attribute_names(specifier: Node) -> Vec<usize> {
    let Some(list) = specifier.named_child(0) else { return Vec::new() };
    let mut cursor = list.walk();
    let name = |item: Node| item.child_by_field_name("function").unwrap_or(item).start_byte();
    list.named_children(&mut cursor).map(name).collect()
}

/// Whether the word at `start` stands behind `struct`, `union` or `enum`. The
/// parser loses sight of that where a line marker stands between the two, and
/// in `__builtin_offsetof(struct job, ...)`.
fn is_tag(src: &str, start: usize) -> bool {
    let mut before = &src[..start];
    loop {
        let code = before.trim_end();
        let line = match before[code.len()..].contains('\n') {
            true => code.rfind('\n').map_or(0, |at| at + 1),
            false => code.len(),
        };
        if !code[line..].trim_start().starts_with('#') {
            let word = code.rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_').map_or(0, |at| at + 1);
            return matches!(&code[word..], "struct" | "union" | "enum");
        }
        before = &code[..line];
    }
}

/// The `static`/`inline` specifiers of a file-scope item, each with the
/// blanks after it.
fn linkage(item: Node, src: &[u8]) -> Vec<Span> {
    let mut found = Vec::new();
    let mut cursor = item.walk();
    for child in item.children(&mut cursor).filter(|c| c.kind() == "storage_class_specifier") {
        if !LINKAGE_SPECIFIERS.contains(&text(src, child.start_byte(), child.end_byte())) {
            continue;
        }
        let mut end = child.end_byte();
        while matches!(src.get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
        found.push(Span { start: child.start_byte(), end });
    }
    found
}

/// Where the target stands in `alias("target")`, when `word` is the `alias`
/// of an attribute.
fn alias_target<'a>(word: Node<'a>, src: &[u8]) -> Option<Node<'a>> {
    if !matches!(text(src, word.start_byte(), word.end_byte()), "alias" | "__alias__") {
        return None;
    }
    let call = word.parent().filter(|n| n.kind() == "call_expression")?;
    call.parent()?.parent().filter(|n| n.kind() == "attribute_specifier")?;
    let string = call.child_by_field_name("arguments")?.named_child(0)?;
    string.named_child(0).filter(|n| n.kind() == "string_content" && string.named_child_count() == 1)
}

/// The name a declarator declares and whether it is a function: the
/// declarator wrapped directly around the name decides (`int *f(void)`
/// declares a function, `int (*f)(void)` a pointer).
fn declared_name(node: Node, src: &[u8]) -> Option<(String, bool)> {
    let (name, function) = declarator_name(node).filter(|(name, _)| name.kind() == "identifier")?;
    Some((text(src, name.start_byte(), name.end_byte()).to_string(), function.is_some()))
}

/// The name in a declarator, a typedef's too, and the function declarator
/// around it when it names a function.
pub(crate) fn declarator_name(mut node: Node) -> Option<(Node, Option<Node>)> {
    let mut innermost = None;
    loop {
        match node.kind() {
            "identifier" | "type_identifier" | "primitive_type" => {
                return Some((node, innermost.filter(|n: &Node| n.kind() == "function_declarator")));
            }
            "parenthesized_declarator" | "attributed_declarator" => {
                let mut cursor = node.walk();
                let next = node.named_children(&mut cursor).find(|c| {
                    !matches!(c.kind(), "attribute_specifier" | "attribute_declaration" | "ms_call_modifier")
                })?;
                node = next;
            }
            "pointer_declarator" | "function_declarator" | "array_declarator" => {
                innermost = Some(node);
                node = node.child_by_field_name("declarator")?;
            }
            _ => return None,
        }
    }
}

fn text(src: &[u8], start: usize, end: usize) -> &str {
    std::str::from_utf8(&src[start..end]).unwrap_or("")
}
