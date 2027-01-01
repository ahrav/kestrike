//! `declarations` finds matches in the [`code`] view and reads the attribute text from the original source.
//!
//! A fn's name is `scope::name`: the scopes are the names of its enclosing inline modules and a `{}` for each
//! other enclosing brace block. The name drops an `r#` prefix. A fn receives an ignore attribute if its
//! header match is the first to end after the attribute. A test or `cfg` attribute belongs to a fn only as
//! one of its outer attributes, so a macro template's `#[test]` stays with the template's fn. Between those
//! attributes and `fn` the read passes the qualifiers, a macro fragment such as `$vis` and a macro
//! repetition such as `$(#[$meta])*`. It passes a repetition whole, with the attributes inside it, since a
//! repetition can expand to nothing.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::bytes::NoExpand;
use regex::{Match, Regex};

use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::control_text::outer_attributes;
use crate::orderings::sites::{body_open, opener};
use crate::production_text::closing;
use crate::rust_text::{IGNORE, code};
use crate::text::words;

use super::patterns::{REASON, SCOPE, text_of};

pub const TEST: &str = "#[test]";

static HEADER: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\bfn{SPACE}+(?:r#)?\$?{WORD}+")));

static MARK: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?test{SPACE}*\]\z")));

static GUARD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?cfg\b")));

static HARNESS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\bkani{SPACE}*::{SPACE}*proof\b")));

static MODEL: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\bloom{SPACE}*::{SPACE}*model\b")));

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
    /// `proves` holds for a Kani harness and for a function whose body names `loom::model`.
    pub proves: bool,
    /// `body` is the block of the fn, and empty for a fn that declares none.
    pub body: Range<usize>,
}

pub fn functions(text: &str) -> Vec<Function> {
    let view = code(text);
    let read = |(header, name): (Match<'_>, String)| {
        let spans = attributes(text, &view, header.start());
        let holds = |form: &Regex, span: &Range<usize>| form.is_match(&view[span.clone()]);
        let guards = spans.iter().filter(|span| holds(&GUARD, span));
        let body = body_open(&view, header.end())
            .and_then(|open| Some(open..closing(&view, open)?))
            .unwrap_or_default();
        Function {
            name,
            guard: guards.flat_map(|span| words(&text[span.clone()])).collect(),
            test: spans.iter().any(|span| holds(&MARK, span)),
            proves: spans.iter().any(|span| holds(&HARNESS, span)) || holds(&MODEL, &body),
            body,
        }
    };
    named(&view, &HEADER).into_iter().map(read).collect()
}

/// `attributes` returns the outer attribute spans for the `fn` at `header`, nearest first. It joins the
/// runs of attributes that only [`passed`] text separates.
fn attributes(text: &str, view: &str, header: usize) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = header;
    loop {
        let run = outer_attributes(text, view, passed(&view[..at]).len());
        let Some(first) = run.last() else {
            return found;
        };
        at = first.start;
        found.extend(run);
    }
}

/// `passed` trims from the end of `ahead` the text that may stand between two outer attributes of a fn or
/// between them and `fn`: white space, the qualifiers, a `pub(..)`, a macro fragment and a macro repetition.
fn passed(mut ahead: &str) -> &str {
    loop {
        ahead = ahead.trim_end();
        let rest = fragment(ahead)
            .or_else(|| QUALIFIERS.iter().find_map(|word| ahead.strip_suffix(word)))
            .or_else(|| restricted(ahead))
            .or_else(|| repetition(ahead));
        let Some(rest) = rest else {
            return ahead;
        };
        ahead = rest;
    }
}

fn restricted(ahead: &str) -> Option<&str> {
    let (rest, _) = ahead.strip_suffix(')')?.rsplit_once('(')?;
    rest.trim_end().strip_suffix("pub")
}

fn fragment(ahead: &str) -> Option<&str> {
    let sign = ahead.trim_end_matches(is_word);
    sign.strip_suffix('$').filter(|_| sign.len() < ahead.len())
}

/// `repetition` returns the text ahead of the macro repetition that ends `ahead`: `$(..)`, its separator
/// and its `*`, `+` or `?`. White space and the brackets `()[]{}` delimit the separator.
fn repetition(ahead: &str) -> Option<&str> {
    let separated = ahead.strip_suffix(['*', '+', '?'])?.trim_end();
    let separator = |c: char| !c.is_whitespace() && !"()[]{}".contains(c);
    let body = separated.trim_end_matches(separator).trim_end();
    let inside = body.strip_suffix(')')?;
    let open = opener(inside, inside.len()).filter(|&open| inside.as_bytes()[open] == b'(')?;
    inside[..open].strip_suffix('$')
}

pub fn declarations(text: &str) -> Declarations {
    let view = code(text);
    let mut functions: Vec<(usize, String, Vec<String>)> = named(&view, &HEADER)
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
