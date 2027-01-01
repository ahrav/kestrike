//! The digest of each credited theorem's statement, which the member `theorems` of the trust inventory records. A
//! theorem is a function that `tests` of the declaration names. Its statement is its attributes, its signature and its
//! clauses. The body stays out where an `ensures` or a `returns` stands ahead of it, since the verifier holds the one
//! to the other, and is in where none does: such a function promises what its body asserts.
//!
//! The digest covers the statement and each item of the package that it reaches by name, through any number of steps.
//! Items of one name in two files count as one. A definition of `vstd`, of the standard library or of another crate
//! is no item of the package, and no digest covers it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use super::declaration::check_declaration;
use super::inventory::{DECLARATION, INVENTORY, read_document, scanned_sources};
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{Object, Value};
use crate::python::is_word;
use crate::rust_text::{Unreadable, code_text, lexemes, source_text};
use crate::text::Text;
use crate::tla_check::digest::{Texts, tokens};
use crate::tla_check::reading::{self, Now};

/// The operators of Rust and Verus of more than one character, the longer ahead of a shorter that opens it.
const OPERATORS: [&str; 36] = [
    "<==>", "=~~=", "&&&", "|||", "==>", "<==", "===", "!==", "=~=", "!~=", "..=", "...", "<<=",
    ">>=", "&&", "||", "==", "!=", "<=", ">=", "->", "=>", "::", "..", "<<", ">>", "+=", "-=",
    "*=", "/=", "%=", "^=", "&=", "|=", "~~", "##",
];

/// The words that open an item, each with its name behind it.
const KINDS: [&str; 10] = [
    "const",
    "enum",
    "fn",
    "macro_rules",
    "static",
    "struct",
    "trait",
    "type",
    "union",
    "use",
];

/// The words that open a block of items with no name that a statement could reach.
const BLOCKS: [&str; 3] = ["impl", "mod", "verus"];

/// The words that go on with an item behind a closed brace. Each other word opens the next item.
const ONWARD: [&str; 18] = [
    "as",
    "by",
    "decreases",
    "else",
    "ensures",
    "has",
    "implies",
    "invariant",
    "is",
    "matches",
    "no_unwind",
    "opens_invariants",
    "recommends",
    "requires",
    "returns",
    "via",
    "when",
    "where",
];

/// What the record of the theorems lacks, one line each, and nothing where each theorem of the declaration under `top`
/// holds the digest of its statement as the sources have it.
///
/// # Errors
///
/// `gaps` returns the errors of the reads of the declaration, the inventory and the sources.
pub fn gaps(top: &Path) -> Result<Vec<String>, Error> {
    let declaration = read_document(&top.join(DECLARATION))?;
    check_declaration(declaration.value())?;
    let inventory = read_document(&top.join(INVENTORY))?;
    let Some(Value::Object(credited)) = member(declaration.value(), "tests") else {
        unreachable!("check_declaration admits an object of tests alone");
    };
    let none = Object::new();
    let recorded = match member(inventory.value(), "theorems") {
        None => &none,
        Some(Value::Object(recorded)) => recorded,
        Some(_) => {
            return Err(tool_failure(
                "the inventory's theorems are no object".into(),
            ));
        }
    };
    let texts = package(top, declaration.value())?;
    let now = |theorem: &Text| {
        Some(Now {
            digest: texts.digest(theorem.to_str()?.rsplit("::").next()?)?,
            words: reading::words(credited.get_text(theorem)?),
        })
    };
    let gaps = reading::gaps(recorded, credited.iter().map(|(theorem, _)| theorem), now);
    Ok(gaps.iter().map(|gap| format!("theorem {gap}")).collect())
}

fn member<'v>(document: &'v Value, key: &str) -> Option<&'v Value> {
    match document {
        Value::Object(document) => document.get(key),
        _ => None,
    }
}

/// The items of every source of the package, each name with the statements of all items that bear it.
fn package(top: &Path, declaration: &Value) -> Result<Texts, Error> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (path, spelled) in scanned_sources(top, declaration)? {
        let text = source_text(&path).map_err(|error| match error {
            Unreadable::Io(error) => {
                let error = error.error();
                Error::Os(io::Error::new(error.kind(), format!("{spelled}: {error}")))
            }
            Unreadable::NotUtf8(error) => {
                tool_failure(format!("{spelled} is not UTF-8: {}", error.error()))
            }
        })?;
        let code = code_text(&text, &path).map_err(|error| {
            let line = error.line();
            tool_failure(format!(
                "{spelled}:{line} opens a block comment that never closes"
            ))
        })?;
        items(&lexed(&code), &mut |name: &str, statement: &[&str]| {
            let held = found.entry(name.to_owned()).or_default();
            if !held.is_empty() {
                held.push(String::new());
            }
            held.extend(statement.iter().map(|token| (*token).to_owned()));
        });
    }
    Ok(Texts::new(found.into_iter().map(|(name, statements)| {
        (name, statements.join(" "), statements)
    })))
}

/// The tokens of `code`, whose comments are blanked. A string or a character literal is one token.
fn lexed(code: &str) -> Vec<&str> {
    let (mut found, mut at) = (Vec::new(), 0);
    let between = |text| tokens(text, &OPERATORS).into_iter().map(|token| token.text);
    for (_, start, end) in lexemes(code) {
        found.extend(between(&code[at..start]));
        found.push(&code[start..end]);
        at = end;
    }
    found.extend(between(&code[at..]));
    found
}

/// Hands each item of `tokens` to `held` under its name, with its statement, an item inside an `impl`, a `mod`, a
/// `trait` or a `verus!` among them. A `use` counts under each name that it gives with `as`, the implementation of a
/// trait under its type, and an item of a form that this does not know under each of its words, so none is passed over.
fn items<'t>(tokens: &[&'t str], held: &mut impl FnMut(&'t str, &[&'t str])) {
    let mut rest = tokens;
    while !rest.is_empty() {
        let (item, behind) = rest.split_at(end(rest));
        rest = behind;
        let level: Vec<usize> = level(item).collect();
        let braced = item.last() == Some(&"}");
        let next = |at: usize| item.get(at + 1).copied().unwrap_or_default();
        let opens = |at: &usize| {
            let qualifies = matches!(next(*at), "fn" | "unsafe" | "extern" | "async");
            BLOCKS.contains(&item[*at]) || KINDS.contains(&item[*at]) && !qualifies
        };
        let read = |at: &usize| braced || !matches!(item[*at], "impl" | "verus");
        let Some(at) = level.iter().copied().find(opens).filter(read) else {
            let words = item.iter().filter(|word| word.starts_with(is_word));
            for word in words.collect::<BTreeSet<_>>() {
                held(word, item);
            }
            continue;
        };
        let brace = level.iter().copied().rfind(|at| item[*at] == "{");
        let body = brace.filter(|_| braced);
        match item[at] {
            "use" => {
                for (at, _) in item.iter().enumerate().filter(|(_, word)| **word == "as") {
                    held(next(at), item);
                }
            }
            "impl" => {
                let ends = |at: &usize| item[*at].starts_with(is_word) && next(*at) != "::";
                for from in level.iter().filter(|at| item[**at] == "for") {
                    let named = (from + 1..item.len()).find(ends);
                    held(named.map_or("", |at| item[at]), item);
                }
            }
            "mod" | "verus" => {}
            "macro_rules" => held(next(at + 1), item),
            kind => held(next(at), statement(item, kind, body)),
        }
        if let Some(body) = body.filter(|_| BLOCKS.contains(&item[at]) || item[at] == "trait") {
            items(&item[body + 1..item.len() - 1], held);
        }
    }
}

/// What a statement takes of `item`: a function whose clauses promise something leaves its body out.
fn statement<'i, 't>(item: &'i [&'t str], kind: &str, body: Option<usize>) -> &'i [&'t str] {
    let promises = |head: &&[&str]| {
        head.iter()
            .any(|word| matches!(*word, "ensures" | "returns"))
    };
    let head = body.map(|body| &item[..body]).filter(promises);
    head.filter(|_| kind == "fn").unwrap_or(item)
}

/// The place behind the first item of `tokens`: behind a `;` or a closed brace outside every bracket, where no token
/// goes on with the item. A clause can hold a brace of its own, as a `match` does, and a `,` or an operator goes on
/// behind it.
fn end(tokens: &[&str]) -> usize {
    let closes = |at: &usize| match tokens[*at] {
        ";" => true,
        "}" => tokens
            .get(at + 1)
            .is_none_or(|next| *next == "#" || next.starts_with(is_word) && !ONWARD.contains(next)),
        _ => false,
    };
    level(tokens).find(closes).map_or(tokens.len(), |at| at + 1)
}

/// The places of `tokens` outside every bracket, each bracket's own two among them.
fn level<'t>(tokens: &'t [&str]) -> impl Iterator<Item = usize> + 't {
    let mut depth = 0_usize;
    tokens.iter().enumerate().filter_map(move |(at, token)| {
        let closes = matches!(*token, ")" | "]" | "}");
        depth = depth.saturating_sub(usize::from(closes));
        let outside = depth == 0;
        depth += usize::from(matches!(*token, "(" | "[" | "{"));
        outside.then_some(at)
    })
}

#[cfg(test)]
#[path = "theorems_tests.rs"]
mod tests;
