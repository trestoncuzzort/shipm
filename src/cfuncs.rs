//! Finds C function definitions in source text with tree-sitter.

use std::collections::BTreeSet;

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use tree_sitter::{Node, Parser, Tree};

use crate::model::{CFunction, CParam};

/// Parses C source text. Syntax errors do not fail the parse: tree-sitter
/// recovers, and callers decide what an error node means for them.
pub fn parse(src: &str) -> Result<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_c::LANGUAGE.into()).map_err(|e| anyhow!("loading the C grammar: {e}"))?;
    parser.parse(src, None).ok_or_else(|| anyhow!("the C parser returned no tree"))
}

/// Every function definition at file scope, including those inside
/// preprocessor conditionals (`#ifdef ... #endif`) at file scope, in source
/// order. Prototypes are not definitions and are left out.
pub fn functions(src: &str) -> Result<Vec<CFunction>> {
    Ok(functions_in(&parse(src)?, src))
}

/// [`functions`], read from `tree`, the parse of `src`.
pub fn functions_in(tree: &Tree, src: &str) -> Vec<CFunction> {
    let mut found = Vec::new();
    collect(tree.root_node(), src.as_bytes(), &mut found);
    found
}

/// Every function declared at file scope without a body (a prototype), in
/// source order; pointers to functions are variables and are left out.
/// Lines and hashes are those of the whole declaration.
pub fn prototypes(src: &str) -> Result<Vec<CFunction>> {
    Ok(prototypes_in(&parse(src)?, src))
}

/// [`prototypes`], read from `tree`, the parse of `src`.
pub fn prototypes_in(tree: &Tree, src: &str) -> Vec<CFunction> {
    let mut found = Vec::new();
    collect_prototypes(tree.root_node(), src.as_bytes(), &mut found);
    found
}

/// The functions a unit declares as never returning: `_Noreturn`,
/// `__attribute__((noreturn))` (or `__noreturn__`) or `[[noreturn]]` on a
/// prototype or a definition.
pub fn no_return_names(src: &str) -> Result<BTreeSet<String>> {
    Ok(no_return_names_in(&parse(src)?, src))
}

/// [`no_return_names`], read from `tree`, the parse of `src`.
pub fn no_return_names_in(tree: &Tree, src: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_no_return(tree.root_node(), src.as_bytes(), &mut names);
    names
}

fn collect_no_return(node: Node, src: &[u8], out: &mut BTreeSet<String>) {
    // Words that say a function does not return, from the declaration
    // without a function body.
    let says = |n: Node| {
        let end = n.child_by_field_name("body").map_or(n.end_byte(), |b| b.start_byte());
        let head = String::from_utf8_lossy(&src[n.start_byte()..end]).into_owned();
        head.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|w| matches!(w, "noreturn" | "__noreturn__" | "_Noreturn"))
    };
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "declaration" if says(child) => {
                let mut c = child.walk();
                for declarator in child.children_by_field_name("declarator", &mut c) {
                    if let Some(f) = prototype(child, declarator, src) {
                        out.insert(f.name);
                    }
                }
            }
            "function_definition" if says(child) => {
                if let Some(name) = function_name(child, src) {
                    out.insert(name);
                }
            }
            k if PREPROC_CONTAINERS.contains(&k) => collect_no_return(child, src, out),
            _ => {}
        }
    }
}

/// Kinds that hold file-scope items inside preprocessor conditionals.
const PREPROC_CONTAINERS: &[&str] = &["preproc_if", "preproc_ifdef", "preproc_else", "preproc_elif", "preproc_elifdef"];

fn collect(node: Node, src: &[u8], out: &mut Vec<CFunction>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_definition" => {
                if let Some(f) = function(child, src) {
                    out.push(f);
                }
            }
            k if PREPROC_CONTAINERS.contains(&k) => collect(child, src, out),
            _ => {}
        }
    }
}

fn collect_prototypes(node: Node, src: &[u8], out: &mut Vec<CFunction>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "declaration" => {
                let mut c = child.walk();
                for declarator in child.children_by_field_name("declarator", &mut c) {
                    if let Some(f) = prototype(child, declarator, src) {
                        out.push(f);
                    }
                }
            }
            k if PREPROC_CONTAINERS.contains(&k) => collect_prototypes(child, src, out),
            _ => {}
        }
    }
}

fn prototype(decl: Node, declarator: Node, src: &[u8]) -> Option<CFunction> {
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
    let mut cursor = decl.walk();
    let is_static =
        decl.children(&mut cursor).any(|c| c.kind() == "storage_class_specifier" && text(c, src) == "static");
    let params = fd.child_by_field_name("parameters").map(|list| parameters(list, src)).unwrap_or_default();
    Some(CFunction {
        name,
        start_line: decl.start_position().row as u32 + 1,
        end_line: decl.end_position().row as u32 + 1,
        is_static,
        return_type: with_pointers(&type_words(decl, src), depth),
        params,
        token_hash: token_hash(decl, src),
    })
}

/// The name a `function_definition` node defines.
pub(crate) fn function_name(def: Node, src: &[u8]) -> Option<String> {
    let (decl, _) = find_function_declarator(def.child_by_field_name("declarator")?)?;
    identifier_in(decl.child_by_field_name("declarator")?, src)
}

fn function(def: Node, src: &[u8]) -> Option<CFunction> {
    let (decl, depth) = find_function_declarator(def.child_by_field_name("declarator")?)?;
    let name = identifier_in(decl.child_by_field_name("declarator")?, src)?;

    let mut cursor = def.walk();
    let is_static =
        def.children(&mut cursor).any(|c| c.kind() == "storage_class_specifier" && text(c, src) == "static");
    let base = type_words(def, src);

    let params = decl.child_by_field_name("parameters").map(|list| parameters(list, src)).unwrap_or_default();

    Some(CFunction {
        name,
        start_line: def.start_position().row as u32 + 1,
        end_line: def.end_position().row as u32 + 1,
        is_static,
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
    if node.kind() == "identifier" {
        return Some(text(node, src));
    }
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    children.into_iter().find_map(|c| identifier_in(c, src))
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
    for (idx, child) in decl.children(&mut cursor).enumerate() {
        let field = decl.field_name_for_child(idx as u32);
        match field {
            Some("declarator") => declarator = Some(child),
            Some("type") => base.push(text(child, src)),
            _ if child.kind() == "type_qualifier" => base.push(text(child, src)),
            _ => {}
        }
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

/// SHA-256 of the node's leaf tokens joined by single spaces, comments left out.
fn token_hash(node: Node, src: &[u8]) -> String {
    let mut tokens: Vec<&str> = Vec::new();
    let mut cursor = node.walk();
    'walk: loop {
        let n = cursor.node();
        let is_comment = n.kind() == "comment";
        if !is_comment && n.child_count() == 0 {
            let t = n.utf8_text(src).unwrap_or("").trim();
            if !t.is_empty() {
                tokens.push(t);
            }
        }
        if !is_comment && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                continue 'walk;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    hex::encode(Sha256::digest(tokens.join(" ").as_bytes()))
}
