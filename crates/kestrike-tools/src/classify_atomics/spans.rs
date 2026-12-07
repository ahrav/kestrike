//! Function ranges use byte offsets in the scanned source, including the header and closing brace.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled};
use crate::production_text::closing;

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"(?m)^[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:const{SPACE}+)?(?:unsafe{SPACE}+)?(?:extern{SPACE}+"C"{SPACE}+)?fn{SPACE}+({WORD}+)"#
    ))
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub body: usize,
    pub end: usize,
    pub name: String,
}

pub fn enclosing_fns(text: &str) -> Vec<Span> {
    HEADER
        .captures_iter(text)
        .filter_map(|cap| {
            let header = cap.get(0)?;
            let body = header.end() + text[header.end()..].find(['{', ';'])?;
            if text.as_bytes()[body] == b';' {
                return None;
            }
            Some(Span {
                start: header.start(),
                body,
                end: closing(text, body)?,
                name: cap[1].to_owned(),
            })
        })
        .collect()
}

pub fn innermost(spans: &[Span], offset: usize) -> Option<&Span> {
    spans
        .iter()
        .rev()
        .find(|span| (span.start..span.end).contains(&offset))
}
