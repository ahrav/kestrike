//! The module checks whether a producer or a campaign anchor resolves to a declaration of a Rust or a
//! Python file inside the checkout, and whether a ticket or a hand-off source matches the format
//! required for its source kind.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use super::declarations::python_declarations;
use super::gates::parent_gates;
use super::lister::rust_declarations;
use super::patterns::{DECLARATION, TICKET, VARIANT};
use super::records::repository_path;
use super::repository::{Sources, test_code};
use super::values::{text, texts};
use super::vocabulary::{HANDOFF, LABELS, SOURCES};
use crate::hit_gate::{Form, Kind, Refusal, read_file};
use crate::json::{Object, Value};
use crate::text::{Text, text};

/// `resolve` checks the `path` and `symbol` strings in `source`. It returns `Ok(Some(problem))` for
/// an invalid anchor or `Ok(None)` where the path resolves to a Rust or a Python file below the root
/// of `sources` that declares the symbol. With `producer` set, `resolve` rejects test files and
/// requires the Rust declaration to belong to the production build; a Rust producer is also test code
/// where `parent_gates` finds every line that declares its module gated out of a build without
/// `test`. A refusal of the read is the problem as its sentence stands, and a refusal of the lister,
/// the Python child or `parent_gates` is the problem behind `source <path>`. When supplied, `content`
/// provides the file bytes, and `target` supplies the resolved path.
///
/// # Errors
///
/// `resolve` returns [`Refusal::fault`] if `source` is not an object. Once the path, the symbol and
/// the suffix pass, it returns a fault where `target` is the root, lies outside it or holds a
/// component other than a name below it. A given `target` is an absolute, resolved path, as
/// `repository_path` returns it, since the root check compares components. `resolve` also propagates
/// faults of the read, the lister, the Python child and `parent_gates`.
pub fn resolve(
    sources: &mut Sources,
    source: &Value,
    producer: bool,
    content: Option<&[u8]>,
    target: Option<&Path>,
) -> Result<Option<Text>, Refusal> {
    let Value::Object(members) = source else {
        return Err(Refusal::fault(Text::from(
            "an anchor to resolve is no object",
        )));
    };
    let (path, symbol) = match (members.get("path"), members.get("symbol")) {
        (Some(Value::String(path)), Some(Value::String(symbol)))
            if !path.is_empty() && !symbol.is_empty() =>
        {
            (path, symbol)
        }
        _ => return Ok(Some(Text::from("names no path and symbol"))),
    };
    let variant = VARIANT.fullmatch(symbol);
    if !(DECLARATION.fullmatch(symbol) || variant) {
        return Ok(Some(text!(
            "symbol ",
            symbol.repr(),
            " is no declaration or enum variant"
        )));
    }
    let target = match target {
        Some(target) => target.to_path_buf(),
        None => match repository_path(sources.root(), path) {
            Ok(target) => target,
            Err(problem) => return Ok(Some(problem)),
        },
    };
    let python = match target.extension().and_then(|suffix| suffix.to_str()) {
        Some("rs") => false,
        Some("py") => true,
        _ => {
            return Ok(Some(text!(
                "source ",
                path,
                " is neither Rust nor Python, the sources this check reads"
            )));
        }
    };
    let below = target
        .strip_prefix(sources.root())
        .ok()
        .filter(|below| {
            below.components().next().is_some()
                && below
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
        })
        .ok_or_else(|| {
            Refusal::fault(text!(
                "the source ",
                Text::from_os(target.as_os_str()).repr(),
                " is not below the root"
            ))
        })?;
    let parts: Vec<Text> = below
        .components()
        .map(|part| Text::from_os(part.as_os_str()))
        .collect();
    let tested = || text!("producer ", path, " is test code");
    if producer && test_code(&parts)? {
        return Ok(Some(tested()));
    }
    let read;
    let bytes = match content {
        Some(content) => content,
        None => {
            let named = text!("source ", path);
            match read_file(&target, Form::Path, &named, Some(sources.blob_limit())) {
                Ok(data) => {
                    read = data;
                    &read
                }
                Err(refusal) if refusal.kind() == Kind::Refused => {
                    return Ok(Some(refusal.sentence().clone()));
                }
                Err(fault) => return Err(fault),
            }
        }
    };
    let content = String::from_utf8_lossy(bytes);
    let wrapped = |refusal: Refusal| match refusal.kind() {
        Kind::Refused if python => Ok(Some(text!("source ", path, " ", refusal.sentence()))),
        Kind::Refused => Ok(Some(text!("source ", path, ": ", refusal.sentence()))),
        _ => Err(refusal),
    };
    let found = if python {
        match python_declarations(sources, &content) {
            Ok(declared) => declared.contains(symbol),
            Err(refusal) => return wrapped(refusal),
        }
    } else {
        let rows = match rust_declarations(sources, &content) {
            Ok(rows) => rows,
            Err(refusal) => return wrapped(refusal),
        };
        let found = rows.iter().any(|row| {
            (*row.kind() == "variant") == variant
                && names(symbol, row.text())
                && (*row.build() == "production" || !producer)
        });
        if producer {
            match parent_gates(sources, &target) {
                Ok(true) => return Ok(Some(tested())),
                Ok(false) => {}
                Err(refusal) => return wrapped(refusal),
            }
        }
        found
    };
    if found {
        Ok(None)
    } else {
        Ok(Some(text!(
            path,
            " declares no ",
            symbol.repr(),
            " outside docstrings and test items"
        )))
    }
}

/// When `scoped(symbol.as_bytes())` returns `None`, `names` requires `name == symbol`. When `scoped`
/// returns `Some(declared)`, `names` requires the bytes after `name`'s `pub ` or `pub(...) ` prefix
/// to equal `declared`.
fn names(symbol: &Text, name: &Text) -> bool {
    match scoped(symbol.as_bytes()) {
        None => name == symbol,
        Some(declared) => unscoped(name.as_bytes(), |_| true) == Some(declared),
    }
}

/// `scoped` returns `Some(suffix)` after `pub ` or `pub(scope) ` when the suffix is LF-free and any
/// scope consists of one or more lowercase ASCII letters. Otherwise it returns `None`.
fn scoped(symbol: &[u8]) -> Option<&[u8]> {
    unscoped(symbol, |scope| {
        !scope.is_empty() && scope.iter().all(u8::is_ascii_lowercase)
    })
    .filter(|declared| !declared.contains(&b'\n'))
}

/// `unscoped` returns the bytes after `pub ` or after `pub(<scope>) `, where the scope ends at the
/// first `)` and passes `allowed`.
fn unscoped(text: &[u8], allowed: impl Fn(&[u8]) -> bool) -> Option<&[u8]> {
    let rest = text.strip_prefix(b"pub")?;
    let rest = match rest.strip_prefix(b"(") {
        Some(inside) => {
            let end = inside.iter().position(|&byte| byte == b')')?;
            if !allowed(&inside[..end]) {
                return None;
            }
            &inside[end + 1..]
        }
        None => rest,
    };
    rest.strip_prefix(b" ")
}

fn keyed(members: &Object, keys: &[&str]) -> bool {
    let held: BTreeSet<&[u8]> = members.iter().map(|(key, _)| key.as_bytes()).collect();
    held == keys.iter().map(|key| key.as_bytes()).collect()
}

/// `source_problem` returns the problem of one field source, or `None`: a producer names a production
/// file and declaration, a campaign its computation and an optional anchor, a ticket its owner and
/// draft text, and a hand-off the completion plan's report unit, labels of [`LABELS`] and draft text.
///
/// # Errors
///
/// `source_problem` propagates errors from [`resolve`] for producers and anchored campaigns.
pub fn source_problem(sources: &mut Sources, source: &Value) -> Result<Option<Text>, Refusal> {
    let problem = |sentence: &str| Ok(Some(Text::from(sentence)));
    let kind = match source {
        Value::Object(members) => match members.get("kind") {
            Some(Value::String(kind)) if SOURCES.iter().any(|known| *kind == *known) => {
                Some((members, kind))
            }
            _ => None,
        },
        _ => None,
    };
    let Some((members, kind)) = kind else {
        return problem("kind is not one of ('producer', 'campaign', 'ticket', 'handoff')");
    };
    if *kind == "producer" {
        if !keyed(members, &["kind", "path", "symbol"]) {
            return problem("a producer names other keys than a path and a symbol");
        }
        return resolve(sources, source, true, None, None);
    }
    if *kind == "campaign" {
        let anchored = keyed(members, &["kind", "computation", "path", "symbol"]);
        let shaped = keyed(members, &["kind", "computation"]) || anchored;
        if !(shaped && members.get("computation").is_some_and(text)) {
            return problem("a campaign source names no computation or more than one anchor");
        }
        return if anchored {
            resolve(sources, source, false, None, None)
        } else {
            Ok(None)
        };
    }
    let owner = match members.get("owner") {
        Some(Value::String(owner))
            if !owner.is_empty() && members.get("draft").is_some_and(text) =>
        {
            owner
        }
        _ => {
            return Ok(Some(text!(
                "a ",
                kind,
                " source names no owner or no draft text"
            )));
        }
    };
    if *kind == "ticket" {
        let shaped = keyed(members, &["kind", "owner", "draft"]) && TICKET.fullmatch(owner);
        return if shaped {
            Ok(None)
        } else {
            problem("a ticket source names other keys or an owner that is not a #number")
        };
    }
    if !keyed(members, &["kind", "owner", "draft", "labels"]) || *owner != HANDOFF {
        return problem(
            "an unowned gap hands off to another owner than completion-plan U5 or without labels",
        );
    }
    if !labelled(members.get("labels")) {
        return problem(
            "labels are not drawn from the closed label table {'state': ('published', 'abandoned'), 'bound': ('entries', 'words')}",
        );
    }
    Ok(None)
}

/// `labelled` accepts nonempty objects whose keys appear in [`LABELS`]. Each value must be a nonempty
/// array of pairwise distinct strings allowed for its key.
fn labelled(labels: Option<&Value>) -> bool {
    let Some(Value::Object(labels)) = labels else {
        return false;
    };
    !labels.is_empty()
        && labels.iter().all(|(name, values)| {
            let Some((_, allowed)) = LABELS.iter().find(|(key, _)| *name == *key) else {
                return false;
            };
            let Value::Array(members) = values else {
                return false;
            };
            texts(values)
                && members.iter().all(|value| {
                    matches!(value, Value::String(value) if allowed.iter().any(|known| *value == *known))
                })
        })
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
