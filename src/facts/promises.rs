//! Promises in a declaration that only gcc's optimizer reads.
//!
//! `restrict` says that nothing else leads to what a pointer leads to, and
//! gcc builds on it from `-O1` on. `may_alias` takes back the promise that
//! every type has, that no pointer of another type leads to its objects. A
//! check runs the code without optimization, where neither means anything. So
//! the two versions have to say these words in the same places: whether a
//! promise is kept is not asked.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;

use super::body::write;
use super::read::{declaration, is_type_word, lex, mates, Index, Kind, Shape, Token};
use super::Version;

/// The words, each with the ways to write it.
const PROMISES: &[(&str, &[&str])] =
    &[("restrict", &["restrict", "__restrict", "__restrict__"]), ("may_alias", &["may_alias", "__may_alias__"])];

/// The declaration or function with a promise that only one version of
/// `function` makes, and the word.
pub fn differ(function: &str, versions: [Version; 2]) -> Option<String> {
    let [old, new] = versions.map(|v| made(function, v));
    let only = |a: &BTreeMap<Said, usize>, b: &BTreeMap<Said, usize>| {
        a.iter().find(|(said, n)| b.get(*said) != Some(n)).map(|(said, _)| said.clone())
    };
    let (said, version) = only(&new, &old).map(|s| (s, "new")).or_else(|| only(&old, &new).map(|s| (s, "old")))?;
    Some(format!(
        "{} says {} in the {version} version where the other does not, a promise about pointers that only the \
         optimizer builds on",
        said.name, said.word
    ))
}

/// A promise, and all that is said around it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Said {
    name: String,
    word: &'static str,
    text: String,
}

/// Every promise in what `function` is and uses, and how often it is made.
fn made(function: &str, Version { unit, index }: Version) -> BTreeMap<Said, usize> {
    let mut found = BTreeMap::new();
    if !PROMISES.iter().flat_map(|(_, ways)| *ways).any(|way| unit.contains(way)) {
        return found;
    }
    let items: Vec<Item> = reached(function, unit, index);
    // A type that is made with a promise stands for it wherever it is used.
    let mut types: BTreeMap<&str, &'static str> = BTreeMap::new();
    loop {
        let known = types.len();
        for item in items.iter().filter(|item| item.is_type) {
            if let Some(word) = item.all.iter().find_map(|t| promise(t, &types)) {
                item.names.iter().for_each(|name| _ = types.entry(name).or_insert(word));
            }
        }
        if types.len() == known {
            break;
        }
    }
    for item in &items {
        let name = item.names.first().copied().unwrap_or(function);
        for range in item.statements() {
            let words: BTreeSet<&'static str> =
                item.all[range.clone()].iter().filter_map(|t| promise(t, &types)).collect();
            for word in words {
                let text = item.text(range.clone());
                *found.entry(Said { name: name.to_string(), word, text }).or_insert(0) += 1;
            }
        }
    }
    found
}

fn promise(t: &Token, types: &BTreeMap<&str, &'static str>) -> Option<&'static str> {
    if t.kind != Kind::Word {
        return None;
    }
    let own = PROMISES.iter().find(|(_, ways)| ways.contains(&t.text)).map(|(word, _)| *word);
    own.or_else(|| types.get(t.text).copied())
}

struct Item<'a> {
    all: Vec<Token<'a>>,
    names: Vec<&'a str>,
    is_type: bool,
    /// The token that opens its body.
    body: Option<usize>,
}

/// What `function` is and uses, through any number of others. A function
/// without a body is left out: `restrict` in a prototype promises nothing
/// about the code that calls it.
fn reached<'a>(function: &'a str, unit: &'a str, index: &'a Index) -> Vec<Item<'a>> {
    let mut out = Vec::new();
    let mut queue: Vec<u32> = index.named(function).to_vec();
    let mut words: HashSet<&str> = HashSet::from([function]);
    let mut seen: HashSet<u32> = HashSet::new();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let item = &index.items[id as usize];
        let all = lex(&unit[item.span.clone()]);
        let mates = mates(&all);
        let body = item.body.and_then(|b| all.iter().position(|t| t.start == b - item.span.start));
        let end = body.unwrap_or(all.len() - usize::from(all.last().is_some_and(|t| t.is(b';'))));
        let head = declaration(&all, &mates, 0..end);
        let is_prototype = body.is_none()
            && !head.is_typedef
            && !head.declared.is_empty()
            && head.record.is_none()
            && head.declared.iter().all(|d| d.shape == Shape::Function);
        if is_prototype {
            continue;
        }
        for word in all.iter().filter(|t| t.kind == Kind::Word) {
            if words.insert(word.text) {
                queue.extend(index.named(word.text));
            }
        }
        let tag =
            head.record.as_ref().and_then(|r| r.tag).or(head.base.filter(|_| head.declared.is_empty()).map(|b| b.1));
        let mut names: Vec<&str> = head.declared.iter().map(|d| d.name).collect();
        let is_type = body.is_none() && (head.is_typedef || head.record.is_some());
        if head.is_typedef || head.declared.is_empty() || head.record.is_some() {
            names.extend(tag);
        }
        out.push(Item { all, names, is_type, body });
    }
    out
}

impl Item<'_> {
    /// A declaration as a whole; of a function the head, and then each
    /// statement of its body.
    fn statements(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = std::iter::once(0..self.body.unwrap_or(self.all.len())).collect();
        let Some(body) = self.body else { return out };
        let mut start = body + 1;
        for (i, t) in self.all.iter().enumerate().skip(body + 1) {
            if t.is(b';') || t.is(b'{') || t.is(b'}') {
                out.push(start..i);
                start = i + 1;
            }
        }
        out.retain(|r| !r.is_empty());
        out
    }

    /// What stands there; in a function's head without the names of its
    /// parameters, which mean nothing to anyone else.
    fn text(&self, range: Range<usize>) -> String {
        if self.body != Some(range.end) {
            return write(&self.all, range).split_whitespace().collect::<Vec<_>>().join(" ");
        }
        let mut depth = 0;
        let mut out = Vec::new();
        for (i, t) in self.all[range].iter().enumerate() {
            match t.kind {
                Kind::Mark(b'(' | b'[') => depth += 1,
                Kind::Mark(b')' | b']') => depth -= 1,
                Kind::Directive => continue,
                _ => {}
            }
            let is_name = depth > 0
                && t.kind == Kind::Word
                && !is_type_word(t.text)
                && self.all.get(i + 1).is_some_and(|t| t.is(b',') || t.is(b')') || t.is(b'['))
                && i.checked_sub(1).is_some_and(|k| !self.all[k].is(b'(') && !self.all[k].is(b','));
            out.push(if is_name { "" } else { t.text });
        }
        out.join(" ")
    }
}
