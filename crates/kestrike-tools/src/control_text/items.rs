//! Item ranges share byte offsets with the source, including attributes and closing braces.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::declarations::{inline_spans, masked_name_end, spaces};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::{production_text::closing, rust_text};

fn prefix() -> String {
    format!(r"\A(?:[ \t]*#\[[^\n]*\]\n)*[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn")
}

static NAMED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"{}{SPACE}+({WORD}+)", prefix())));
static LITERAL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"{}({SPACE}+)", prefix())));

fn literal_end(source: &str, code: &str, name: &str) -> Option<usize> {
    let gap = LITERAL.captures(code)?.get(1)?;
    let matches = |start| {
        let at = masked_name_end(code, source, start, name)?;
        let left = code[..at].chars().next_back().is_some_and(is_word);
        let right = code[at..].chars().next().is_some_and(is_word);
        (left != right).then_some(at)
    };
    matches(gap.end()).or_else(|| {
        if !name.starts_with(spaces) {
            return None;
        }
        source[gap.range()]
            .char_indices()
            .rev()
            .take_while(|(i, _)| *i > 0)
            .find_map(|(i, _)| matches(gap.start() + i))
    })
}

/// `opens` holds where a header can start at the head of `tail`: behind its leading spaces and
/// tabs stands `#[`, `pub`, `async` or `fn`, the four starts the pattern of [`prefix`] takes.
fn opens(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let mut at = 0;
    while at < bytes.len() && (bytes[at] == b' ' || bytes[at] == b'\t') {
        at += 1;
    }
    let rest = &bytes[at..];
    rest.starts_with(b"#[")
        || rest.starts_with(b"pub")
        || rest.starts_with(b"async")
        || rest.starts_with(b"fn")
}

/// The length of the run of one-line attributes that `item`, the masked code of an item, starts
/// with: the lines the pattern of [`prefix`] takes ahead of the line of the `fn` header.
pub(super) fn attribute_run(item: &str) -> usize {
    item.split_inclusive('\n')
        .take_while(|line| {
            let line = line.trim_start_matches([' ', '\t']);
            line.starts_with("#[") && line.ends_with("]\n")
        })
        .map(str::len)
        .sum()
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
        if !opens(tail) {
            continue;
        }
        if let Some(offset) = header_end(&source[start..], tail, name, word) {
            ended = start + offset;
            ranges.push(start..ended);
        }
    }
    ranges
}

/// `header_end` gives the end of the header of `name` that starts at the head of `tail`, the masked
/// code of `source` from one line start on, and `None` where no such header starts there. `word`
/// says that `name` holds word characters alone.
pub(super) fn header_end(source: &str, tail: &str, name: &str, word: bool) -> Option<usize> {
    if word {
        NAMED
            .captures(tail)
            .and_then(|c| c.get(1))
            .filter(|m| m.as_str() == name)
            .map(|m| m.end())
    } else {
        literal_end(source, tail, name)
    }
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
    let spans = coded_spans(source, &code, &modules, name).into_iter();
    spans.map(|span| &source[span]).collect()
}

/// The span in `source` of each `fn` item named `name` that stands outside every span of
/// `modules`, the closed inline modules of `code`, the masked code of `source`.
pub(super) fn coded_spans(
    source: &str,
    code: &str,
    modules: &[Range<usize>],
    name: &str,
) -> Vec<Range<usize>> {
    let mut modules = modules.iter().peekable();
    let mut module_end = 0;
    fn_spans(source, code, name)
        .into_iter()
        .filter(|r| {
            while let Some(m) = modules.next_if(|m| m.start < r.start) {
                module_end = module_end.max(m.end);
            }
            r.start >= module_end
        })
        .collect()
}
