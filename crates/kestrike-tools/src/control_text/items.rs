//! Item ranges share byte offsets with the source, including attributes and closing braces.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::declarations::{inline_spans, masked_name_end, spaces};
use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::{production_text::closing, rust_text};

fn prefix() -> String {
    format!(r"\A[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn")
}

/// The run of outer attributes at the head of `mask`, a masked code from one line start on: the
/// span of each, from its line's start to its closing bracket. An attribute opens with `#[`
/// behind spaces and tabs and ends its line: either the line it opens on ends with `]`, or its
/// brackets balance on a later line and a line feed follows the closing one. The run ends ahead
/// of the first line that opens no such attribute, and of an attribute that never closes.
pub(super) fn attributes(mask: &str) -> Vec<Range<usize>> {
    let bytes = mask.as_bytes();
    let mut run = Vec::new();
    let mut at = 0;
    loop {
        let mut open = at;
        while bytes
            .get(open)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            open += 1;
        }
        if !bytes[open..].starts_with(b"#[") {
            return run;
        }
        let Some(line) = mask[open..].find('\n') else {
            return run;
        };
        let close = if bytes[open + line - 1] == b']' {
            open + line - 1
        } else {
            let mut depth = 0_usize;
            let closed = bytes[open..].iter().position(|byte| {
                depth += usize::from(*byte == b'[');
                depth -= usize::from(*byte == b']' && depth > 0);
                *byte == b']' && depth == 0
            });
            match closed.map(|closed| open + closed) {
                Some(close) if bytes.get(close + 1) == Some(&b'\n') => close,
                _ => return run,
            }
        };
        run.push(at..close + 1);
        at = close + 2;
    }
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
    header_behind(source, tail, tail, name, word)
}

/// `header_behind` gives [`header_end`]'s answer where the run of attributes is read from `mask`
/// and the header behind the run from `tail`: both stand for `source` from one line start on,
/// and `mask` is its masked code, so a bracket in a literal or a comment of an attribute closes
/// nothing.
pub(super) fn header_behind(
    source: &str,
    tail: &str,
    mask: &str,
    name: &str,
    word: bool,
) -> Option<usize> {
    let run = attributes(mask).last().map_or(0, |last| last.end + 1);
    let end = if word {
        NAMED
            .captures(&tail[run..])
            .and_then(|c| c.get(1))
            .filter(|m| m.as_str() == name)
            .map(|m| m.end())
    } else {
        literal_end(&source[run..], &tail[run..], name)
    };
    end.map(|end| run + end)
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
    coded_items(source, &code, &modules, name)
}

pub(super) fn coded_items<'a>(
    source: &'a str,
    code: &str,
    modules: &[Range<usize>],
    name: &str,
) -> Vec<&'a str> {
    let spans = coded_spans(source, code, modules, name);
    spans.into_iter().map(|span| &source[span]).collect()
}

/// The spans of [`coded_items`]' items in `source`.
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
