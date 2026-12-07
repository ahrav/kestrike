//! Item ranges share byte offsets with the source, including attributes and closing braces.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::declarations::inline_spans;
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::{production_text::closing, rust_text, text};

fn prefix() -> String {
    format!(r"\A(?:[ \t]*#\[[^\n]*\]\n)*[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn")
}

static NAMED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"{}{SPACE}+({WORD}+)", prefix())));
static LITERAL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"{}({SPACE}+)", prefix())));

fn literal_end(source: &str, code: &str, name: &str) -> Option<usize> {
    let gap = LITERAL.captures(code)?.get(1)?;
    let matches = |mut at: usize| {
        for expected in name.chars() {
            if code[at..].chars().next()? != expected {
                return None;
            }
            at += source[at..].chars().next()?.len_utf8();
        }
        let left = code[..at].chars().next_back().is_some_and(is_word);
        let right = code[at..].chars().next().is_some_and(is_word);
        (left != right).then_some(at)
    };
    matches(gap.end()).or_else(|| {
        // Each leading space in the name consumes one source character, even when its mask spans several bytes.
        name.starts_with(|c: char| text::is_space(c as u32))
            .then(|| {
                source[gap.range()]
                    .char_indices()
                    .rev()
                    .take_while(|(i, _)| *i > 0)
                    .find_map(|(i, _)| matches(gap.start() + i))
            })?
    })
}

pub(super) fn headers(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
    let word = !name.is_empty() && name.chars().all(is_word);
    let mut ranges = Vec::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(i, _)| i + 1)) {
        if start < ended {
            continue;
        }
        let tail = &code[start..];
        let end = if word {
            NAMED
                .captures(tail)
                .and_then(|c| c.get(1))
                .filter(|m| m.as_str() == name)
                .map(|m| m.end())
        } else {
            literal_end(&source[start..], tail, name)
        };
        if let Some(offset) = end {
            ended = start + offset;
            ranges.push(start..ended);
        }
    }
    ranges
}

pub(super) fn fn_spans(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
    headers(source, code, name)
        .into_iter()
        .filter_map(|header| {
            let open = header.end + code[header.end..].find('{')?;
            Some(header.start..closing(code, open)?)
        })
        .collect()
}

pub(super) fn direct_items<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let code = rust_text::code(source);
    let modules = inline_spans(&code);
    fn_spans(source, &code, name)
        .into_iter()
        .filter(|r| !modules.iter().any(|m| m.start < r.start && r.start < m.end))
        .map(|r| &source[r])
        .collect()
}
