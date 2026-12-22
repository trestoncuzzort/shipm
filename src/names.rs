//! Names the code under check cannot guess.
//!
//! The harness is linked with both versions of the code, so a pull request
//! that knows a name of the harness can use it: read `shipm_side` to learn
//! which copy runs, or call the old copy from the new one. The generators
//! write plain names (`shipm_side`, `f__shipm_old`), and [`Tag::apply`] puts
//! a tag into every one of them before the text reaches a compiler. The tag
//! is computed from the code under check itself, so code that holds its own
//! tag would have to hold its own hash.

use sha2::{Digest, Sha256};

/// Added to the name of everything the old version defines.
pub const OLD_SUFFIX: &str = "__shipm_old";

/// Added to the name of every function the new version defines.
pub const NEW_SUFFIX: &str = "__shipm_new";

/// Hexadecimal digits in a tag: 128 bits.
const DIGITS: usize = 32;

/// What makes the harness's names this check's own. The same code always
/// gets the same tag, so receipts match between runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// `shipm_` and the digits, which [`Tag::apply`] writes for `shipm`.
    word: String,
}

impl Tag {
    /// The tag for a check of `texts`: everything a pull request can write
    /// that is linked with the harness. None of them contains the tag. One
    /// could still spell it in pieces, but only after finding a text whose
    /// SHA-256 starts with 128 bits chosen beforehand.
    pub fn of(texts: &[&str]) -> Tag {
        let mut round = 0u64;
        loop {
            let digits = digest(round, texts);
            if !texts.iter().any(|t| t.contains(&digits)) {
                return Tag { word: format!("shipm_{digits}") };
            }
            round += 1;
        }
    }

    /// `generated` with the tag in every harness name: `shipm_side` becomes
    /// `shipm_<tag>_side`, `f__shipm_old` becomes `f__shipm_<tag>_old`, and
    /// the check `shipm.return` becomes `shipm_<tag>.return`. Only for text
    /// shipm generates, and once: in the code under check it would hand out
    /// the names it is there to hide.
    pub fn apply(&self, generated: &str) -> String {
        generated.replace("shipm_", &format!("{}_", self.word)).replace("shipm.", &format!("{}.", self.word))
    }

    /// `text` with the tag taken out again: what a tool printed about tagged
    /// names, under the names the generators write.
    pub fn remove(&self, text: &str) -> String {
        text.replace(&self.word, "shipm")
    }

    /// What a tool printed, for a person to read: without the tag, and with
    /// the new version's functions by their names in the source. The old
    /// version's keep [`OLD_SUFFIX`], which tells the two apart.
    pub fn readable(&self, text: &str) -> String {
        self.remove(text).replace(NEW_SUFFIX, "")
    }
}

/// Each text goes in behind its length, so moving a byte from one text to
/// the next gives another digest.
fn digest(round: u64, texts: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"shipm names 1");
    hash.update(round.to_le_bytes());
    for text in texts {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    let mut digits = hex::encode(hash.finalize());
    digits.truncate(DIGITS);
    digits
}
