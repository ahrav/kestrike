//! Reads top-level TLA+ definitions and their name references. Span offsets count code points
//! in the comment-blanked module. Delimiter scans mask string contents; returned bodies keep them.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::{Error, uncommented};
use crate::classes::{NONSPACE, SPACE, compiled};
use crate::python::{WORD, is_word};
use crate::text::{self, Text};

static STRING: LazyLock<Regex> = LazyLock::new(|| compiled(r#""(?:\\[\s\S]|[^"\\])*""#));
static MODULE_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A-{{4,}}[ \t]*MODULE[ \t]+{}+[ \t]*-{{4,}}",
        *WORD
    ))
});
static MODULE_END: LazyLock<Regex> = LazyLock::new(|| compiled(r"={4,}"));
static LINE_OPEN: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"(?m)^{NONSPACE}")));
static MODULE_LINE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(?:-{4,}|EXTENDS|CONSTANTS?|VARIABLES?|ASSUME|RECURSIVE)"));
static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A([A-Za-z_]{}*)(?:{SPACE}*\([^)]*\))?{SPACE}*==",
        *WORD
    ))
});
static LOCAL: LazyLock<Regex> = LazyLock::new(|| compiled(r"LET|IN|=="));

/// `start..end` counts code points in the comment-blanked module; `body` begins just after `==`.
#[derive(Debug)]
pub struct Definition {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub body: String,
}

/// Name lookup and iteration refer to the same entry in module order.
#[derive(Debug, Default)]
pub struct Definitions {
    ordered: Vec<Definition>,
    indices: HashMap<String, usize>,
}

impl Definitions {
    /// Replacing a binding in the returned map leaves the parsed definitions intact.
    pub fn bodies(&self) -> HashMap<&str, &str> {
        self.ordered
            .iter()
            .map(|def| (def.name.as_str(), def.body.as_str()))
            .collect()
    }

    pub fn ordered(&self) -> &[Definition] {
        &self.ordered
    }

    pub fn get(&self, name: &str) -> Option<&Definition> {
        self.indices.get(name).map(|&at| &self.ordered[at])
    }
}

/// Closed strings keep their quotes, line feeds and code-point length. An unmatched quote
/// remains part of the surrounding text.
pub fn unquoted(text: &str) -> String {
    masked(text, |_| 1)
}

/// Byte-width padding keeps match offsets valid for slicing the original string.
fn masked(text: &str, width: impl Fn(char) -> usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for literal in STRING.find_iter(text) {
        let start = literal.start() + 1;
        let end = literal.end() - 1;
        out.push_str(&text[at..start]);
        for c in text[start..end].chars() {
            if c == '\n' {
                out.push(c);
            } else {
                out.extend(std::iter::repeat_n(' ', width(c)));
            }
        }
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

fn refused(sentence: impl Into<Text>) -> Error {
    Error::Refused(sentence.into())
}

fn repr(s: &str) -> String {
    Text::from(s).repr()
}

/// Reads the column-zero spans between the module header and the first unquoted end marker.
///
/// # Errors
/// [`Error::Refused`] reports text before the first span, an invalid module header, a missing
/// module end or text after the end, in that order. Within each span it reports an unknown
/// head or a duplicate name before checking local syntax: `IN` requires an open `LET`, a second
/// `==` requires a local definition, and each `LET` must close by the end of the span.
pub fn definitions(module: &str) -> Result<Definitions, Error> {
    let text = uncommented(module);
    let plain = masked(&text, char::len_utf8);
    let lead = LINE_OPEN.find(&text).map_or(text.len(), |m| m.start());
    if let Some(word) = text::words(&text[..lead]).next() {
        return Err(refused(format!(
            "module text {} precedes its first line at column 0",
            repr(word)
        )));
    }
    let header = MODULE_HEADER.find(&text[lead..]).ok_or_else(|| {
        let line = text[lead..].split('\n').next().unwrap_or("");
        refused(format!(
            "module line {} precedes the module header",
            repr(line)
        ))
    })?;
    let close = MODULE_END
        .find_at(&plain, lead + header.end())
        .ok_or_else(|| refused("the module has no end"))?;
    if let Some(word) = text::words(&text[close.end()..]).next() {
        return Err(refused(format!(
            "module text {} follows the end of its module",
            repr(word)
        )));
    }
    let mut found = Definitions::default();
    let mut byte_start = lead;
    let mut point_start = text[..lead].chars().count();
    let ends = LINE_OPEN
        .find_iter(&text[..close.start()])
        .skip(1)
        .map(|m| m.start());
    for byte_end in ends.chain(std::iter::once(close.start())) {
        let raw = &text[byte_start..byte_end];
        let span = &plain[byte_start..byte_end];
        let point_end = point_start + raw.chars().count();
        let line = || {
            repr(
                raw.split(|c: char| text::is_line_break(c.into()))
                    .next()
                    .unwrap_or(""),
            )
        };
        let header_end = if let Some(m) = MODULE_LINE.find(span).filter(|m| {
            m.as_str().starts_with('-') || !span[m.end()..].chars().next().is_some_and(is_word)
        }) {
            m.end()
        } else if let Some(m) = DEFINITION.captures(span) {
            let name = &m[1];
            if found
                .indices
                .insert(name.to_owned(), found.ordered.len())
                .is_some()
            {
                return Err(refused(format!("the module defines {name} twice")));
            }
            let head = m.get(0).expect("a capture includes its match").end();
            found.ordered.push(Definition {
                name: name.to_owned(),
                start: point_start,
                end: point_end,
                body: raw[head..].to_owned(),
            });
            head
        } else {
            return Err(refused(format!(
                "module line {} opens no definition the reader knows",
                line()
            )));
        };
        if let Err(reason) = local_definitions(span, header_end) {
            return Err(refused(format!(
                "the span of module line {} {reason}",
                line()
            )));
        }
        point_start = point_end;
        byte_start = byte_end;
    }
    Ok(found)
}

fn local_definitions(span: &str, header_bytes: usize) -> Result<(), &'static str> {
    let mut depth = 0_usize;
    for m in LOCAL.find_iter(&span[header_bytes..]) {
        if m.as_str() == "==" {
            if depth == 0 {
                return Err("holds a definition outside a LET");
            }
        } else if !span[..header_bytes + m.start()]
            .chars()
            .next_back()
            .is_some_and(is_word)
            && !span[header_bytes + m.end()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            if m.as_str() == "LET" {
                depth += 1;
            } else {
                depth = depth
                    .checked_sub(1)
                    .ok_or("closes a LET it does not open")?;
            }
        }
    }
    if depth == 0 {
        Ok(())
    } else {
        Err("leaves a LET open")
    }
}

fn name_start(word: &str) -> bool {
    matches!(
        word.as_bytes().first(),
        Some(b'A'..=b'Z' | b'a'..=b'z' | b'_')
    )
}

/// A leading digit excludes the entire word, including any letters behind it.
pub fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| !is_word(c)).filter(|word| name_start(word))
}

/// A subscript such as `_vars` references `vars` even when joined to a fairness operator.
pub fn names(text: &str) -> impl Iterator<Item = &str> {
    identifiers(text).flat_map(|word| {
        std::iter::once(word).chain(word.match_indices('_').filter_map(|(i, _)| {
            let suffix = &word[i + 1..];
            (!suffix.is_empty()).then_some(suffix)
        }))
    })
}

/// Follows references in the supplied name-to-body map, including any bindings the caller replaced.
/// A defined root belongs to its own result; a missing root gives an empty set. A matching name
/// in a string or local binding counts as a reference to the map entry of that spelling.
pub fn reached<'a>(found: &HashMap<&'a str, &'a str>, root: &str) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<_> = found.get_key_value(root).into_iter().collect();
    while let Some((&name, &body)) = pending.pop() {
        if seen.insert(name) {
            pending.extend(names(body).filter_map(|name| found.get_key_value(name)));
        }
    }
    seen
}

/// Returns the bare names in `Safety`, in order. An empty body gives `Some([])`; an absent
/// definition gives `None`.
///
/// # Errors
/// A refusal from [`definitions`] passes through. [`Error::Refused`] also reports a conjunct
/// that is not a bare name, including an empty part after the optional leading `/\`.
pub fn safety(module: &str) -> Result<Option<Vec<String>>, Error> {
    let found = definitions(module)?;
    let Some(def) = found.get("Safety") else {
        return Ok(None);
    };
    safety_conjuncts(&def.body).map(Some)
}

pub(super) fn safety_conjuncts(body: &str) -> Result<Vec<String>, Error> {
    let mut parts = body.split("/\\").map(text::strip_str).peekable();
    parts.next_if_eq(&"");
    parts
        .map(|part| {
            if name_start(part) && part.chars().all(is_word) {
                Ok(part.to_owned())
            } else {
                Err(refused(format!(
                    "Safety conjunct {} is not a bare definition name",
                    repr(part)
                )))
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "definitions_tests.rs"]
mod tests;
