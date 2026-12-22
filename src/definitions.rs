//! Finds the function definitions of a preprocessed unit by their shape.
//!
//! The parser behind [`crate::cfuncs`] does not know every spelling gcc
//! takes (`<%` for `{`, an extension it has not met), and where it stops, the
//! functions around that place are gone from its tree. What is left of the
//! grammar here is what every definition has: at file scope, a name, its
//! parameters in parentheses, and a body in braces. gcc accepts no unit whose
//! brackets do not pair up, so a function cannot hide from this; it can only
//! be found here and not by the parser, and then it is `unknown`.

use std::ops::Range;

use crate::probe::{tokens, TokenKind, Tokens};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    /// From the first token of the definition to its closing brace, in bytes.
    pub span: Range<usize>,
}

/// Words whose parentheses hold no parameters.
const NOT_NAMES: &[&str] = &[
    "__attribute__",
    "__attribute",
    "asm",
    "__asm",
    "__asm__",
    "typeof",
    "__typeof",
    "__typeof__",
    "typeof_unqual",
    "__typeof_unqual",
    "__typeof_unqual__",
    "_Alignas",
    "alignas",
    "_Atomic",
    "_BitInt",
    "__declspec",
    "_Static_assert",
    "static_assert",
];

/// Words that can stand before the name in `(*const f(int))(int)`.
const QUALIFIERS: &[&str] = &["const", "volatile", "restrict", "__const", "__volatile__", "__restrict", "__restrict__"];

const TAGS: &[&str] = &["struct", "union", "enum"];

/// One part of a declaration at file scope, brackets taken whole.
enum Part<'a> {
    Word(&'a str),
    /// `( ... )`, with the first name in it.
    Parens(Option<&'a str>),
    Square,
    Braces,
    Assign,
    Other,
}

/// The declaration being read.
#[derive(Default)]
struct Head<'a> {
    start: Option<usize>,
    parts: Vec<Part<'a>>,
}

impl<'a> Head<'a> {
    /// The index of the first parentheses that can hold parameters.
    fn parameters(&self) -> Option<usize> {
        (0..self.parts.len()).find(|&i| matches!(self.parts[i], Part::Parens(_)) && !self.is_special(i))
    }

    /// Whether part `i` belongs to the word before it (`__attribute__((x))`).
    fn is_special(&self, i: usize) -> bool {
        i > 0 && matches!(self.parts[i - 1], Part::Word(w) if NOT_NAMES.contains(&w))
    }

    /// The name of the function this declares, if it can declare one.
    fn name(&self) -> Option<&'a str> {
        let at = self.parameters()?;
        // `(f)(int)` and `(*f(int))(int)`: the name is in the first pair.
        if let (Part::Parens(inner), Some(Part::Parens(_) | Part::Square)) = (&self.parts[at], self.parts.get(at + 1)) {
            return *inner;
        }
        match at.checked_sub(1).map(|i| &self.parts[i]) {
            Some(Part::Word(name)) => Some(name),
            _ => None,
        }
    }

    /// Whether a brace that opens here opens the body of a structure, union
    /// or enumeration.
    fn opens_tag(&self) -> bool {
        let is_tag = |p: &Part| matches!(p, Part::Word(w) if TAGS.contains(w));
        let Some(tag) = self.parts.iter().rposition(is_tag) else { return false };
        (tag + 1..self.parts.len()).all(|i| match self.parts[i] {
            Part::Braces => false,
            Part::Parens(_) => self.is_special(i),
            _ => true,
        })
    }

    /// Whether this is the start of a definition in the old style, whose
    /// parameters are declared after the parentheses: `int f(a) int a;`.
    fn is_old_style(&self) -> bool {
        self.parameters().is_some_and(|at| {
            matches!(self.parts.get(at + 1), Some(Part::Word(w)) if !NOT_NAMES.contains(w))
                && !self.parts.iter().any(|p| matches!(p, Part::Assign))
        })
    }
}

/// Every function definition in `unit`, in order, or `None` when its brackets
/// do not pair up, which no compiler accepts.
pub fn definitions(unit: &str) -> Option<Vec<Definition>> {
    let mut found = Vec::new();
    let mut all = Brackets { tokens: tokens(unit), unit };
    let mut head = Head::default();
    let mut old_style: Option<(&str, usize)> = None;
    while let Some((at, token)) = all.next() {
        let start = *head.start.get_or_insert(at);
        let part = match token {
            Lexed::Directive => {
                all.skip_line();
                if head.parts.is_empty() {
                    head.start = None;
                }
                continue;
            }
            Lexed::Word(w) => Part::Word(w),
            Lexed::Other(";") => {
                if head.is_old_style() {
                    old_style = head.name().map(|name| (name, start));
                }
                head = Head::default();
                continue;
            }
            Lexed::Other("=") => Part::Assign,
            Lexed::Other(_) => Part::Other,
            Lexed::Open('(') => Part::Parens(all.close(')')?.1),
            Lexed::Open('[') => {
                all.close(']')?;
                Part::Square
            }
            Lexed::Open(_) => {
                let (end, _) = all.close('}')?;
                let plain = !head.parts.iter().any(|p| matches!(p, Part::Assign)) && !head.opens_tag();
                let function = match head.parts.is_empty() {
                    true => old_style,
                    false => head.name().filter(|_| plain).map(|name| (name, start)),
                };
                if let Some((name, start)) = function {
                    found.push(Definition { name: name.to_string(), span: start..end });
                    (head, old_style) = (Head::default(), None);
                    continue;
                }
                Part::Braces
            }
            Lexed::Close(_) => return None,
        };
        head.parts.push(part);
    }
    Some(found)
}

enum Lexed<'a> {
    Word(&'a str),
    Open(char),
    Close(char),
    /// A `#` that starts a line.
    Directive,
    Other(&'a str),
}

/// The tokens of a unit with its brackets told apart, `<%` and the like read
/// as what they stand for.
struct Brackets<'a> {
    tokens: Tokens<'a>,
    unit: &'a str,
}

impl<'a> Brackets<'a> {
    fn next(&mut self) -> Option<(usize, Lexed<'a>)> {
        let token = self.tokens.next()?;
        let (start, text) = (token.start, token.text);
        if token.kind == TokenKind::Word {
            return Some((start, Lexed::Word(text)));
        }
        if token.kind != TokenKind::Other {
            return Some((start, Lexed::Other(text)));
        }
        let rest = &self.unit[start..];
        // The longest spelling first: `a<<%b` holds no `<%`.
        let (length, lexed) = if rest.starts_with("<<") {
            (2, Lexed::Other("<<"))
        } else if rest.starts_with("<%") {
            (2, Lexed::Open('{'))
        } else if rest.starts_with("%>") {
            (2, Lexed::Close('}'))
        } else if rest.starts_with("<:") {
            (2, Lexed::Open('['))
        } else if rest.starts_with(":>") {
            (2, Lexed::Close(']'))
        } else if rest.starts_with("==") {
            (2, Lexed::Other("=="))
        } else {
            let lexed = match text {
                "{" | "(" | "[" => Lexed::Open(text.chars().next()?),
                "}" | ")" | "]" => Lexed::Close(text.chars().next()?),
                "#" if self.unit[..start].rsplit('\n').next().is_some_and(|line| line.trim().is_empty()) => {
                    Lexed::Directive
                }
                _ => Lexed::Other(text),
            };
            (text.len(), lexed)
        };
        self.tokens.at = start + length;
        Some((start, lexed))
    }

    /// Goes on after the end of the line: a pragma can hold anything.
    fn skip_line(&mut self) {
        let rest = &self.unit[self.tokens.at..];
        self.tokens.at += rest.find('\n').unwrap_or(rest.len());
    }

    /// Reads on to the bracket that closes the one just opened: where that
    /// ends, and the first name on the way that can be a function's.
    fn close(&mut self, last: char) -> Option<(usize, Option<&'a str>)> {
        let mut open = vec![last];
        let mut name = None;
        // How deep the parentheses of a word such as `__attribute__` are.
        let mut special: Option<usize> = None;
        while let Some(expected) = open.last().copied() {
            match self.next()?.1 {
                Lexed::Open(c) => open.push(match c {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                }),
                Lexed::Close(c) if c == expected => {
                    open.pop();
                    if special.is_some_and(|depth| open.len() <= depth) {
                        special = None;
                    }
                }
                Lexed::Close(_) => return None,
                Lexed::Word(w) if name.is_none() && special.is_none() && !QUALIFIERS.contains(&w) => {
                    match NOT_NAMES.contains(&w) {
                        true => special = Some(open.len()),
                        false => name = Some(w),
                    }
                }
                Lexed::Directive => self.skip_line(),
                _ => {}
            }
        }
        Some((self.tokens.at, name))
    }
}
