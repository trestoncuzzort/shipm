//! Finds C function definitions in source text with tree-sitter.
//!
//! A tree is as deep as its text nests, and a pull request can nest 60,000
//! parentheses: code that walks one does it in a loop, never by calling
//! itself for a child, or the stack runs out and shipm ends with no receipt.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use tree_sitter::{Node, ParseOptions, Parser, Tree, TreeCursor};

use crate::model::{CFunction, CParam, LineRange};

/// The most time one parse may take. A unit of 50,000 lines takes well
/// under a second; text written to confuse the parser can take hours.
const PARSE_CAP: Duration = Duration::from_secs(30);

/// Parses C source text. Syntax errors do not fail the parse: tree-sitter
/// recovers, and callers decide what an error node means for them.
pub fn parse(src: &str) -> Result<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_c::LANGUAGE.into()).map_err(|e| anyhow!("loading the C grammar: {e}"))?;
    let deadline = Instant::now() + PARSE_CAP;
    let mut in_time = |_: &tree_sitter::ParseState| match Instant::now() < deadline {
        true => ControlFlow::Continue(()),
        false => ControlFlow::Break(()),
    };
    let bytes = src.as_bytes();
    let options = ParseOptions::new().progress_callback(&mut in_time);
    parser
        .parse_with_options(&mut |at, _| bytes.get(at..).unwrap_or_default(), None, Some(options))
        .ok_or_else(|| anyhow!("reading it as C took longer than {} s", PARSE_CAP.as_secs()))
}

/// Moves `cursor` to the next node in source order, parents before their
/// children, passing over the children of the node it is on when `skip` is
/// set. `false` at the end of the tree the cursor was made for.
pub(crate) fn next_node(cursor: &mut TreeCursor, skip: bool) -> bool {
    if !skip && cursor.goto_first_child() {
        return true;
    }
    loop {
        if cursor.goto_next_sibling() {
            return true;
        }
        if !cursor.goto_parent() {
            return false;
        }
    }
}

/// Kinds that hold file-scope items inside preprocessor conditionals.
const PREPROC_CONTAINERS: &[&str] = &["preproc_if", "preproc_ifdef", "preproc_else", "preproc_elif", "preproc_elifdef"];

/// Every item at file scope in source order, those inside preprocessor
/// conditionals among them (only unpreprocessed text has any).
pub(crate) fn file_scope_items(tree: &Tree) -> Vec<Node<'_>> {
    let mut items = Vec::new();
    let mut cursor = tree.walk();
    let mut inside = true;
    while next_node(&mut cursor, !inside) {
        let node = cursor.node();
        inside = PREPROC_CONTAINERS.contains(&node.kind());
        if !inside {
            items.push(node);
        }
    }
    items
}

/// A stretch at file scope that does not read as C: a function defined there
/// is not among the file's functions.
#[derive(Debug)]
pub struct Unread {
    pub lines: LineRange,
    /// The lines of it that hold more than white space and comments.
    pub code: BTreeSet<u32>,
}

/// What a source file says as it is written, before any preprocessing.
#[derive(Debug, Default)]
pub struct Written {
    /// Every function definition, as [`functions`] finds them.
    pub functions: Vec<CFunction>,
    pub unread: Vec<Unread>,
    /// Hashes of everything at file scope that is no function, comments left
    /// out: equal ones mean that only functions can differ.
    pub beside: Vec<String>,
}

impl Written {
    pub fn read(src: &str) -> Result<Written> {
        let tree = parse(src)?;
        let beside = file_scope_items(&tree)
            .into_iter()
            .filter(|n| !matches!(n.kind(), "function_definition" | "comment"))
            .map(|n| token_hash(n, src.as_bytes()))
            .collect();
        Ok(Written { functions: functions_in(&tree, src), unread: unread(&tree), beside })
    }
}

fn unread(tree: &Tree) -> Vec<Unread> {
    let lines = |n: Node| LineRange { start: n.start_position().row as u32 + 1, end: n.end_position().row as u32 + 1 };
    let stretch = |n: Node| {
        let mut code = BTreeSet::new();
        each_token(n, |t| code.extend(lines(t).start..=lines(t).end));
        Unread { lines: lines(n), code }
    };
    if tree.root_node().kind() == "ERROR" {
        return vec![stretch(tree.root_node())];
    }
    file_scope_items(tree).into_iter().filter(|n| n.is_error()).map(stretch).collect()
}

/// Every function definition at file scope, including those inside
/// preprocessor conditionals (`#ifdef ... #endif`) at file scope, in source
/// order. Prototypes are not definitions and are left out.
pub fn functions(src: &str) -> Result<Vec<CFunction>> {
    Ok(functions_in(&parse(src)?, src))
}

/// [`functions`], read from `tree`, the parse of `src`.
pub fn functions_in(tree: &Tree, src: &str) -> Vec<CFunction> {
    let definitions = file_scope_items(tree).into_iter().filter(|n| n.kind() == "function_definition");
    definitions.filter_map(|n| function(n, src.as_bytes())).collect()
}

/// Every function declared at file scope without a body (a prototype), in
/// source order; pointers to functions are variables and are left out.
/// Lines and hashes are those of the whole declaration.
pub fn prototypes(src: &str) -> Result<Vec<CFunction>> {
    Ok(prototypes_in(&parse(src)?, src))
}

/// [`prototypes`], read from `tree`, the parse of `src`.
pub fn prototypes_in(tree: &Tree, src: &str) -> Vec<CFunction> {
    let src = src.as_bytes();
    let mut found = Vec::new();
    for item in file_scope_items(tree).into_iter().filter(|n| n.kind() == "declaration") {
        let mut cursor = item.walk();
        // Read for the first name and not for each: one line can declare
        // thousands.
        let mut shared: Option<CFunction> = None;
        for declarator in item.children_by_field_name("declarator", &mut cursor) {
            let Some((name, declarator, depth)) = prototype(declarator, src) else { continue };
            let shared = shared.get_or_insert_with(|| CFunction {
                name: String::new(),
                start_line: item.start_position().row as u32 + 1,
                end_line: item.end_position().row as u32 + 1,
                is_static: is_static(item, src),
                return_type: with_pointers(&type_words(item, src), 0),
                params: Vec::new(),
                token_hash: token_hash(item, src),
            });
            let list = declarator.child_by_field_name("parameters");
            found.push(CFunction {
                name,
                return_type: with_pointers(std::slice::from_ref(&shared.return_type), depth),
                params: list.map(|list| parameters(list, src)).unwrap_or_default(),
                ..shared.clone()
            });
        }
    }
    found
}

/// How many bytes the types of a unit's declarations take when each name has
/// its type beside it, as readers of a declaration keep them. One line can
/// make that the square of its length: a long structure and many names.
pub fn copied_types(tree: &Tree) -> usize {
    let declarations = file_scope_items(tree).into_iter().filter(|n| n.kind() == "declaration");
    let copied = declarations.map(|item| {
        let mut cursor = item.walk();
        let mut declarators = item.children_by_field_name("declarator", &mut cursor);
        let Some(first) = declarators.next() else { return 0 };
        // The first copy is the text itself.
        (first.start_byte() - item.start_byte()).saturating_mul(declarators.count())
    });
    copied.fold(0, usize::saturating_add)
}

/// The functions a unit declares as never returning: `_Noreturn`,
/// `__attribute__((noreturn))` (or `__noreturn__`) or `[[noreturn]]` on a
/// prototype or a definition.
pub fn no_return_names(src: &str) -> Result<BTreeSet<String>> {
    Ok(no_return_names_in(&parse(src)?, src))
}

/// [`no_return_names`], read from `tree`, the parse of `src`.
pub fn no_return_names_in(tree: &Tree, src: &str) -> BTreeSet<String> {
    let src = src.as_bytes();
    // Words that say a function does not return, from the declaration
    // without a function body.
    let says = |n: Node| {
        let end = n.child_by_field_name("body").map_or(n.end_byte(), |b| b.start_byte());
        let head = String::from_utf8_lossy(&src[n.start_byte()..end]).into_owned();
        head.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|w| matches!(w, "noreturn" | "__noreturn__" | "_Noreturn"))
    };
    let mut names = BTreeSet::new();
    for item in file_scope_items(tree) {
        match item.kind() {
            "declaration" if says(item) => {
                let mut c = item.walk();
                for declarator in item.children_by_field_name("declarator", &mut c) {
                    names.extend(prototype(declarator, src).map(|(name, ..)| name));
                }
            }
            "function_definition" if says(item) => names.extend(function_name(item, src)),
            _ => {}
        }
    }
    names
}

/// The name of the function a declarator declares, its function declarator
/// and the pointer levels of what it returns.
fn prototype<'t>(declarator: Node<'t>, src: &[u8]) -> Option<(String, Node<'t>, usize)> {
    let (fd, depth) = find_function_declarator(declarator)?;
    // `int (*fp)(int)` declares a pointer: the name must sit directly in
    // the function declarator, through parentheses or attributes only.
    let mut inner = fd.child_by_field_name("declarator")?;
    let name = loop {
        match inner.kind() {
            "identifier" => break text(inner, src),
            "parenthesized_declarator" | "attributed_declarator" => inner = first_declarator_child(inner)?,
            _ => return None,
        }
    };
    Some((name, fd, depth))
}

fn is_static(item: Node, src: &[u8]) -> bool {
    let mut cursor = item.walk();
    let found = item.children(&mut cursor).any(|c| c.kind() == "storage_class_specifier" && text(c, src) == "static");
    found
}

/// The name a `function_definition` node defines.
pub(crate) fn function_name(def: Node, src: &[u8]) -> Option<String> {
    let (decl, _) = find_function_declarator(def.child_by_field_name("declarator")?)?;
    identifier_in(decl.child_by_field_name("declarator")?, src)
}

fn function(def: Node, src: &[u8]) -> Option<CFunction> {
    let (decl, depth) = find_function_declarator(def.child_by_field_name("declarator")?)?;
    let name = identifier_in(decl.child_by_field_name("declarator")?, src)?;

    let base = type_words(def, src);

    let params = decl.child_by_field_name("parameters").map(|list| parameters(list, src)).unwrap_or_default();

    Some(CFunction {
        name,
        start_line: def.start_position().row as u32 + 1,
        end_line: def.end_position().row as u32 + 1,
        is_static: is_static(def, src),
        return_type: with_pointers(&base, depth),
        params,
        token_hash: token_hash(def, src),
    })
}

/// The type words of a definition (qualifiers and the type), in source order.
fn type_words(def: Node, src: &[u8]) -> Vec<String> {
    let ty = def.child_by_field_name("type");
    let mut parts = Vec::new();
    let mut cursor = def.walk();
    for child in def.children(&mut cursor) {
        if child.kind() == "type_qualifier" || Some(child) == ty {
            parts.push(text(child, src));
        }
    }
    parts
}

/// Walks pointer, parenthesised and attributed declarators down to the
/// function declarator, counting pointer levels of the return type.
fn find_function_declarator(mut node: Node) -> Option<(Node, usize)> {
    let mut depth = 0;
    loop {
        match node.kind() {
            "function_declarator" => return Some((node, depth)),
            "pointer_declarator" => {
                depth += 1;
                node = node.child_by_field_name("declarator")?;
            }
            "parenthesized_declarator" | "attributed_declarator" => {
                node = first_declarator_child(node)?;
            }
            _ => return None,
        }
    }
}

fn first_declarator_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let found = node
        .named_children(&mut cursor)
        .find(|c| !matches!(c.kind(), "ms_call_modifier" | "attribute_specifier" | "attribute_declaration"));
    found
}

/// The name a declarator declares: the first identifier in it.
fn identifier_in(node: Node, src: &[u8]) -> Option<String> {
    let mut cursor = node.walk();
    loop {
        if cursor.node().kind() == "identifier" {
            return Some(text(cursor.node(), src));
        }
        if !next_node(&mut cursor, false) {
            return None;
        }
    }
}

fn parameters(list: Node, src: &[u8]) -> Vec<CParam> {
    let mut out = Vec::new();
    let mut cursor = list.walk();
    for child in list.named_children(&mut cursor) {
        match child.kind() {
            "parameter_declaration" => out.push(parameter(child, src)),
            "variadic_parameter" => out.push(CParam { name: "...".into(), type_text: "...".into() }),
            _ => {}
        }
    }
    // `(void)` declares no parameters.
    if out.len() == 1 && out[0].name.is_empty() && out[0].type_text == "void" {
        out.clear();
    }
    out
}

fn parameter(decl: Node, src: &[u8]) -> CParam {
    let mut base = Vec::new();
    let mut declarator = None;
    let mut cursor = decl.walk();
    let mut more = cursor.goto_first_child();
    while more {
        let child = cursor.node();
        match cursor.field_name() {
            Some("declarator") => declarator = Some(child),
            Some("type") => base.push(text(child, src)),
            _ if child.kind() == "type_qualifier" => base.push(text(child, src)),
            _ => {}
        }
        more = cursor.goto_next_sibling();
    }

    let mut depth = 0;
    let mut name = String::new();
    let mut node = declarator;
    while let Some(n) = node {
        match n.kind() {
            "identifier" => {
                name = text(n, src);
                node = None;
            }
            "pointer_declarator" | "abstract_pointer_declarator" | "array_declarator" | "abstract_array_declarator" => {
                depth += 1;
                node = n.child_by_field_name("declarator");
            }
            "parenthesized_declarator" | "attributed_declarator" => node = first_declarator_child(n),
            "function_declarator" | "abstract_function_declarator" => {
                // A function pointer: keep its full spelling, minus the name.
                let name = identifier_in(n, src).unwrap_or_default();
                let full = text(decl, src);
                let type_text = if name.is_empty() { full } else { full.replacen(&name, "", 1) };
                return CParam { name, type_text: normalise(&type_text) };
            }
            _ => node = None,
        }
    }
    CParam { name, type_text: with_pointers(&base, depth) }
}

fn with_pointers(base: &[String], depth: usize) -> String {
    let mut s = normalise(&base.join(" "));
    if depth > 0 {
        s.push(' ');
        s.push_str(&"*".repeat(depth));
    }
    s
}

/// Collapses runs of whitespace into single spaces.
fn normalise(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text(node: Node, src: &[u8]) -> String {
    node.utf8_text(src).unwrap_or("").to_string()
}

/// Visits the leaves under `node` in order, comments left out.
fn each_token<'t>(node: Node<'t>, mut visit: impl FnMut(Node<'t>)) {
    let mut cursor = node.walk();
    loop {
        let n = cursor.node();
        let is_comment = n.kind() == "comment";
        if !is_comment && n.child_count() == 0 {
            visit(n);
        }
        if !next_node(&mut cursor, is_comment) {
            break;
        }
    }
}

/// SHA-256 of the node's leaf tokens joined by single spaces, comments left out.
fn token_hash(node: Node, src: &[u8]) -> String {
    let mut tokens: Vec<&str> = Vec::new();
    each_token(node, |n| {
        let t = n.utf8_text(src).unwrap_or("").trim();
        if !t.is_empty() {
            tokens.push(t);
        }
    });
    hex::encode(Sha256::digest(tokens.join(" ").as_bytes()))
}
