//! What the models of the lanes `tlc` and `quint` state, at the merge base and at the head.
//!
//! Both lanes hold a property by its name and its case's outcome, so a property that reads true, or that
//! lost one of its conjuncts, passes them. In a TLA+ module the properties are the names that the base's
//! registry lists for a case, with the operators of the module that such a one reaches. In a Quint module
//! they are the values and temporal formulas that the module declares at its top, its witnesses among them.
//!
//! The count of conjuncts says how many stand and not what they state: a smaller set under a quantifier
//! keeps it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled};
use crate::json::{self, Value};
use crate::rust_text::code;
use crate::text::{newlines, words};
use crate::tla_check::{Definitions, definitions, reached, unquoted};

use super::statements::{fell, last};
use super::{Change, Class, Failure, Shown};

/// The TLC lane's registry, which lists each case's invariants and properties.
pub const TLC: &str = "verification/tlc/expected.json";

static MODULE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(?m)^module{SPACE}+({WORD}+)")));

static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^([ \t]+)(?:pure{SPACE}+)?(?:const|type|import|export|assume|var|val|def|action|temporal|run)\b"
    ))
});

static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^([ \t]*)(?:pure{SPACE}+)?(?:val|temporal){SPACE}+({WORD}+)[^=\n]*="
    ))
});

static AND: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\band\b({SPACE}*\{{)?")));

/// `model` holds for a module that [`tla`] or [`quint`] reads.
pub fn model(path: &str) -> bool {
    let within = |root: &str, kind: &str| {
        path.strip_prefix(root)
            .and_then(|name| name.strip_suffix(kind))
            .is_some_and(|name| !name.contains('/'))
    };
    within("tla/", ".tla") || within("quint/", ".qnt")
}

/// A case's invariants and properties, by the case's name.
pub type Listed = BTreeMap<String, BTreeSet<String>>;

/// `listed` reads the registry's text, empty at a commit that lacks it.
pub fn listed(text: &str) -> Result<Listed, Failure> {
    let mut found = Listed::new();
    if text.is_empty() {
        return Ok(found);
    }
    let registry =
        json::parse(text).map_err(|error| Failure::Refused(format!("{TLC}: {error}")))?;
    let member = |value: &Value, name: &str| match value {
        Value::Object(object) => object.get(name).cloned(),
        _ => None,
    };
    if let Some(Value::Object(cases)) = member(&registry, "cases") {
        for (case, pin) in cases.iter() {
            let names = ["invariants", "properties"]
                .iter()
                .filter_map(|kind| member(pin, kind))
                .filter_map(|names| match names {
                    Value::Array(names) => Some(names),
                    _ => None,
                })
                .flatten()
                .filter_map(|name| match name {
                    Value::String(name) => Some(name.to_string()),
                    _ => None,
                });
            found.insert(case.to_string(), names.collect());
        }
    }
    Ok(found)
}

/// `dropped` reports each name that a case of the base's registry checks and the head's registry does not
/// check in a case of that name.
pub fn dropped(old: &Listed, new: &Listed) -> Vec<Change> {
    let mut found = Vec::new();
    let none = BTreeSet::new();
    for (case, names) in old {
        for name in names.difference(new.get(case).unwrap_or(&none)) {
            found.push(Change::new(
                Class::StatementEmptied,
                format!("{case} {name}"),
                Shown::Word("checked".to_owned()),
                Shown::absent(),
            ));
        }
    }
    found
}

/// `tla` reports each property of the TLA+ module at `path` whose conjuncts fell in number. A base's text
/// that the reader of definitions refuses declares none, and so does a module that left. Both texts end their
/// lines as the lane's judge reads them ([`newlines`]), so a comment ends where it ends there.
///
/// # Errors
///
/// `tla` refuses a head's text that the reader of definitions refuses, with the path and the reason, where a
/// property of the base's text counts one conjunct or more. With none there is nothing to lose.
pub fn tla(
    path: &str,
    old: &str,
    new: &str,
    named: &BTreeSet<String>,
) -> Result<Vec<Change>, Failure> {
    let [old, new] = [old, new].map(|text| newlines(text.to_owned()));
    let old = definitions(&old).unwrap_or_default();
    let bodies = old.bodies();
    let properties: BTreeSet<&str> = named
        .iter()
        .flat_map(|name| reached(&bodies, name))
        .collect();
    let count = |body: &str| {
        let plain = unquoted(body);
        let joined = plain.matches("/\\").count();
        let leads = plain.trim_start().starts_with("/\\");
        usize::from(!leads) + joined
    };
    let stated: Vec<(&str, usize)> = properties
        .into_iter()
        .map(|name| (name, conjuncts(bodies[name], "TRUE", count)))
        .filter(|(_, before)| *before > 0)
        .collect();
    let new = if new.is_empty() || stated.is_empty() {
        Definitions::default()
    } else {
        definitions(&new).map_err(|error| Failure::Refused(format!("{path}: {error}")))?
    };
    let changes = stated.into_iter().filter_map(|(name, before)| {
        let after = new.get(name).map(|def| conjuncts(&def.body, "TRUE", count));
        (after.unwrap_or(0) < before).then(|| fell(format!("{name} conjuncts"), before, after))
    });
    Ok(changes.collect())
}

/// `quint` reports each value of a Quint module whose conjuncts fell in number. A value that left its
/// module is no finding where the text gains one of that name, in another module, with as many.
pub fn quint(old: &str, new: &str) -> Vec<Change> {
    let (before, after) = (values(old), values(new));
    let held: BTreeSet<&str> = before.iter().map(|(name, _)| name.as_str()).collect();
    let kept = |name: &String, count: usize| {
        after
            .iter()
            .filter(|(gained, _)| !held.contains(gained.as_str()) && last(gained) == last(name))
            .any(|&(_, gained)| gained >= count)
    };
    before
        .iter()
        .filter_map(|(name, count)| {
            let now = after.iter().find(|(held, _)| held == name);
            let now = now.map(|(_, count)| *count);
            let stands = now.map_or_else(|| kept(name, *count), |now| now >= *count);
            (!stands).then(|| fell(format!("{name} conjuncts"), *count, now))
        })
        .collect()
}

fn conjuncts(body: &str, holds: &str, count: impl Fn(&str) -> usize) -> usize {
    if words(body).eq([holds]) {
        0
    } else {
        count(body)
    }
}

/// `values` gives each value and temporal formula that a module of `text` declares at its top, as
/// `module::name`, with its count of conjuncts, in order. The first declaration sets the indentation of a
/// module's top.
fn values(text: &str) -> Vec<(String, usize)> {
    let view = code(text);
    let top = DECLARATION
        .captures(&view)
        .map_or(0, |first| first[1].len());
    let modules: Vec<(usize, &str)> = MODULE
        .captures_iter(&view)
        .filter_map(|module| Some((module.get(0)?.start(), module.get(1)?.as_str())))
        .collect();
    let mut found = Vec::new();
    for value in VALUE.captures_iter(&view) {
        if value[1].len() != top {
            continue;
        }
        let whole = value.get(0).expect("group 0 is the match");
        let holder = modules.partition_point(|(at, _)| *at < whole.start());
        let module = holder.checked_sub(1).map_or("", |at| modules[at].1);
        let rest = &view[whole.end()..];
        let body = &rest[..end(rest, top)];
        let name = format!("{module}::{}", &value[2]);
        found.push((name, conjuncts(body, "true", joined)));
    }
    found
}

/// `end` is where the declaration whose body `rest` starts with ends: at the next line that starts at
/// `indent` or ahead of it with another character than a closing bracket, and ahead of the bracket that
/// closes the module.
fn end(rest: &str, indent: usize) -> usize {
    let rest = &rest[..own(rest)];
    let mut at = rest.find('\n').map_or(rest.len(), |line| line + 1);
    for line in rest[at..].split_inclusive('\n') {
        let text = line.trim_start();
        if !text.is_empty()
            && line.len() - text.len() <= indent
            && !text.starts_with([')', ']', '}'])
        {
            return at;
        }
        at += line.len();
    }
    rest.len()
}

/// `own` is where the first bracket stands that closes none of `text`'s own, and the end where there is none.
fn own(text: &str) -> usize {
    let mut depth = 0_usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return at,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
    }
    text.len()
}

/// `joined` counts the conjuncts of a Quint expression: one, and one for each `and` between two of them and
/// for each further member of an `and { .. }` block.
fn joined(body: &str) -> usize {
    let mut count = 1;
    for and in AND.find_iter(body) {
        if and.as_str().ends_with('{') {
            count += members(&body[and.end()..]).saturating_sub(1);
        } else {
            count += 1;
        }
    }
    count
}

fn members(block: &str) -> usize {
    let (mut depth, mut count, mut held) = (0_usize, 0, false);
    for c in block.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            '}' if depth == 0 => break,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                count += usize::from(held);
                held = false;
                continue;
            }
            _ => {}
        }
        held |= !c.is_whitespace();
    }
    count + usize::from(held)
}
