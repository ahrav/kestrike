//! Direct declarations exclude headers inside the span of a closed inline module.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, word_edges};
use crate::{rust_text, text};

fn header_prefix() -> String {
    format!(r"(?:pub(?:\([^)]*\))?{SPACE}+)?mod{SPACE}")
}
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*{}{SPACE}*{WORD}+{SPACE}*\{{",
        header_prefix()
    ))
});
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*((?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]{SPACE}*)*){}",
        header_prefix()
    ))
});
static NEVER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*any{SPACE}*\({SPACE}*\){SPACE}*\){SPACE}*\]"
    ))
});
/// A `#[path]` attribute whose value is one string literal, with the path between its quotes
/// as the one group. The walk follows a module's path where this matches in the code of its
/// attributes, and gives an empty scope for a module none of whose attributes matches while one
/// holds the word.
pub(super) static PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r##"#\[{SPACE}*path{SPACE}*={SPACE}*(?:r#*)?"([^"]+)"#*{SPACE}*\]"##
    ))
});

pub(super) enum Declaration<'a> {
    /// An unrecognized path override supplies an empty scope even with components left. It takes
    /// precedence over an unclosed block and gives the empty scope.
    Unknown,
    File(Option<&'a str>),
    Inline(&'a str, Option<&'a str>),
}

pub(super) fn spaces(c: char) -> bool {
    text::is_space(c as u32)
}

/// A masked byte and its source byte have the same offset. A literal space in a name
/// consumes one source character, even when its mask occupies several bytes.
pub(super) fn masked_name_end(
    code: &str,
    source: &str,
    mut pos: usize,
    name: &str,
) -> Option<usize> {
    for expected in name.chars() {
        if code[pos..].chars().next()? != expected {
            return None;
        }
        pos += source.get(pos..)?.chars().next()?.len_utf8();
    }
    Some(pos)
}

fn after_name<'a>(tail: &'a str, source: &str, name: &str) -> Option<&'a str> {
    let matched = |start: &'a str| {
        let pos = masked_name_end(tail, source, tail.len() - start.len(), name)?;
        let rest = tail[pos..].trim_start_matches(spaces);
        rest.starts_with([';', '{']).then_some(rest)
    };
    let trimmed = tail.trim_start_matches(spaces);
    if name.starts_with(spaces) {
        return tail[..tail.len() - trimmed.len()]
            .char_indices()
            .rev()
            .find_map(|(i, _)| matched(&tail[i..]));
    }
    matched(trimmed)
}

pub(super) fn inline_spans(code: &str) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut headers = INLINE.find_iter(code).peekable();
    if headers.peek().is_none() {
        return spans;
    }
    let mut opened = Vec::new();
    for (i, byte) in code.bytes().enumerate() {
        match byte {
            b'{' => opened.push(headers.next_if(|h| h.end() == i + 1).map(|h| {
                let slot = spans.len();
                spans.push(h.start()..0);
                slot
            })),
            b'}' => {
                if let Some(Some(slot)) = opened.pop() {
                    spans[slot].end = i + 1;
                }
            }
            _ => (),
        }
    }
    spans.retain(|s| s.end != 0);
    spans
}

/// The masked code of one scope text with the spans of its closed inline modules, which every
/// name's lookup in that text shares.
pub(super) struct Scan {
    code: String,
    spans: Vec<Range<usize>>,
}

impl Scan {
    pub(super) fn new(source: &str) -> Self {
        let code = rust_text::code(source);
        let mut spans = inline_spans(&code);
        // Enclosing lookup partitions by end offset, so only increasing ends belong in its index.
        let mut end = 0;
        spans.retain(|s| {
            if s.end <= end {
                return false;
            }
            end = s.end;
            true
        });
        Self { code, spans }
    }
}

/// `scan` is the [`Scan`] of `source`.
pub(super) fn declarations<'a>(source: &'a str, scan: &Scan, name: &str) -> Vec<Declaration<'a>> {
    let Scan { code, spans } = scan;
    let enclosing = |offset| {
        spans
            .get(spans.partition_point(|s| s.end <= offset))
            .filter(|s| s.contains(&offset))
    };
    let mut result = Vec::new();
    let mut at = 0;
    while let Some(c) = HEADER.captures_at(code, at) {
        let header = c.get_match();
        let Some(rest) = after_name(&code[header.end()..], &source[header.end()..], name) else {
            let Some(line) = code[header.start()..].find('\n') else {
                break;
            };
            at = header.start() + line + 1;
            continue;
        };
        let delimiter = code.len() - rest.len();
        at = delimiter + 1;
        let attrs = c.get(1).expect("the header captures its attributes");
        if enclosing(header.start()).is_some_and(|r| r.start < header.start())
            || NEVER.is_match(attrs.as_str())
        {
            continue;
        }
        let path = PATH
            .captures_iter(&source[attrs.range()])
            .find(|p| code.as_bytes()[attrs.start() + p.get_match().start()] == b'#')
            .and_then(|p| p.get(1))
            .map(|m| m.as_str());
        if path.is_none()
            && attrs
                .as_str()
                .match_indices("path")
                .any(|(i, _)| word_edges(attrs.as_str(), i, i + 4))
        {
            result.push(Declaration::Unknown);
        } else if rest.starts_with(';') {
            result.push(Declaration::File(path));
        } else if let Some(r) = enclosing(delimiter) {
            result.push(Declaration::Inline(&source[at..r.end - 1], path));
        }
    }
    result
}
