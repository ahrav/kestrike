//! Direct declarations exclude headers inside the span of a closed inline module.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, word_edges};
use crate::production_text::closing;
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
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r##"#\[{SPACE}*path{SPACE}*={SPACE}*(?:r#*)?"([^"]+)"#*{SPACE}*\]"##
    ))
});

pub(super) enum Declaration<'a> {
    Unknown,
    File(Option<&'a str>),
    Inline(&'a str, Option<&'a str>),
}

fn spaces(c: char) -> bool {
    text::is_space(c as u32)
}

fn after_name<'a>(tail: &'a str, source: &str, name: &str) -> Option<&'a str> {
    let matched = |start: &'a str| {
        let at = tail.len() - start.len();
        let end = if name.contains(' ') {
            let mut pos = at;
            for expected in name.chars() {
                if tail[pos..].chars().next()? != expected {
                    return None;
                }
                pos += source.get(pos..)?.chars().next()?.len_utf8();
            }
            &tail[pos..]
        } else {
            start.strip_prefix(name)?
        };
        let rest = end.trim_start_matches(spaces);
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

pub(super) fn declarations<'a>(source: &'a str, name: &str) -> Vec<Declaration<'a>> {
    let code = rust_text::code(source);
    if !name.contains(' ') && !code.contains(name) {
        return Vec::new();
    }
    let mut spans: Vec<Range<usize>> = Vec::new();
    for header in INLINE.find_iter(&code) {
        if spans.last().is_some_and(|r| r.contains(&header.start())) {
            continue;
        }
        if let Some(end) = closing(&code, header.end() - 1) {
            spans.push(header.start()..end)
        }
    }
    let mut result = Vec::new();
    let mut at = 0;
    while let Some(c) = HEADER.captures_at(&code, at) {
        let header = c.get_match();
        let span = spans.get(spans.partition_point(|s| s.end <= header.start()));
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
        if span.is_some_and(|r| r.start < header.start()) || NEVER.is_match(attrs.as_str()) {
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
        } else if let Some(r) = spans
            .get(spans.partition_point(|r| r.end <= delimiter))
            .filter(|r| r.contains(&delimiter))
        {
            result.push(Declaration::Inline(&source[at..r.end - 1], path));
        }
    }
    result
}
