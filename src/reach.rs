//! Which changed lines the check reached.
//!
//! `same` holds for the inputs within the bounds. When none of them runs a
//! changed line, it says nothing about the change. So after a `same` the
//! model checker gets the pair once more, with the new version changed in one
//! way: each changed statement first sets a mark of its own. Where the two
//! versions are compared it is then asked which marks can be set, and whether
//! any input gets there at all. A line counts as reached only when an input
//! runs it and goes on to the comparison: a run that a bound cuts short right
//! after the line compares nothing.
//!
//! Lines are the project's own. The parse of the source file says which of
//! them hold code, and the unit's line table which statements came from them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::ops::Range;

use anyhow::Result;
use tree_sitter::{Node, Tree};

use crate::cbmc::{CbmcResult, Status};
use crate::cfuncs::{file_scope_items, function_name, parse};
use crate::model::LineRange;
use crate::names::Tag;
use crate::origin::Origins;

/// A changed line of the source file that holds code of the function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedLine {
    pub line: u32,
    /// The first line whose code this one may continue: a macro call over
    /// several lines becomes code of its first one. No directive (`#if`)
    /// lies between the two.
    from: u32,
    /// More than one statement is written on it (`if (n > 99) return 0;`).
    several: bool,
}

/// The changed lines of `name` in its source file `src`. `None` when the file
/// numbers its lines itself (`#line`) or takes the function's body from
/// another file: a statement's line then says nothing about where it is.
pub fn changed_lines(src: &str, changed: &[LineRange], name: &str) -> Result<Option<Vec<ChangedLine>>> {
    let tree = parse(src)?;
    let directives = directives(src);
    if directives.values().any(|word| word.is_empty() || word == "line" || word.starts_with(|c: char| c.is_numeric())) {
        return Ok(None);
    }
    let mut lines = Vec::new();
    for def in definitions(&tree, src, name) {
        let (first, last) = (line_of(def.start_position().row), line_of(def.end_position().row));
        if directives.range(first..=last).any(|(_, word)| word.starts_with("include")) {
            return Ok(None);
        }
        let mut owners: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let body = Body::read(def, src);
        for token in body.tokens.iter().filter(|t| t.word) {
            for line in token.lines.clone() {
                let on_line = owners.entry(line).or_default();
                if !body.marks[token.mark].is_operand() {
                    on_line.insert(token.mark);
                }
            }
        }
        for (line, statements) in owners {
            let next = changed.partition_point(|r| r.end < line);
            if directives.contains_key(&line) || changed.get(next).is_none_or(|r| r.start > line) {
                continue;
            }
            let from = directives.range(first..line).next_back().map_or(first, |(directive, _)| directive + 1);
            lines.push(ChangedLine { line, from, several: statements.len() > 1 });
        }
    }
    lines.sort_by_key(|l| l.line);
    Ok(Some(lines))
}

/// The lines that belong to preprocessor directives, each with the
/// directive's name.
fn directives(src: &str) -> BTreeMap<u32, String> {
    let mut found = BTreeMap::new();
    let mut continues: Option<String> = None;
    for (row, line) in src.lines().enumerate() {
        // A comment may come before the `#`, which C also spells in two
        // other ways.
        let word = continues.take().or_else(|| {
            line.split("*/").find_map(|part| {
                let rest = ["#", "%:", "??="].iter().find_map(|hash| part.trim_start().strip_prefix(hash))?;
                Some(rest.trim_start().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
            })
        });
        if let Some(word) = word {
            continues = line.trim_end().ends_with('\\').then(|| word.clone());
            found.insert(line_of(row), word);
        }
    }
    found
}

/// The function to call where the two versions are compared.
pub const COMPARED: &str = "shipm_compared";

/// The one to call where the new version's run ends in a failed `assert` or a
/// call that does not return.
pub const ENDED: &str = "shipm_ended";

/// What the model checker is asked about one function's changed lines.
pub struct Questions {
    /// The new unit with the marks in it, whose names carry the check's tag:
    /// the code under check must not set one.
    pub unit: String,
    /// The functions that ask, for after the unit. Generated text, which has
    /// yet to get the tag.
    pub asks: String,
    /// `None` when the lines cannot be asked about.
    lines: Option<Vec<Line>>,
}

/// A changed line and the marks that say whether it is reached.
struct Line {
    line: u32,
    marks: BTreeSet<usize>,
    /// Every mark must be set, not only one.
    all: bool,
}

impl Questions {
    /// Only whether an input reaches the comparison.
    pub fn none(unit: &str) -> Questions {
        Questions { unit: unit.to_string(), asks: asks(&BTreeSet::new()), lines: None }
    }

    /// The questions about `changed`, lines of the file `path`, for the
    /// function `name` in `unit`, whose lines are those of `origins`. `name`
    /// is the one it has in `unit`.
    pub fn new(
        unit: &str,
        origins: &Origins,
        path: &str,
        name: &str,
        changed: &[ChangedLine],
        tag: &Tag,
    ) -> Result<Questions> {
        let tree = parse(unit)?;
        let defs = definitions(&tree, unit, name);
        // A mark in code that did not read as C could change what it does.
        let [def] = defs[..] else { return Ok(Questions::none(unit)) };
        if def.has_error() {
            return Ok(Questions::none(unit));
        }
        let body = Body::read(def, unit);
        let mut code: BTreeMap<u32, Vec<&Token>> = BTreeMap::new();
        for token in &body.tokens {
            if let Some((file, line)) = origins.at(token.lines.start) {
                // A name that starts with `-` or `@` was given to gcc as `./-x.c`.
                if file.strip_prefix("./").unwrap_or(file) == path {
                    code.entry(line).or_default().push(token);
                }
            }
        }
        let lines = changed
            .iter()
            .map(|c| {
                // Code the preprocessor dropped has no mark: nothing reaches it.
                let tokens = code.range(c.from..=c.line).next_back().map(|(_, t)| t.as_slice()).unwrap_or_default();
                let words = tokens.iter().any(|t| t.word);
                let marks = tokens.iter().filter(|t| t.word == words).map(|t| t.mark);
                let (operands, statements): (BTreeSet<usize>, BTreeSet<usize>) =
                    marks.partition(|m| body.marks[*m].is_operand());
                // A part of a condition decides only for a line it has to itself.
                match statements.is_empty() {
                    true => Line { line: c.line, marks: operands, all: false },
                    false => Line { line: c.line, marks: statements, all: c.several },
                }
            })
            .collect();
        Ok(Questions::write(unit, &body.marks, lines, tag))
    }

    fn write(unit: &str, marks: &[Mark], lines: Vec<Line>, tag: &Tag) -> Questions {
        let used: BTreeSet<usize> = lines.iter().flat_map(|l| l.marks.iter().copied()).collect();
        let mut edits: Vec<(usize, i64, String)> = Vec::new();
        let mut declared = String::new();
        for &k in &used {
            let name = tag.apply(&format!("shipm_mark_{k}"));
            let _ = write!(declared, "unsigned char {name}; ");
            // At one place, what closes comes before what opens, and the
            // inner of two closes first and opens last.
            let order = k as i64 + 1;
            let mut around = |at: &Range<usize>, before: String, after: &str| {
                edits.push((at.start, order, before));
                edits.push((at.end, -order, after.replace("MARK", &name)));
            };
            match &marks[k] {
                Mark::Before(at) => edits.push((*at, order, format!(" {name} = 1; "))),
                Mark::Block(at) => around(at, format!("{{ {name} = 1; "), " }"),
                Mark::Operand(at) => around(at, format!("({name} = 1, "), ")"),
                Mark::Branch(at, true) => around(at, "(".into(), " ? (MARK = 1, 1) : 0)"),
                Mark::Branch(at, false) => around(at, "(".into(), " ? 1 : (MARK = 1, 0))"),
            }
        }
        edits.sort();
        let mut text = declared;
        let mut last = 0;
        for (at, _, insert) in edits {
            text.push_str(&unit[last..at]);
            text.push_str(&insert);
            last = at;
        }
        text.push_str(&unit[last..]);
        Questions { unit: text, asks: asks(&used), lines: Some(lines) }
    }

    /// What the model checker answered; `None` when it did not finish.
    pub fn read(&self, found: &CbmcResult) -> Option<Answer> {
        // An assertion that fails is a place some input reaches.
        let mut reached: HashMap<&str, bool> = HashMap::new();
        for p in found.properties.iter().filter(|_| !found.timed_out) {
            match p.status {
                Status::Failure => reached.insert(&p.description, true),
                Status::Success => reached.insert(&p.description, false),
                Status::Unknown => None,
            };
        }
        let asked = |what: &str| reached.get(what).copied();
        let mark = |k: &usize| asked(&format!("shipm.mark.{k}"));
        let unreached = self.lines.as_ref().and_then(|lines| {
            let mut unreached = BTreeSet::new();
            for l in lines {
                let set: Vec<bool> = l.marks.iter().map(mark).collect::<Option<_>>()?;
                let is_reached = if l.all { set.iter().all(|r| *r) } else { set.contains(&true) };
                if !is_reached {
                    unreached.insert(l.line);
                }
            }
            Some(unreached.into_iter().collect())
        });
        Some(Answer {
            compared: asked("shipm.compared")?,
            // Nothing asks where no run can end that way.
            ended: asked("shipm.ended").unwrap_or(false),
            unreached,
        })
    }
}

/// The functions that ask about the marks in `used`.
fn asks(used: &BTreeSet<usize>) -> String {
    let mut s = String::from("\nvoid shipm_ask_marks(void)\n{\n");
    for k in used {
        let _ = writeln!(s, "  __CPROVER_assert(!shipm_mark_{k}, \"shipm.mark.{k}\");");
    }
    s.push_str("}\n");
    for (function, place) in [(COMPARED, "compared"), (ENDED, "ended")] {
        let _ = write!(
            s,
            "\nvoid {function}(void)\n{{\n  __CPROVER_assert(0, \"shipm.{place}\");\n  shipm_ask_marks();\n}}\n"
        );
    }
    s
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Some input gets through both versions to the comparison.
    pub compared: bool,
    /// Some input ends the new version's run in a failed `assert` or a call
    /// that does not return.
    pub ended: bool,
    /// The changed lines no input reaches, sorted; `None` when that is not
    /// known.
    pub unreached: Option<Vec<u32>>,
}

/// How a mark is set, by byte positions in the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mark {
    /// A statement of its own, before a statement in a list of them.
    Before(usize),
    /// In a block with the one statement there: the body of an `if`.
    Block(Range<usize>),
    /// When this expression is evaluated: the right side of `&&` or `||`, a
    /// `do` loop's condition, a `for` loop's step.
    Operand(Range<usize>),
    /// When this condition of `?:` is true, or is false. The branches stay as
    /// they are, since a null pointer constant in a comma expression is none.
    Branch(Range<usize>, bool),
}

impl Mark {
    fn is_operand(&self) -> bool {
        matches!(self, Mark::Operand(_) | Mark::Branch(..))
    }
}

/// A piece of code: the lines it is on, and the mark set on the way to it.
#[derive(Debug)]
struct Token {
    lines: Range<u32>,
    mark: usize,
    /// A name, a number, a keyword or an operator that computes, where
    /// brackets and separators only hold these together.
    word: bool,
}

/// Where a node stands, which decides how a mark goes before it.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// In a list of statements.
    List,
    /// The one statement of an `if`, an `else`, a loop or a label.
    Single,
    /// No statement, or one that is marked already.
    Inside,
}

/// A function definition's tokens, and every mark that could be set in it.
struct Body {
    marks: Vec<Mark>,
    tokens: Vec<Token>,
}

impl Body {
    fn read(def: Node, src: &str) -> Body {
        // Mark 0 is the function's own: set when it is entered.
        let entry = def.child_by_field_name("body").map_or(def.end_byte(), |b| b.start_byte() + 1);
        let mut body = Body { marks: vec![Mark::Before(entry)], tokens: Vec::new() };
        // Each node with the mark it is under, where it stands, and whether
        // an assignment may be written into an expression there.
        let mut todo = vec![(def, 0, Place::Inside, false)];
        while let Some((node, mut mark, place, mut free)) = todo.pop() {
            let kind = node.kind();
            if kind == "comment" || node.start_byte() == node.end_byte() {
                continue;
            }
            if node.child_count() == 0 {
                body.token(node, mark);
                continue;
            }
            let is_statement = kind.ends_with("_statement") || matches!(kind, "declaration" | "type_definition");
            let mut cursor = node.walk();
            let children: Vec<Node> = node.children(&mut cursor).collect();
            let colon = children.iter().position(|c| c.kind() == ":");
            if is_statement {
                let is_constant =
                    kind == "case_statement" || children.iter().any(|c| c.kind() == "storage_class_specifier");
                free = !is_constant;
                // A label's mark, and an `else`'s, is that of its statement.
                if place != Place::Inside && !matches!(kind, "compound_statement" | "labeled_statement") {
                    mark = body.mark(match (kind, colon, place) {
                        ("case_statement", Some(colon), Place::List) => Mark::Before(children[colon].end_byte()),
                        (_, _, Place::List) => Mark::Before(node.start_byte()),
                        _ => Mark::Block(node.byte_range()),
                    });
                }
            } else {
                free &= holds_expressions(node, src);
            }
            let field = |name: &str| node.child_by_field_name(name);
            // Children with a mark of their own.
            let mut marked: HashMap<usize, usize> = HashMap::new();
            match kind {
                "else_clause" | "labeled_statement" => {
                    let from = colon.map_or(1, |c| c + 1);
                    if let Some(child) = children[from.min(children.len())..].iter().find(|c| c.kind() != "comment") {
                        mark = body.mark(match child.kind() {
                            "declaration" => Mark::Before(child.start_byte()),
                            _ => Mark::Block(child.byte_range()),
                        });
                    }
                }
                "do_statement" => {
                    if let Some(condition) = field("condition") {
                        let own = body.mark(Mark::Operand(condition.byte_range()));
                        marked.insert(condition.id(), own);
                        marked.extend(children.iter().filter(|c| c.kind() == "while").map(|c| (c.id(), own)));
                    }
                }
                "for_statement" => {
                    if let Some(step) = field("update") {
                        marked.insert(step.id(), body.mark(Mark::Operand(step.byte_range())));
                    }
                }
                "binary_expression" if free => {
                    let lazy = field("operator").is_some_and(|o| matches!(o.kind(), "&&" | "||"));
                    if let Some(right) = field("right").filter(|_| lazy) {
                        marked.insert(right.id(), body.mark(Mark::Operand(right.byte_range())));
                    }
                }
                "conditional_expression" if free => {
                    let parts = (field("condition"), field("consequence"), field("alternative"));
                    if let (Some(condition), Some(yes), Some(no)) = parts {
                        for (branch, when) in [(yes, true), (no, false)] {
                            marked.insert(branch.id(), body.mark(Mark::Branch(condition.byte_range(), when)));
                        }
                    }
                }
                _ => {}
            }
            let ones = [field("body"), field("consequence").filter(|_| kind == "if_statement")];
            for (i, child) in children.iter().enumerate().rev() {
                let place = match kind {
                    "compound_statement" => Place::List,
                    "case_statement" if colon.is_some_and(|c| i > c) => Place::List,
                    // The statements between `#if` and `#endif`, in a source file.
                    _ if kind.starts_with("preproc_") => place,
                    _ if ones.contains(&Some(*child)) && kind != "switch_statement" => Place::Single,
                    _ => Place::Inside,
                };
                todo.push((*child, marked.get(&child.id()).copied().unwrap_or(mark), place, free));
            }
        }
        body
    }

    fn mark(&mut self, mark: Mark) -> usize {
        self.marks.push(mark);
        self.marks.len() - 1
    }

    fn token(&mut self, node: Node, mark: usize) {
        if matches!(node.kind(), "{" | "}") {
            return;
        }
        let word = !matches!(node.kind(), "(" | ")" | "[" | "]" | ";" | "," | ":" | "?" | "&&" | "||");
        let lines = line_of(node.start_position().row)..line_of(node.end_position().row) + 1;
        self.tokens.push(Token { lines, mark, word });
    }
}

/// Whether an assignment may stand in the expressions right inside `node`:
/// not in a constant, and not where nothing is evaluated (`sizeof`).
fn holds_expressions(node: Node, src: &str) -> bool {
    match node.kind() {
        "call_expression" => !src[node.start_byte()..].starts_with("__builtin_"),
        "parenthesized_expression"
        | "binary_expression"
        | "conditional_expression"
        | "assignment_expression"
        | "comma_expression"
        | "unary_expression"
        | "update_expression"
        | "cast_expression"
        | "pointer_expression"
        | "subscript_expression"
        | "field_expression"
        | "argument_list"
        | "init_declarator"
        | "initializer_list" => true,
        _ => false,
    }
}

/// The definitions of `name` in `src`: more than one only between `#if` and
/// `#else` of a source file.
fn definitions<'t>(tree: &'t Tree, src: &str, name: &str) -> Vec<Node<'t>> {
    let named =
        |n: &Node| n.kind() == "function_definition" && function_name(*n, src.as_bytes()).as_deref() == Some(name);
    file_scope_items(tree).into_iter().filter(named).collect()
}

fn line_of(row: usize) -> u32 {
    row as u32 + 1
}
