//! Function ranges use byte offsets in the scanned source, including the header and closing brace.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled};
use crate::production_text::closing;

pub(super) static VIS: LazyLock<String> =
    LazyLock::new(|| format!(r"[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?"));

#[cfg(test)]
thread_local! { pub(super) static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"(?m)^{}(?:const{SPACE}+)?(?:unsafe{SPACE}+)?(?:extern{SPACE}+"C"{SPACE}+)?fn{SPACE}+({WORD}+)"#,
        *VIS
    ))
});

/// Half-open range of source bytes, with `body` at the opening brace and `end` just past its mate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub body: usize,
    pub end: usize,
    pub name: String,
}

pub(super) fn body_start(text: &str, after: usize) -> Option<usize> {
    let open = after + text[after..].find(['{', ';'])?;
    (text.as_bytes()[open] == b'{').then_some(open)
}

/// Matching an `extern` header requires the literal ABI string `"C"` in `text`.
pub fn enclosing_fns(text: &str) -> Vec<Span> {
    #[cfg(test)]
    PARSES.set(PARSES.get() + 1);
    HEADER
        .captures_iter(text)
        .filter_map(|cap| {
            let header = cap.get_match();
            let body = body_start(text, header.end())?;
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
