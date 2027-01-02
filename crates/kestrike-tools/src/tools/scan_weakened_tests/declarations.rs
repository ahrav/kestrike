//! `declarations` finds matches in the [`code`] view and reads the attribute text from the original source.
//!
//! A fn's name is `scope::name`: the scopes are the names of its enclosing inline modules and a `{}` for each
//! other enclosing brace block. The name drops an `r#` prefix. A fn receives an ignore attribute if its
//! header match is the first to end after the attribute. A test or `cfg` attribute belongs to a fn only as
//! one of its outer attributes, so a macro template's `#[test]` stays with the template's fn. Between those
//! attributes and `fn` the read passes the qualifiers, a macro fragment such as `$vis` and a macro
//! repetition such as `$(#[$meta])*`. It passes a repetition whole, with the attributes inside it, since a
//! repetition can expand to nothing. A `fn` inside an attribute's brackets is part of that attribute and
//! declares nothing, and an `ignore` there marks a test where it is the path of the attribute or of an arm of a
//! `cfg_attr`. An inner attribute, `#![ignore]` at the head of a fn's body, is not read.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::bytes::NoExpand;
use regex::{Match, Regex};

use crate::classes::{SPACE, WORD, compiled, is_word};
use crate::control_text::outer_attributes;
use crate::orderings::sites::opener;
use crate::rust_text::{Lexeme, code, lexemes};
use crate::text::words;

use super::patterns::{REASON, SCOPE, text_of};

pub const TEST: &str = "#[test]";

static HEADER: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\bfn{SPACE}+(?:r#)?\$?{WORD}+")));

static MARK: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?test{SPACE}*\]\z")));

static GUARD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#{SPACE}*\[{SPACE}*(?:r#)?cfg\b")));

/// The start of an outer or an inner attribute, up to its bracket.
static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"#{SPACE}*(?:!{SPACE}*)?\[")));

/// A sign outside ASCII that is no white space of Rust's: a mark, a letter or another sign of a name.
const BEYOND: &str = r"[^\x00-\x7f\x{85}\x{200e}\x{200f}\x{2028}\x{2029}]";

/// A word, a bracket, the comma that parts the arms of a list, the joint of a path or the sign of a macro's variable. A
/// word is read to its end, a mark that no `\w` of [`WORD`] holds among its signs.
static PIECE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?:r#)?(?:{WORD}|{BEYOND})+|[\[\](){{}},$]|::")));

const QUALIFIERS: [&str; 6] = ["pub", "const", "async", "unsafe", "safe", "extern"];

/// Each entry groups one fn name's declarations in file order, with one attribute list per declaration.
pub type Declarations = Vec<(String, Vec<Vec<String>>)>;

/// `payloads` gives the span of each attribute of `text` in its [`code`] view, in file order, from its `#` to
/// its closing bracket. A `#` and a bracket with a literal between them make no attribute. The list ends at an
/// attribute that the text does not close.
fn payloads(text: &str, view: &str) -> Vec<Range<usize>> {
    let (mut spans, mut from) = (Vec::new(), 0);
    while let Some(open) = ATTRIBUTE.find_at(view, from) {
        if (lexemes(&text[open.range()]).iter()).any(|(kind, ..)| *kind != Lexeme::Comment) {
            from = open.end();
            continue;
        }
        let mut depth = 0_usize;
        let closes = |&byte: &u8| {
            match byte {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => {}
            }
            depth == 0
        };
        let bracket = open.end() - 1;
        let Some(length) = view.as_bytes()[bracket..].iter().position(closes) else {
            break;
        };
        from = bracket + length + 1;
        spans.push(open.start()..from);
    }
    spans
}

/// One open bracket of an attribute, as [`ignores`] reads it.
#[derive(Clone, Copy, Default)]
struct List {
    /// Whether it holds attributes: the attribute's own brackets, and the list of a `cfg_attr` that is one.
    holds: bool,
    /// Whether the next word is the path of one of them.
    next: bool,
    /// Where the predicate that a `cfg_attr` opens with starts, and where the comma behind it ends it.
    predicate: Option<(usize, usize)>,
}

/// The word of `piece` without the `r#` that can stand ahead of it.
fn unraw<'h>(piece: &Match<'h>) -> &'h str {
    let word = piece.as_str();
    word.strip_prefix("r#").unwrap_or(word)
}

/// `text` with a blank in the place of each comment.
fn bare(text: &str) -> String {
    let (mut kept, mut from) = (String::with_capacity(text.len()), 0);
    for (kind, start, end) in lexemes(text) {
        if kind == Lexeme::Comment {
            kept.push_str(&text[from..start]);
            kept.push(' ');
            from = end;
        }
    }
    kept.push_str(&text[from..]);
    kept
}

/// Each `ignore` that the outer attribute at `span` of `text` holds as an attribute of its own: as its path, or as the
/// path of an arm of a `cfg_attr`. It is written with the predicate of each `cfg_attr` on the way to it, with no other
/// arm, no comment and no `r#` ahead of its name, so a change of another arm or of a comment leaves it as it was. Any
/// other word of that name, in a predicate, in an argument, in a longer path, in a macro's variable or in the token
/// tree of another attribute, ignores no test.
fn ignores(text: &str, view: &str, span: &Range<usize>) -> Vec<String> {
    let pieces: Vec<Match<'_>> = PIECE.find_iter(&view[span.clone()]).collect();
    let (mut inside, mut found) = (Vec::<List>::new(), Vec::new());
    for (at, piece) in pieces.iter().enumerate() {
        let path = inside.last().is_some_and(|list| list.holds && list.next);
        let is = |at: usize, word: &str| pieces.get(at).is_some_and(|piece| unraw(piece) == word);
        let own = |at: usize, word: &str| path && is(at, word) && !is(at + 1, "::");
        let next = match unraw(piece) {
            "[" if inside.is_empty() => {
                inside.push(List {
                    holds: true,
                    ..List::default()
                });
                true
            }
            "[" | "(" | "{" => {
                let arms = piece.as_str() == "(" && at > 0 && own(at - 1, "cfg_attr");
                inside.push(List {
                    holds: arms,
                    predicate: arms.then_some((piece.end(), piece.end())),
                    ..List::default()
                });
                false
            }
            "]" | ")" | "}" => {
                inside.pop();
                false
            }
            "," => {
                if let Some((start, end)) =
                    inside.last_mut().and_then(|list| list.predicate.as_mut())
                    && start == end
                {
                    *end = piece.start();
                }
                true
            }
            "ignore" if own(at, "ignore") => {
                let mut depth = 0_usize;
                let ends = pieces[at..].iter().find(|piece| {
                    match piece.as_str() {
                        "[" | "(" | "{" => depth += 1,
                        "]" | ")" | "}" if depth == 0 => return true,
                        "]" | ")" | "}" => depth -= 1,
                        "," => return depth == 0,
                        _ => {}
                    }
                    false
                });
                let read =
                    |start: usize, end: usize| bare(&text[span.start + start..][..end - start]);
                let rest = read(piece.end(), ends.map_or(span.len(), Match::start));
                let arm = format!("ignore{}", rest.trim_end());
                let under = |arm: String, (start, end): (usize, usize)| {
                    format!("cfg_attr({}, {arm})", read(start, end).trim())
                };
                let whole =
                    (inside.iter().rev().filter_map(|list| list.predicate)).fold(arm, under);
                found.push(words(&format!("#[{whole}]")).collect::<Vec<_>>().join(" "));
                false
            }
            word => path && word == "cfg_attr",
        };
        if let Some(list) = inside.last_mut() {
            list.next = next;
        }
    }
    found
}

/// `named` pairs each fn header in the [`code`] view with its name, in file order. A match inside one of the
/// attributes `payloads` is no header.
fn named<'v>(view: &'v str, header: &Regex, payloads: &[Range<usize>]) -> Vec<(Match<'v>, String)> {
    let mut scopes = SCOPE.captures(view.as_bytes());
    let mut scope = scopes.next();
    let mut stack: Vec<&str> = Vec::new();
    let mut functions = Vec::new();
    let declares = |header: &Match<'_>| {
        let at = payloads.partition_point(|span| span.end <= header.start());
        payloads
            .get(at)
            .is_none_or(|span| header.start() < span.start)
    };
    for header in header.find_iter(view).filter(declares) {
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
        let spans = attributes(text, &view, header.start());
        let holds = |form: &Regex, span: &Range<usize>| form.is_match(&view[span.clone()]);
        let guards = spans.iter().filter(|span| holds(&GUARD, span));
        Function {
            name,
            guard: guards.flat_map(|span| words(&text[span.clone()])).collect(),
            test: spans.iter().any(|span| holds(&MARK, span)),
        }
    };
    let payloads = payloads(text, &view);
    (named(&view, &HEADER, &payloads).into_iter())
        .map(read)
        .collect()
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
    let payloads = payloads(text, &view);
    let mut functions: Vec<(usize, String, Vec<String>)> = named(&view, &HEADER, &payloads)
        .into_iter()
        .map(|(header, name)| (header.end(), name, Vec::new()))
        .collect();
    let outer = |span: &Range<usize>| !view[span.start + 1..].trim_start().starts_with('!');
    for span in payloads.into_iter().filter(outer) {
        let index = functions.partition_point(|(end, _, _)| *end <= span.end);
        if let Some((_, _, attributes)) = functions.get_mut(index) {
            attributes.extend(ignores(text, &view, &span));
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
