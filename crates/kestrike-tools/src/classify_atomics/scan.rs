//! Offsets count bytes in the source text. These scanners implement the census patterns' lookaround checks.

use crate::classes::is_word;
use crate::text::{Text, is_space};

/// `unpaired` maps each lone surrogate U+D800 + n to the private-use code point U+F0000 + n, a character
/// outside the word and space classes that no UTF-8 source of the checkout holds, so two distinct surrogates
/// stay distinct.
pub(super) fn unpaired(text: &Text) -> String {
    text.code_points()
        .filter_map(|code| match code {
            0xD800..=0xDFFF => char::from_u32(0xF0000 + (code - 0xD800)),
            _ => char::from_u32(code),
        })
        .collect()
}

pub(super) fn space(c: char) -> bool {
    is_space(u32::from(c))
}

/// Python's `\b` at `at`: a word character on exactly one side, the text's ends reading as no word.
pub(super) fn boundary(text: &str, at: usize) -> bool {
    let before = text[..at].chars().next_back().is_some_and(is_word);
    let after = text[at..].chars().next().is_some_and(is_word);
    before != after
}

pub(super) fn word_before(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_some_and(is_word)
}

pub(super) fn skip_space(text: &str, at: usize) -> usize {
    at + text[at..].len() - text[at..].trim_start_matches(space).len()
}

pub(super) fn next_char(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(1, char::len_utf8)
}

pub(super) fn word_end(text: &str, at: usize) -> usize {
    at + text[at..].len() - text[at..].trim_start_matches(is_word).len()
}

/// Returns the byte offset past `close` when `literal` starts at `at` and zero or more whitespace
/// characters separate it from `close`.
pub(super) fn then_char(text: &str, at: usize, literal: &str, close: char) -> Option<usize> {
    let after = at + literal.len();
    if !text[at..].starts_with(literal) {
        return None;
    }
    let q = skip_space(text, after);
    text[q..].starts_with(close).then(|| q + close.len_utf8())
}

/// The first offset at or after `at` where `matcher` matches, with the match's end. Candidates step one
/// code point at a time, as a backtracking search tries each start.
pub(super) fn search(
    text: &str,
    at: usize,
    matcher: impl Fn(&str, usize) -> Option<usize>,
) -> Option<(usize, usize)> {
    search_at(text, at, None, matcher)
}

pub(super) fn search_at(
    text: &str,
    mut at: usize,
    starts: Option<&[u8]>,
    matcher: impl Fn(&str, usize) -> Option<usize>,
) -> Option<(usize, usize)> {
    let mut table = [false; 256];
    for &b in starts.unwrap_or_default() {
        table[usize::from(b)] = true;
    }
    while at <= text.len() {
        if starts.is_some() {
            at += text.as_bytes()[at..]
                .iter()
                .position(|&b| table[usize::from(b)])?;
        }
        if let Some(end) = matcher(text, at) {
            return Some((at, end));
        }
        if at == text.len() {
            break;
        }
        at = next_char(text, at);
    }
    None
}

pub(super) fn write_method(text: &str, at: usize) -> Option<usize> {
    let run = text[at..]
        .find(|c: char| !(c.is_ascii_lowercase() || c == '_'))
        .map_or(text.len(), |n| at + n);
    let name = &text[at..run];
    let known = matches!(name, "store" | "swap" | "as_ptr" | "get_mut" | "into_inner")
        || (name.len() > "fetch_".len() && name.starts_with("fetch_"))
        || name.starts_with("compare_exchange");
    known.then_some(run)
}

/// Returns the byte offset past `(` when `.` at `at` precedes a recognized write method and `(`.
/// Whitespace is optional on either side of the method name.
pub(super) fn write_call(text: &str, at: usize) -> Option<usize> {
    if !text[at..].starts_with('.') {
        return None;
    }
    let run = write_method(text, skip_space(text, at + 1))?;
    let q = skip_space(text, run);
    text[q..].starts_with('(').then_some(q + 1)
}

/// The byte offset past the bracket that closes the one at `at`, or `None` where none stands there or none closes it.
pub(super) fn bracketed(text: &str, at: usize) -> Option<usize> {
    if !text[at..].starts_with('[') {
        return None;
    }
    let mut depth = 0i64;
    for (i, c) in text[at..].char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => (),
        }
        if depth == 0 {
            return Some(at + i + 1);
        }
    }
    None
}

/// The byte offset past the indexes behind a place expression at `at`, and past up to `open` parentheses that close
/// around it, with the whitespace behind them.
pub(super) fn past_place(text: &str, at: usize, mut open: usize) -> usize {
    let mut end = skip_space(text, at);
    loop {
        let next = match text[end..].starts_with(')') && open > 0 {
            true => {
                open -= 1;
                Some(end + 1)
            }
            false => bracketed(text, end),
        };
        let Some(next) = next else { return end };
        end = skip_space(text, next);
    }
}

pub(super) fn calls_write(text: &str) -> bool {
    search(text, 0, write_call).is_some()
}

/// The regex treats each word literally and matches adjacent words whatever whitespace separates them
/// in the source text.
pub(super) fn loose(text: &str) -> regex::Regex {
    let words: Vec<String> = crate::text::words(text).map(regex::escape).collect();
    crate::classes::compiled(&words.join(&format!("{}*", crate::classes::SPACE)))
}

pub(super) fn first_bytes(words: &[&str]) -> Option<Vec<u8>> {
    words
        .iter()
        .map(|w| w.as_bytes().first().copied())
        .collect()
}
