//! [`expected_panic`] reads what the attributes of one `fn` say of the panic its test expects.
//!
//! The read takes every attribute from the scope's own text and expands no macro, so it does not
//! see a `should_panic` that only an expansion adds. A `should_panic` that stands in the source
//! in a form the read does not take gives [`ExpectedPanic::Unreadable`] and never reads as no
//! attribute. An offset of a scope's masked code is the same offset of its text.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::cfg::cfg_value;
use super::declarations::spaces;
use crate::classes::{SPACE, compiled, word_edges};
use crate::rust_text::{self, Lexeme};

/// What the attributes of a test's `fn` say of the text its panic must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectedPanic {
    /// The `fn` carries no `should_panic`, or the bare `#[should_panic]`, which names no text.
    NoText,
    /// The text of the one `#[should_panic(expected = "...")]`, as the compiler decodes its
    /// literal.
    Text(String),
    /// `should_panic` stands in another form: in an outer attribute of another shape, in two
    /// attributes, inside a `cfg_attr`, or in an inner attribute at the head of the body. A
    /// reader also gives this answer for one definition that stands at several places whose
    /// attributes say different things.
    Unreadable,
}

const SHOULD_PANIC: &str = "should_panic";

/// One attribute whose path is the word alone: bare, or with `expected` and the blanked place
/// of its value, which the one group holds, and an optional comma behind it.
static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A#{SPACE}*\[{SPACE}*{SHOULD_PANIC}{SPACE}*(?:\({SPACE}*expected{SPACE}*=({SPACE}*)(?:,{SPACE}*)?\){SPACE}*)?\]\z"
    ))
});

/// `expected_panic` reads the `fn` item at `item` of the scope text `source`, whose masked code
/// is `code`: its outer attributes, those of the item's own run of one-line attributes and each
/// attribute directly above the item's first line, and the inner attributes at the head of its
/// body. White space and comments between two attributes are passed over. It gives what the one
/// outer attribute that names `should_panic` says, [`ExpectedPanic::NoText`] where none names
/// it, and [`ExpectedPanic::Unreadable`] where two name it or an inner attribute does.
pub(super) fn expected_panic(source: &str, code: &str, item: Range<usize>) -> ExpectedPanic {
    let header = item.start + header_line(&code[item.clone()]);
    let body = code[header..item.end].find('{').map(|open| header + open);
    if body.is_some_and(|open| inner_names(code, open + 1)) {
        return ExpectedPanic::Unreadable;
    }
    let mut said = outer_attributes(code, header)
        .into_iter()
        .filter_map(|span| attribute(source, code, span));
    match (said.next(), said.next()) {
        (None, _) => ExpectedPanic::NoText,
        (Some(one), None) => one,
        (Some(_), Some(_)) => ExpectedPanic::Unreadable,
    }
}

/// The offset in `item`, the masked code of an item, of the line that holds its `fn` header:
/// the line behind the run of one-line attributes the item starts with.
fn header_line(item: &str) -> usize {
    item.split_inclusive('\n')
        .take_while(|line| {
            let line = line.trim_start_matches([' ', '\t']);
            line.starts_with("#[") && line.ends_with("]\n")
        })
        .map(str::len)
        .sum()
}

/// The span of each outer attribute of the run that ends at `at` in `code`, the nearest first.
/// An inner attribute, and every other code, ends the run.
fn outer_attributes(code: &str, mut at: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    loop {
        let end = code[..at].trim_end_matches(spaces).len();
        if !code[..end].ends_with(']') {
            return found;
        }
        let Some(open) = pair(code.as_bytes(), end - 1) else {
            return found;
        };
        let sign = code[..open].trim_end_matches(spaces);
        if !sign.ends_with('#') {
            return found;
        }
        at = sign.len() - 1;
        found.push(at..end);
    }
}

/// Whether an inner attribute of the run that starts at `at` in `code`, the head of a block,
/// names `should_panic`.
fn inner_names(code: &str, at: usize) -> bool {
    let mut rest = code[at..].trim_start_matches(spaces);
    loop {
        let open = rest
            .strip_prefix('#')
            .and_then(|rest| rest.trim_start_matches(spaces).strip_prefix('!'))
            .map(|rest| rest.trim_start_matches(spaces))
            .filter(|rest| rest.starts_with('['));
        let Some((open, close)) = open.and_then(|open| Some((open, pair(open.as_bytes(), 0)?)))
        else {
            return false;
        };
        if names(&open[..close]) {
            return true;
        }
        rest = open[close + 1..].trim_start_matches(spaces);
    }
}

/// The index of the bracket that pairs with the one `bytes` holds at `at`: behind a `[`, ahead
/// of a `]`. `None` where the text ends first.
fn pair(bytes: &[u8], at: usize) -> Option<usize> {
    let forward = bytes[at] == b'[';
    let mut depth = 0_isize;
    let mut index = at;
    loop {
        match *bytes.get(index)? {
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(index);
        }
        index = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
    }
}

/// Whether `code`, the masked code of an attribute, holds `should_panic` as a word that no `::`
/// precedes. A path that only ends in the word, as `kani::should_panic`, names another
/// attribute.
fn names(code: &str) -> bool {
    code.match_indices(SHOULD_PANIC).any(|(at, _)| {
        word_edges(code, at, at + SHOULD_PANIC.len())
            && !code[..at].trim_end_matches(spaces).ends_with("::")
    })
}

/// What the attribute at `span` says, and `None` where it does not name `should_panic`: the
/// bare attribute names no text, and every shape other than [`SHAPE`] is unreadable.
fn attribute(source: &str, code: &str, span: Range<usize>) -> Option<ExpectedPanic> {
    let written = &code[span.clone()];
    if !names(written) {
        return None;
    }
    let Some(found) = SHAPE.captures(written) else {
        return Some(ExpectedPanic::Unreadable);
    };
    let Some(value) = found.get(1) else {
        return Some(ExpectedPanic::NoText);
    };
    let value = &source[span.start + value.start()..span.start + value.end()];
    Some(literal(value).map_or(ExpectedPanic::Unreadable, ExpectedPanic::Text))
}

/// The text of the one string literal that stands in `value` beside comments and white space,
/// as the compiler decodes it. `value` is a part of a source that its masked code blanks whole,
/// so it holds comments, literals and white space alone.
fn literal(value: &str) -> Option<String> {
    let mut literals = rust_text::lexemes(value)
        .into_iter()
        .filter(|(kind, ..)| *kind != Lexeme::Comment);
    let (Lexeme::String, start, end) = literals.next()? else {
        return None;
    };
    if literals.next().is_some() {
        return None;
    }
    cfg_value(&value[start..end])
}
