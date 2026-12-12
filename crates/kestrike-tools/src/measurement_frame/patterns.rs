//! Record rules use these patterns to match names, tickets, commit IDs, and source text.
//!
//! Each [`Pattern`] matches a whole text. A word character is a code point of
//! [`python::WORD`](crate::python::WORD): a letter, a number or `_` that Unicode had assigned by
//! version 13.0. [`PATHED`] uses ASCII rules for byte word boundaries and whitespace.

use std::sync::LazyLock;

use regex::Regex;
use regex::bytes::Regex as BytesRegex;

use super::vocabulary::KEYWORD;
use crate::classes::{compiled, compiled_bytes};
use crate::python::WORD;
use crate::text::Text;

#[derive(Clone, Copy, Debug)]
pub struct Pattern(fn(&str) -> bool);

impl Pattern {
    /// `fullmatch` returns `false` if `text` contains a lone surrogate.
    pub fn fullmatch(self, text: &Text) -> bool {
        text.to_str().is_some_and(self.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BytesPattern(fn(&[u8]) -> bool);

impl BytesPattern {
    /// Whether a match starts anywhere in `bytes`.
    pub fn search(self, bytes: &[u8]) -> bool {
        (self.0)(bytes)
    }
}

static COMMIT_TEXT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[0-9a-f]{40}\z"));

static OWNER_TEXT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A[a-z][a-z0-9]*(?:-[a-z0-9]+)*\z"));

static SNAKE_TEXT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A[a-z][a-z0-9]*(?:_[a-z0-9]+)*\z"));

static KEYWORD_DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:pub(?:\([a-z]+\))? )?(?:{}) {}+\z",
        KEYWORD.join("|"),
        WORD.as_str()
    ))
});

static PUBLIC_DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\Apub(?:\([a-z]+\))? ({}+)\z", WORD.as_str())));

static VARIANT_TEXT: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A[A-Z]{}*\z", WORD.as_str())));

/// Under `(?-u)`, `\b` reads the ASCII letters, digits and `_` as word bytes, and `\s` is the bytes
/// 0x09 to 0x0D and 0x20.
static PATHED_BYTES: LazyLock<BytesRegex> =
    LazyLock::new(|| compiled_bytes(r"(?-u)\bpath[\s\x80-\xff]*[=/]"));

/// For a public name, `declaration` rejects an exact [`KEYWORD`] match but accepts a longer name with a
/// keyword prefix, such as `fnx`.
fn declaration(text: &str) -> bool {
    KEYWORD_DECLARATION.is_match(text)
        || PUBLIC_DECLARATION
            .captures(text)
            .is_some_and(|groups| !KEYWORD.contains(&&groups[1]))
}

/// `COMMIT` matches exactly 40 lowercase ASCII hexadecimal digits.
pub const COMMIT: Pattern = Pattern(|text| COMMIT_TEXT.is_match(text));

/// `OWNER` matches words of lowercase ASCII letters and digits joined by single hyphens, starting
/// with a letter: the name of the work that owns a source.
pub const OWNER: Pattern = Pattern(|text| OWNER_TEXT.is_match(text));

/// `SNAKE` matches words of lowercase ASCII letters and digits joined by single underscores, starting
/// with a letter.
pub const SNAKE: Pattern = Pattern(|text| SNAKE_TEXT.is_match(text));

/// `DECLARATION` matches an optional `pub ` or `pub(scope) ` prefix, a [`KEYWORD`], a space and a name,
/// or a `pub ` or `pub(scope) ` prefix and a non-keyword name. A scope is lowercase ASCII letters, and a
/// name is word characters.
pub const DECLARATION: Pattern = Pattern(declaration);

/// `VARIANT` matches an ASCII capital followed by word characters.
pub const VARIANT: Pattern = Pattern(|text| VARIANT_TEXT.is_match(text));

/// `PATHED` finds `path` at a word boundary, then ASCII whitespace or bytes from 0x80, then `=` or `/`.
pub const PATHED: BytesPattern = BytesPattern(|bytes| PATHED_BYTES.is_match(bytes));

#[cfg(test)]
#[path = "patterns_tests.rs"]
mod tests;
