//! `declarations` finds matches in the [`code`] view and reads the attribute text from the original source.
//!
//! A fn's name is `scope::name`: the scopes are the names of its enclosing inline modules and a `{}` for each
//! other enclosing brace block. The name drops an `r#` prefix. A fn receives an ignore attribute if its
//! header match is the first to end after the attribute. A test or `cfg` attribute belongs to a fn only as
//! one of its outer attributes, so a macro template's `#[test]` stays with the template's fn.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::bytes::NoExpand;
use regex::{Match, Regex};

use crate::classes::{SPACE, WORD, compiled};
use crate::rust_text::{FUNCTION, IGNORE, code};
use crate::text::words;

use super::patterns::{REASON, SCOPE, text_of};

pub const TEST: &str = "#[test]";

static HEADER: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\bfn{SPACE}+(?:r#)?\$?{WORD}+")));

static MARK: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?test{SPACE}*\]\z")));

static GUARD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?cfg\b")));

const QUALIFIERS: [&str; 6] = ["pub", "const", "async", "unsafe", "safe", "extern"];

/// Each entry groups one fn name's declarations in file order, with one attribute list per declaration.
pub type Declarations = Vec<(String, Vec<Vec<String>>)>;

/// `named` pairs each fn header in the [`code`] view with its name, in file order.
fn named<'v>(view: &'v str, header: &Regex) -> Vec<(Match<'v>, String)> {
    let mut scopes = SCOPE.captures(view.as_bytes());
    let mut scope = scopes.next();
    let mut stack: Vec<&str> = Vec::new();
    let mut functions = Vec::new();
    for header in header.find_iter(view) {
        while let Some(open) = scope
            .as_ref()
            .filter(|open| open.get(0).expect("group 0 is the match").end() <= header.start())
        {
            let whole = open.get(0).expect("group 0 is the match");
            if whole.as_bytes() != b"}" {
                stack.push(open.name("module").map_or("{}", text_of));
            } else {
                stack.pop();
            }
            scope = scopes.next();
        }
        let last = words(header.as_str())
            .last()
            .expect("a fn header holds its name");
        stack.push(last.strip_prefix("r#").unwrap_or(last));
        functions.push((header, stack.join("::")));
        stack.pop();
    }
    functions
}

pub struct Function {
    pub name: String,
    /// `guard` distinguishes declarations with the same fn name under different `cfg` conditions.
    pub guard: String,
    pub test: bool,
}

pub fn functions(text: &str) -> Vec<Function> {
    let view = code(text);
    let read = |(header, name): (Match<'_>, String)| {
        let spans = attributes(&view[..header.start()]);
        let holds = |form: &Regex, span: &Range<usize>| form.is_match(&view[span.clone()]);
        let guards = spans.iter().filter(|span| holds(&GUARD, span));
        Function {
            name,
            guard: guards.flat_map(|span| words(&text[span.clone()])).collect(),
            test: spans.iter().any(|span| holds(&MARK, span)),
        }
    };
    named(&view, &HEADER).into_iter().map(read).collect()
}

fn attributes(ahead: &str) -> Vec<Range<usize>> {
    let mut ahead = ahead.trim_end();
    while let Some(rest) = QUALIFIERS.iter().find_map(|word| ahead.strip_suffix(word)) {
        ahead = rest.trim_end();
    }
    if let Some((rest, _)) = ahead
        .strip_suffix(')')
        .and_then(|path| path.rsplit_once('('))
        && let Some(rest) = rest.trim_end().strip_suffix("pub")
    {
        ahead = rest.trim_end();
    }
    let mut found = Vec::new();
    while let Some(rest) =
        opening(ahead).and_then(|open| ahead[..open].trim_end().strip_suffix('#'))
    {
        found.push(rest.len()..ahead.len());
        ahead = rest.trim_end();
    }
    found
}

fn opening(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut edges = text
        .ends_with(']')
        .then(|| text.rmatch_indices(['[', ']']))?;
    edges.find_map(|(at, edge)| {
        depth = if edge == "]" { depth + 1 } else { depth - 1 };
        (depth == 0).then_some(at)
    })
}

pub fn declarations(text: &str) -> Declarations {
    let view = code(text);
    let mut functions: Vec<(usize, String, Vec<String>)> = named(&view, &FUNCTION)
        .into_iter()
        .map(|(header, name)| (header.end(), name, Vec::new()))
        .collect();
    for attribute in IGNORE.find_iter(&view) {
        let index = functions.partition_point(|(end, _, _)| *end <= attribute.end());
        if let Some((_, _, attributes)) = functions.get_mut(index) {
            let written: Vec<&str> = words(&text[attribute.start()..attribute.end()]).collect();
            attributes.push(written.join(" "));
        }
    }
    let mut found: Declarations = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (_, name, attributes) in functions {
        let at = *index.entry(name.clone()).or_insert_with(|| {
            found.push((name, Vec::new()));
            found.len() - 1
        });
        found[at].1.push(attributes);
    }
    found
}

pub fn plain(attributes: &[String]) -> usize {
    attributes
        .iter()
        .filter(|attribute| attribute.starts_with("#[ignore"))
        .count()
}

/// `conditions` returns the attribute texts with each `ignore = ".."` reason replaced by `ignore` and every
/// white-space code point removed.
pub fn conditions(attributes: &[String]) -> HashSet<String> {
    attributes
        .iter()
        .map(|attribute| {
            let bare = REASON
                .regex()
                .replace_all(attribute.as_bytes(), NoExpand(b"ignore"));
            let bare = String::from_utf8_lossy(&bare);
            words(&bare).collect()
        })
        .collect()
}
