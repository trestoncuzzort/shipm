//! A preprocessed unit, parsed once.
//!
//! A preprocessed unit is often tens of thousands of lines of system
//! headers. The check reads several things from it (its functions, its
//! prototypes, its typedefs, the functions it declares not to return, and
//! the index renaming works from); each of these used to parse the unit
//! again, for every changed function in it. A `ParsedUnit` is read from one
//! parse, and the check keeps one per unit for the whole run.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use anyhow::{ensure, Result};
use tree_sitter::Tree;

use crate::audit::{Order, Readings, Source};
use crate::cfuncs::{copied_types, functions_in, no_return_names_in, parse, prototypes_in};
use crate::ctypes::Typedefs;
use crate::definitions::{definitions, Definition};
use crate::facts::Index;
use crate::model::CFunction;
use crate::origin::Origins;
use crate::probe::Probe;
use crate::rename::Unit;
use crate::uses::{items, reached_by, Item};

/// The most bytes [`copied_types`] may count in a unit.
const COPIED_TYPES_CAP: usize = 16 << 20;

#[derive(Debug)]
pub struct ParsedUnit {
    /// Every function definition at file scope, in source order.
    pub functions: Vec<CFunction>,
    /// The same by shape alone, with those the parser could not read.
    /// `None` when the unit's brackets do not pair up.
    pub definitions: Option<Vec<Definition>>,
    /// Everything at file scope, in order.
    pub items: Vec<Item>,
    /// Every function declared without a body, in source order.
    pub prototypes: Vec<CFunction>,
    pub types: Typedefs,
    /// The functions the unit declares as never returning.
    pub no_return: BTreeSet<String>,
    /// The unit's text and the index renaming and reachability work from.
    pub unit: Unit,
    /// Where each line of the text came from.
    pub origins: Origins,
    /// Which functions depend on a value only a check has.
    pub probe: Probe,
    /// What the text says that the linked program does not show.
    pub source: Source,
    /// What it declares, to measure the types a function uses.
    pub declared: Index,
    /// Where it holds an expression that the model checker reads otherwise.
    pub readings: Readings,
    /// `inline` has gcc's old meaning, the opposite of C's (`-std=gnu89`).
    pub gnu89_inline: bool,
    /// What each part of an expression reads and writes: filled when the
    /// first `same` in this unit asks for it.
    pub order: OnceLock<Order>,
}

impl ParsedUnit {
    pub fn new(text: String, origins: Origins) -> Result<ParsedUnit> {
        Ok(ParsedUnit::with_tree(text, origins)?.0)
    }

    /// The unit and its parse, which is many times the size of the text: for
    /// a reader that needs it once, and not to be kept.
    pub fn with_tree(text: String, origins: Origins) -> Result<(ParsedUnit, Tree)> {
        let tree = parse(&text)?;
        ensure!(
            copied_types(&tree) <= COPIED_TYPES_CAP,
            "a declaration in it gives so many names one long type that shipm does not read it"
        );
        let definitions = definitions(&text);
        let unit = ParsedUnit {
            functions: functions_in(&tree, &text),
            items: items(&tree, &text, definitions.as_deref().unwrap_or_default()),
            definitions,
            prototypes: prototypes_in(&tree, &text),
            types: Typedefs::from_tree(&tree, &text),
            no_return: no_return_names_in(&tree, &text),
            source: Source::read(&text),
            declared: Index::read(&text),
            readings: Readings::read(&text),
            gnu89_inline: false,
            unit: Unit::from_tree(text, &tree),
            origins,
            probe: Probe::default(),
            order: OnceLock::new(),
        };
        Ok((unit, tree))
    }

    /// Why what `name` computes is not what the model checker computes, or
    /// `None`.
    pub fn read_otherwise(&self, name: &str) -> Option<String> {
        self.readings.objection(|| reached_by(self, name))
    }

    /// The function that keeps `name` from being compared: `name` or one it
    /// reaches, where the parser does not see the definition that is there or
    /// sees another end of it. What such a function does is not known.
    pub fn misread(&self, name: &str) -> Option<&str> {
        let used = self.unit.names_used(name);
        let reached = self.definitions.iter().flatten().filter(|d| d.name == name || used.contains(&d.name));
        reached.into_iter().find(|d| !self.unit.defines_until(&d.name, d.span.end)).map(|d| d.name.as_str())
    }
}
