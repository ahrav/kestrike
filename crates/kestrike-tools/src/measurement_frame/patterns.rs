//! The tests of a text that the records' rules apply to names, tickets, commits and sources.
//!
//! Each [`Pattern`] matches a whole text, and a text that holds a lone surrogate matches none. A word
//! character is a code point of [`python::WORD`](crate::python::WORD): a letter, a number or `_`, with
//! the decimal digits that Unicode assigned after 13.0 left out. [`PATHED`] searches bytes, with a word
//! boundary and white space of ASCII alone.

use std::sync::LazyLock;

use regex::Regex;
use regex::bytes::Regex as BytesRegex;

use super::vocabulary::KEYWORD;
use crate::classes::{compiled, compiled_bytes};
use crate::python::WORD;
use crate::text::Text;

/// A test of a whole text.
#[derive(Clone, Copy, Debug)]
pub struct Pattern(fn(&str) -> bool);

impl Pattern {
    /// Whether all of `text` matches; a text that holds a lone surrogate gives false.
    pub fn fullmatch(self, text: &Text) -> bool {
        text.to_str().is_some_and(self.0)
    }
}

/// A search of bytes.
#[derive(Clone, Copy, Debug)]
pub struct BytesPattern(fn(&[u8]) -> bool);

impl BytesPattern {
    /// Whether a match starts anywhere in `bytes`.
    pub fn search(self, bytes: &[u8]) -> bool {
        (self.0)(bytes)
    }
}

static COMMIT_TEXT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[0-9a-f]{40}\z"));

static TICKET_TEXT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A#[1-9][0-9]*\z"));

static SNAKE_TEXT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A[a-z][a-z0-9]*(?:_[a-z0-9]+)*\z"));

/// A declaration that names its keyword: an optional `pub` or `pub(scope)` and a space, one of
/// [`KEYWORD`], a space and a name.
static KEYWORD_DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:pub(?:\([a-z]+\))? )?(?:{}) {}+\z",
        KEYWORD.join("|"),
        WORD.as_str()
    ))
});

/// `pub` or `pub(scope)`, a space and a name in the one group.
static PUBLIC_DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\Apub(?:\([a-z]+\))? ({}+)\z", WORD.as_str())));

static VARIANT_TEXT: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A[A-Z]{}*\z", WORD.as_str())));

/// Under `(?-u)`, `\b` reads the ASCII letters, digits and `_` as word bytes, and `\s` is the bytes
/// 0x09 to 0x0D and 0x20.
static PATHED_BYTES: LazyLock<BytesRegex> =
    LazyLock::new(|| compiled_bytes(r"(?-u)\bpath[\s\x80-\xff]*[=/]"));

fn commit(text: &str) -> bool {
    COMMIT_TEXT.is_match(text)
}

fn ticket(text: &str) -> bool {
    TICKET_TEXT.is_match(text)
}

fn snake(text: &str) -> bool {
    SNAKE_TEXT.is_match(text)
}

/// A public name that equals one of [`KEYWORD`] declares nothing, and a name that only starts with one,
/// such as `fnx`, is a name.
fn declaration(text: &str) -> bool {
    KEYWORD_DECLARATION.is_match(text)
        || PUBLIC_DECLARATION
            .captures(text)
            .is_some_and(|groups| !KEYWORD.contains(&&groups[1]))
}

fn variant(text: &str) -> bool {
    VARIANT_TEXT.is_match(text)
}

fn pathed(bytes: &[u8]) -> bool {
    PATHED_BYTES.is_match(bytes)
}

/// Forty digits of `0` to `9` and `a` to `f`.
pub const COMMIT: Pattern = Pattern(commit);

/// `#` and a decimal number without a leading zero, in ASCII digits.
pub const TICKET: Pattern = Pattern(ticket);

/// Lower-case ASCII words of letters and digits joined by single `_`, the first word opening with a
/// letter.
pub const SNAKE: Pattern = Pattern(snake);

/// A Rust or Python declaration: an optional `pub` or `pub(scope)` with a space, one of [`KEYWORD`], a
/// space and a name of word characters; or `pub` or `pub(scope)`, a space and a name of word characters
/// that is none of [`KEYWORD`]. A scope is one or more of `a` to `z`.
pub const DECLARATION: Pattern = Pattern(declaration);

/// An ASCII capital and then word characters.
pub const VARIANT: Pattern = Pattern(variant);

/// `path` with no word byte before it, then bytes of ASCII white space or from 0x80 up, then `=` or `/`.
pub const PATHED: BytesPattern = BytesPattern(pathed);

#[cfg(test)]
#[path = "patterns_tests.rs"]
mod tests;
