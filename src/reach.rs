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
//!
//! A function is also compared when only something it reaches changed. The
//! lines asked about are therefore those of every definition of the file that
//! it runs or reads: its own, a helper's, an entry of a table. A change that
//! no such line shows (a macro, a type, a header) leaves the answer open, and
//! then none is given: an empty list would say that every line was reached.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::ops::Range;

use anyhow::Result;
use tree_sitter::{Node, Tree};

use crate::cbmc::{CbmcResult, Status};
use crate::cfuncs::{file_scope_items, function_name, parse};
use crate::changed::is_file;
use crate::ctypes::{Kind, Typedefs};
use crate::model::{FileChange, LineRange};
use crate::names::{Tag, NEW_SUFFIX};
use crate::origin::Origins;
use crate::parsed::ParsedUnit;
use crate::probe::{each_node, tokens};
use crate::rename::declarator_name;
use crate::uses::{code, Behind, Differs};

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
    let Some(source) = Source::read(src)? else { return Ok(None) };
    Ok(source.definition(changed, name).map(|d| d.changed))
}

/// The head revision's text of a file.
struct Source<'a> {
    text: &'a str,
    tree: Tree,
    directives: BTreeMap<u32, String>,
}

/// Where a source file defines a name.
struct Defined {
    /// The lines of each definition: more than one only between `#if` and
    /// `#else`.
    lines: Vec<LineRange>,
    changed: Vec<ChangedLine>,
}

impl<'a> Source<'a> {
    /// `None` when the file numbers its lines itself.
    fn read(text: &'a str) -> Result<Option<Source<'a>>> {
        let directives = directives(text);
        let numbers = |word: &String| word.is_empty() || word == "line" || word.starts_with(|c: char| c.is_numeric());
        if directives.values().any(numbers) {
            return Ok(None);
        }
        Ok(Some(Source { text, tree: parse(text)?, directives }))
    }

    /// `None` when part of a definition is in another file.
    fn definition(&self, changed: &[LineRange], name: &str) -> Option<Defined> {
        let Source { text: src, tree, directives } = self;
        let mut lines = Vec::new();
        let mut spans = Vec::new();
        for def in definitions(tree, src, name) {
            let (first, last) = (line_of(def.start_position().row), line_of(def.end_position().row));
            if directives.range(first..=last).any(|(_, word)| word.starts_with("include")) {
                return None;
            }
            spans.push(LineRange { start: first, end: last });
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
        Some(Defined { lines: spans, changed: lines })
    }
}

impl ChangedLine {
    /// The line whose code this one is part of, among those that have any.
    fn compiled<T>(&self, code: &BTreeMap<u32, T>) -> Option<u32> {
        code.range(self.from..=self.line).next_back().map(|(line, _)| *line)
    }
}

/// Everything the check asks about for one function.
#[derive(Debug, Default)]
pub struct Asked {
    /// The functions it runs in the new version.
    functions: BTreeSet<String>,
    parts: Vec<Part>,
}

/// The changed lines of one definition.
#[derive(Debug)]
struct Part {
    name: String,
    lines: Vec<ChangedLine>,
    /// For a variable, what it was.
    variable: Option<Variable>,
}

#[derive(Debug)]
struct Variable {
    shape: Shape,
    /// Its type or its size is another one than before.
    redeclared: bool,
    /// The entries of the old version's value.
    was: Vec<String>,
}

/// What reading a variable by its name reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// All of it.
    One,
    /// With an index, one entry of its value. `flat` says that no entry
    /// stands for a row or a structure without braces of its own.
    Entries {
        flat: bool,
    },
    Other,
}

/// What to ask about `name`, a function of the file `change` is about, whose
/// head revision reads `source`. `None` when it reaches a change that no line
/// of a definition in the file shows.
pub fn asked(
    name: &str,
    change: &FileChange,
    source: &str,
    old: &ParsedUnit,
    new: &ParsedUnit,
    differs: &Differs,
) -> Result<Option<Asked>> {
    let Behind { functions, definitions, others } = differs.behind(new, &change.path, name);
    if others {
        return Ok(None);
    }
    let Some(source) = Source::read(source)? else { return Ok(None) };
    let (was, is) = (compiled(old, &change.old_path), compiled(new, &change.path));
    let elsewhere = changed_elsewhere(change, &was, &is, source.text.lines().count() as u32);
    let mut parts = Vec::new();
    for (definition, differs) in definitions {
        let Some(Defined { lines, mut changed }) = source.definition(&change.new_ranges, &definition) else {
            return Ok(None);
        };
        if differs {
            // Its code changed. A line that did not, but for a macro in it,
            // is no changed line, and the macro's is not known.
            let asked: BTreeSet<u32> = changed.iter().filter_map(|l| l.compiled(&is)).collect();
            let is_known = |l: &LineRange| elsewhere.range(l.start..=l.end).all(|line| asked.contains(line));
            if lines.is_empty() || !lines.iter().all(is_known) {
                return Ok(None);
            }
        } else if definition != name {
            // Its code is what it was, but for what is not compiled.
            changed.retain(|l| l.compiled(&is).is_none());
        }
        if !changed.is_empty() {
            let variable = (!functions.contains(&definition)).then(|| Variable::read(&definition, old, new));
            parts.push(Part { name: definition, lines: changed, variable });
        }
    }
    Ok(Some(Asked { functions, parts }))
}

/// The code of a unit by the line of the file at `path` it comes from.
fn compiled(unit: &ParsedUnit, path: &str) -> BTreeMap<u32, String> {
    let mut found: BTreeMap<u32, String> = BTreeMap::new();
    let mut at = 0;
    for (text, row) in unit.unit.text().split_inclusive('\n').zip(1..) {
        let span = at..at + text.len();
        at = span.end;
        if let Some((_, line)) = unit.origins.at(row).filter(|(file, _)| is_file(file, path) && !text.trim().is_empty())
        {
            found.entry(line).or_default().push_str(&code(unit, Some(path), &span));
        }
    }
    found
}

/// The lines, of `count` in the new source, that the change leaves as they
/// are and that become other code than before.
fn changed_elsewhere(
    change: &FileChange,
    was: &BTreeMap<u32, String>,
    is: &BTreeMap<u32, String>,
    count: u32,
) -> BTreeSet<u32> {
    // Without the changed lines, the two sources are the same line by line.
    let pairs = unchanged(&change.old_ranges).zip(unchanged(&change.new_ranges)).take_while(|(_, new)| *new <= count);
    pairs.filter(|(old, new)| was.get(old) != is.get(new)).map(|(_, new)| new).collect()
}

/// The numbers of the lines outside `changed`, from 1 on without an end.
fn unchanged(changed: &[LineRange]) -> impl Iterator<Item = u32> + '_ {
    let mut ranges = changed.iter().peekable();
    let mut next = 1u32;
    std::iter::from_fn(move || {
        while let Some(range) = ranges.next_if(|r| r.start <= next) {
            next = next.max(range.end.saturating_add(1));
        }
        let line = next;
        next = next.saturating_add(1);
        Some(line)
    })
}

impl Variable {
    fn read(name: &str, old: &ParsedUnit, new: &ParsedUnit) -> Variable {
        let [was, is] = [old, new].map(|unit| unit.unit.file_scope_variables().remove(name));
        let value = old.unit.initial_value(name).map(|span| &old.unit.text()[span]);
        let entries = value.and_then(|value| Some((value, entries(value)?)));
        let was_entries = entries.into_iter().flat_map(|(value, e)| e.into_iter().map(|at| squeezed(&value[at])));
        Variable {
            shape: is.as_deref().and_then(|decl| Shape::of(decl, &new.types)).unwrap_or(Shape::Other),
            redeclared: was != is,
            was: was_entries.collect(),
        }
    }
}

impl Shape {
    /// From a declaration of the variable standing alone.
    fn of(decl: &str, types: &Typedefs) -> Option<Shape> {
        let tree = parse(decl).ok()?;
        let declaration = tree.root_node().named_child(0).filter(|d| d.kind() == "declaration" && !d.has_error())?;
        let (name, _) = declarator_name(declaration.child_by_field_name("declarator")?)?;
        let around: Vec<&str> = std::iter::successors(name.parent(), Node::parent)
            .map(|n| n.kind())
            .filter(|kind| *kind != "parenthesized_declarator")
            .take_while(|kind| kind.ends_with("_declarator"))
            .collect();
        let arrays = around.iter().take_while(|kind| **kind == "array_declarator").count();
        let of_type = &decl[declaration.child_by_field_name("type")?.byte_range()];
        let is_value = match around.get(arrays) {
            Some(kind) => *kind == "pointer_declarator",
            None => matches!(types.classify(of_type), Kind::Int { .. } | Kind::Float { .. } | Kind::Ptr { .. }),
        };
        Some(match arrays {
            0 if is_value => Shape::One,
            0 => Shape::Other,
            _ => Shape::Entries { flat: arrays == 1 && is_value },
        })
    }
}

fn squeezed(text: &str) -> String {
    tokens(text).map(|t| t.text).collect::<Vec<_>>().join(" ")
}

/// The entries of `{ a, b, c }`, by their place in `text`. `None` for any
/// other text, and when an entry says itself where it goes (`[3] = 1`).
fn entries(text: &str) -> Option<Vec<Range<usize>>> {
    let mut tokens = tokens(text);
    tokens.next().filter(|t| t.text == "{")?;
    let mut found = Vec::new();
    let mut depth = 0usize;
    let mut entry: Option<Range<usize>> = None;
    for t in tokens {
        match t.text {
            "," if depth == 0 => {
                found.extend(entry.take());
                continue;
            }
            "}" if depth == 0 => {
                found.extend(entry.take());
                return Some(found);
            }
            "[" | "." if entry.is_none() => return None,
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => depth = depth.checked_sub(1)?,
            _ => {}
        }
        entry = Some(entry.map_or(t.start, |e| e.start)..t.start + t.text.len());
    }
    None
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
    /// It is reached when one mark of each set is set.
    needs: Vec<BTreeSet<usize>>,
    /// Marks of code that may reach it in a way that is not followed.
    doubt: BTreeSet<usize>,
}

/// The most entries of tables that are asked about.
const ENTRIES_ASKED: usize = 200;

/// An array whose entries have marks.
struct Table {
    /// The indexes it is read with.
    indexes: Vec<Range<usize>>,
    /// The place of each entry asked about, and its mark.
    entries: Vec<(usize, usize)>,
}

/// The marks and the functions of a unit that is asked about.
struct Marked<'t, 'a> {
    unit: &'a str,
    origins: &'a Origins,
    path: &'a str,
    /// What the unit has after the name of each function it defines.
    suffix: String,
    tree: &'t Tree,
    marks: Vec<Mark>,
    /// The tokens of each function read so far, by where it starts.
    bodies: HashMap<usize, Vec<Token>>,
    tables: Vec<Table>,
}

/// Where code names a variable.
struct Read {
    /// The mark set on the way there.
    mark: usize,
    /// The value is read right there.
    is_direct: bool,
    /// The index, when it is an array read with one.
    index: Option<Range<usize>>,
}

impl<'t> Marked<'t, '_> {
    /// The line of the source that a line of the unit comes from.
    fn source_line(&self, line: u32) -> Option<u32> {
        self.origins.at(line).filter(|(file, _)| is_file(file, self.path)).map(|(_, line)| line)
    }

    fn body(&mut self, def: Node<'t>) -> &[Token] {
        let Marked { marks, bodies, unit, .. } = self;
        bodies.entry(def.start_byte()).or_insert_with(|| {
            let mut body = Body::read(def, unit);
            body.tokens.iter_mut().for_each(|t| t.mark += marks.len());
            marks.append(&mut body.marks);
            body.tokens
        })
    }

    /// The only definition of `name`; `None` too when it did not read as C,
    /// where a mark could change what the code does.
    fn definition(&self, name: &str) -> Option<Node<'t>> {
        match definitions(self.tree, self.unit, name)[..] {
            [def] if !def.has_error() => Some(def),
            _ => None,
        }
    }

    /// The lines of a function.
    fn function(&mut self, part: &Part) -> Option<Vec<Line>> {
        let def = self.definition(&format!("{}{}", part.name, self.suffix))?;
        self.body(def);
        let mut code: BTreeMap<u32, Vec<&Token>> = BTreeMap::new();
        for token in &self.bodies[&def.start_byte()] {
            if let Some(line) = self.source_line(token.lines.start) {
                code.entry(line).or_default().push(token);
            }
        }
        let line = |c: &ChangedLine| {
            // Code the preprocessor dropped has no mark: nothing reaches it.
            let tokens = c.compiled(&code).map(|line| code[&line].as_slice()).unwrap_or_default();
            let words = tokens.iter().any(|t| t.word);
            let marks = tokens.iter().filter(|t| t.word == words).map(|t| t.mark);
            let (operands, statements): (BTreeSet<usize>, BTreeSet<usize>) =
                marks.partition(|m| self.marks[*m].is_operand());
            // A part of a condition decides only for a line it has to itself.
            let needs = match statements.is_empty() {
                true => vec![operands],
                false if c.several => statements.into_iter().map(|m| BTreeSet::from([m])).collect(),
                false => vec![statements],
            };
            Line { line: c.line, needs, doubt: BTreeSet::new() }
        };
        Some(part.lines.iter().map(line).collect())
    }

    /// The lines of a variable's value, which the code in `functions` reads.
    fn variable(&mut self, part: &Part, was: &Variable, functions: &BTreeSet<String>) -> Option<Vec<Line>> {
        let def = self.definition(&part.name)?;
        let mut cursor = def.walk();
        let set = def.children_by_field_name("declarator", &mut cursor).find(|d| d.kind() == "init_declarator")?;
        let value = set.child_by_field_name("value")?;
        let reads = self.reads(&part.name, functions)?;
        let marks =
            |of: &dyn Fn(&Read) -> bool| reads.iter().filter(|r| of(r)).map(|r| r.mark).collect::<BTreeSet<_>>();
        let (anywhere, not_by_index) = (marks(&|_| true), marks(&|r| r.index.is_none()));

        // Each entry by its lines in the unit.
        let row = |at: usize| line_of(self.unit[..at].matches('\n').count());
        let text = &self.unit[value.byte_range()];
        let found = entries(text).filter(|found| match was.shape {
            Shape::Entries { flat } => flat || found.iter().all(|at| text[at.start..].starts_with('{')),
            _ => false,
        });
        let is_table = found.is_some();
        let (head, first) = (row(def.start_byte()), row(value.start_byte()));
        let in_value = |at: usize| first + text[..at].matches('\n').count() as u32;
        let entries: Vec<(Range<u32>, bool)> = found
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(k, at)| {
                let differs = was.was.get(k) != Some(&squeezed(&text[at.clone()]).replace(&self.suffix, ""));
                (in_value(at.start)..in_value(at.end) + 1, differs)
            })
            .collect();

        let last = first + text.matches('\n').count() as u32;
        let mut code: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (text, line) in self.unit.lines().zip(1..).skip(head as usize - 1).take_while(|(_, l)| *l <= last) {
            if let Some(source) = self.source_line(line).filter(|_| !text.trim().is_empty()) {
                code.entry(source).or_default().push(line);
            }
        }
        let mut asked: BTreeMap<usize, usize> = BTreeMap::new();
        let mut lines = Vec::new();
        for c in &part.lines {
            let Some(source) = c.compiled(&code) else {
                lines.push(Line { line: c.line, needs: vec![BTreeSet::new()], doubt: BTreeSet::new() });
                continue;
            };
            let mut line = Line { line: c.line, needs: Vec::new(), doubt: BTreeSet::new() };
            if was.redeclared && code[&source].iter().any(|l| (head..=first).contains(l)) {
                line.needs.push(anywhere.clone());
            }
            let here = |at: &Range<u32>| code[&source].iter().any(|l| at.contains(l));
            let on_line = entries.iter().enumerate().filter(|(_, (at, differs))| *differs && here(at));
            let on_line: Vec<(usize, bool)> = on_line.map(|(k, (at, _))| (k, at.len() == 1)).collect();
            if is_table && on_line.iter().all(|(_, is_whole)| *is_whole) {
                for (k, _) in on_line {
                    let mark = *asked.entry(k).or_insert_with(|| {
                        self.marks.push(Mark::Entry);
                        self.marks.len() - 1
                    });
                    line.needs.push(BTreeSet::from([mark]));
                    line.doubt.extend(&not_by_index);
                }
            } else if was.shape == Shape::One {
                line.needs.push(marks(&|r| r.is_direct));
                line.doubt = marks(&|r| !r.is_direct);
            } else {
                line.needs.push(BTreeSet::new());
                line.doubt = anywhere.clone();
            }
            lines.push(line);
        }
        if asked.len() > ENTRIES_ASKED {
            return None;
        }
        if !asked.is_empty() {
            let indexes = reads.into_iter().filter_map(|r| r.index).collect();
            self.tables.push(Table { indexes, entries: asked.into_iter().collect() });
        }
        Some(lines)
    }

    /// Where the code of `functions` names a variable of the file. `None`
    /// when one of them gives the name another meaning somewhere.
    fn reads(&mut self, name: &str, functions: &BTreeSet<String>) -> Option<Vec<Read>> {
        let unit = self.unit;
        let mut reads = Vec::new();
        for item in file_scope_items(self.tree).into_iter().filter(|n| n.kind() == "function_definition") {
            let function = function_name(item, unit.as_bytes());
            let function = function.as_deref().and_then(|f| f.strip_suffix(&self.suffix));
            if function.is_none_or(|f| !functions.contains(f)) || !unit[item.byte_range()].contains(name) {
                continue;
            }
            let mut names = Vec::new();
            each_node(item, &mut |n| {
                names.extend((n.kind() == "identifier" && &unit[n.byte_range()] == name).then_some(n));
                true
            });
            if names.is_empty() {
                continue;
            }
            if item.has_error() {
                return None;
            }
            let marks: HashMap<usize, usize> = self.body(item).iter().map(|t| (t.start, t.mark)).collect();
            for n in names {
                let parent = n.parent()?;
                let field = |field: &str| parent.child_by_field_name(field);
                let is_declared = parent.kind() == "parameter_declaration"
                    || parent.kind() == "declaration"
                    || parent.kind().ends_with("_declarator") && field("declarator") == Some(n);
                if is_declared {
                    return None;
                }
                let is_free = may_hold_code(n, unit);
                let is_array = parent.kind() == "subscript_expression" && field("argument") == Some(n);
                let is_address = parent.kind() == "pointer_expression" && unit[parent.byte_range()].starts_with('&');
                reads.push(Read {
                    mark: *marks.get(&n.start_byte())?,
                    is_direct: is_free && !is_address,
                    index: field("index").filter(|_| is_free && is_array).map(|index| index.byte_range()),
                });
            }
        }
        Some(reads)
    }
}

/// Whether an assignment may be written into the expression `node` is in.
fn may_hold_code(node: Node, src: &str) -> bool {
    let mut around = std::iter::successors(node.parent(), Node::parent);
    let mut statement = around.by_ref().skip_while(|n| holds_expressions(*n, src));
    statement.next().is_some_and(|n| is_statement(n) && !is_constant(n))
}

fn is_statement(node: Node) -> bool {
    node.kind().ends_with("_statement") || matches!(node.kind(), "declaration" | "type_definition")
}

/// Whether the expressions right in a statement must be constant.
fn is_constant(statement: Node) -> bool {
    let mut cursor = statement.walk();
    let mut children = statement.children(&mut cursor);
    statement.kind() == "case_statement" || children.any(|c| c.kind() == "storage_class_specifier")
}

impl Questions {
    /// Only whether an input reaches the comparison.
    pub fn none(unit: &str) -> Questions {
        Questions { unit: unit.to_string(), asks: asks(&BTreeSet::new()), lines: None }
    }

    /// The questions about what `asked` holds, lines of the file `path`, in
    /// `unit`, whose lines are those of `origins` and whose functions have
    /// [`NEW_SUFFIX`] on their names.
    pub fn new(unit: &str, origins: &Origins, path: &str, asked: &Asked, tag: &Tag) -> Result<Questions> {
        let tree = parse(unit)?;
        let (marks, bodies, tables) = Default::default();
        let suffix = tag.apply(NEW_SUFFIX);
        let mut marked = Marked { unit, origins, path, suffix, tree: &tree, marks, bodies, tables };
        let mut lines = Vec::new();
        for part in &asked.parts {
            let found = match &part.variable {
                Some(variable) => marked.variable(part, variable, &asked.functions),
                None => marked.function(part),
            };
            let Some(found) = found else { return Ok(Questions::none(unit)) };
            lines.extend(found);
        }
        Ok(Questions::write(unit, &marked.marks, &marked.tables, lines, tag))
    }

    fn write(unit: &str, marks: &[Mark], tables: &[Table], lines: Vec<Line>, tag: &Tag) -> Questions {
        let of_line = |l: &Line| l.needs.iter().flatten().chain(&l.doubt).copied().collect::<Vec<_>>();
        let used: BTreeSet<usize> = lines.iter().flat_map(of_line).collect();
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
                // Set where the table is read.
                Mark::Entry => {}
            }
        }
        for (i, Table { indexes, entries }) in tables.iter().enumerate() {
            let function = tag.apply(&format!("shipm_index_{i}"));
            let _ = write!(declared, "static long long {function}(long long at) {{ ");
            for (place, k) in entries {
                let _ = write!(declared, "if (at == {place}) {} = 1; ", tag.apply(&format!("shipm_mark_{k}")));
            }
            declared.push_str("return at; } ");
            // Around every mark in the index.
            for at in indexes {
                edits.push((at.start, 0, format!("{function}(")));
                edits.push((at.end, 0, ")".into()));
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
                let any = |marks: &BTreeSet<usize>| -> Option<bool> {
                    Some(marks.iter().map(mark).collect::<Option<Vec<bool>>>()?.contains(&true))
                };
                if !l.needs.iter().map(any).collect::<Option<Vec<bool>>>()?.contains(&false) {
                    continue;
                }
                if any(&l.doubt)? {
                    return None;
                }
                unreached.insert(l.line);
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
    /// When an entry of a table is read (see [`Table`]).
    Entry,
}

impl Mark {
    fn is_operand(&self) -> bool {
        matches!(self, Mark::Operand(_) | Mark::Branch(..))
    }
}

/// A piece of code: the lines it is on, and the mark set on the way to it.
#[derive(Debug)]
struct Token {
    start: usize,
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
            let mut cursor = node.walk();
            let children: Vec<Node> = node.children(&mut cursor).collect();
            let colon = children.iter().position(|c| c.kind() == ":");
            if is_statement(node) {
                free = !is_constant(node);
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
        self.tokens.push(Token { start: node.start_byte(), lines, mark, word });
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

/// The definitions of `name` in `src`, a function or a variable with a value:
/// more than one only between `#if` and `#else` of a source file.
fn definitions<'t>(tree: &'t Tree, src: &str, name: &str) -> Vec<Node<'t>> {
    let gives_a_value = |n: &Node| {
        let mut cursor = n.walk();
        let mut declarators = n.children_by_field_name("declarator", &mut cursor);
        declarators.any(|d| {
            let inner = d.child_by_field_name("declarator").filter(|_| d.kind() == "init_declarator");
            inner.and_then(declarator_name).is_some_and(|(n, _)| &src[n.byte_range()] == name)
        })
    };
    let named = |n: &Node| match n.kind() {
        "function_definition" => function_name(*n, src.as_bytes()).as_deref() == Some(name),
        "declaration" => gives_a_value(n),
        _ => false,
    };
    file_scope_items(tree).into_iter().filter(named).collect()
}

fn line_of(row: usize) -> u32 {
    row as u32 + 1
}
