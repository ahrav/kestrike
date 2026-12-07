//! Spans count code points in the comment-blanked module. The body retains each quoted
//! delimiter as literal text.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::{Error, uncommented};
use crate::classes::{NONSPACE, SPACE, compiled};
use crate::python::{WORD, is_word};
use crate::text::{self, Text};

static STRING: LazyLock<Regex> = LazyLock::new(|| compiled(r#""(?:\\[\s\S]|[^"\\])*""#));
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A-{{4,}}[ \t]*MODULE[ \t]+{}+[ \t]*-{{4,}}",
        *WORD
    ))
});
static END: LazyLock<Regex> = LazyLock::new(|| compiled(r"={4,}"));
static OPEN: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"(?m)^{NONSPACE}")));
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
    masked(text, false)
}

/// Byte-width padding keeps match offsets valid for slicing the original string.
fn masked(text: &str, byte_width: bool) -> String {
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
                let width = if byte_width { c.len_utf8() } else { 1 };
                out.extend(std::iter::repeat_n(' ', width));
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
/// Each definition has a unique name and all local definitions close within their span.
pub fn definitions(module: &str) -> Result<Definitions, Error> {
    let text = uncommented(module);
    let plain = masked(&text, true);
    let lead = OPEN.find(&text).map_or(text.len(), |m| m.start());
    if let Some(word) = text::words(&text[..lead]).next() {
        return Err(refused(format!(
            "module text {} precedes its first line at column 0",
            repr(word)
        )));
    }
    let header = HEADER.find(&text[lead..]).ok_or_else(|| {
        let line = text[lead..].split('\n').next().unwrap_or("");
        refused(format!(
            "module line {} precedes the module header",
            repr(line)
        ))
    })?;
    let close = END
        .find_at(&plain, lead + header.end())
        .ok_or_else(|| refused("the module has no end"))?;
    if let Some(word) = text::words(&text[close.end()..]).next() {
        return Err(refused(format!(
            "module text {} follows the end of its module",
            repr(word)
        )));
    }
    let mut found = Definitions::default();
    let mut start = lead;
    let mut offset = text[..lead].chars().count();
    let ends = OPEN
        .find_iter(&text[..close.start()])
        .skip(1)
        .map(|m| m.start());
    for end in ends.chain(std::iter::once(close.start())) {
        let raw = &text[start..end];
        let span = &plain[start..end];
        let next_offset = offset + raw.chars().count();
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
                start: offset,
                end: next_offset,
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
        offset = next_offset;
        start = end;
    }
    Ok(found)
}

fn local_definitions(span: &str, start: usize) -> Result<(), &'static str> {
    let mut depth = 0_usize;
    for m in LOCAL.find_iter(&span[start..]) {
        if m.as_str() == "==" {
            if depth == 0 {
                return Err("holds a definition outside a LET");
            }
        } else if !span[..start + m.start()]
            .chars()
            .next_back()
            .is_some_and(is_word)
            && !span[start + m.end()..].chars().next().is_some_and(is_word)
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

/// Reference lookup treats a local binding and a top-level name with the same spelling alike.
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

/// `Some([])` distinguishes an empty conjunction from an absent `Safety` definition.
pub fn safety(module: &str) -> Result<Option<Vec<String>>, Error> {
    let found = definitions(module)?;
    let Some(def) = found.get("Safety") else {
        return Ok(None);
    };
    let mut parts = def.body.split("/\\").map(text::strip_str).peekable();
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
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

#[cfg(test)]
#[path = "definitions_tests.rs"]
mod tests;
