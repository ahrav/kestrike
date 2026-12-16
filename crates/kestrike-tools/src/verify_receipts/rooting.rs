//! [`rooting`] resolves a required target's source root from the crate manifest.

use std::path::Path;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::fault::Fault;
use super::shared::spelled;
use super::witnesses::{component, source_text};
use crate::ownership;
use crate::research_artifacts::on_stack;
use crate::text::text;

/// Where a crate's manifest roots one required target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Rooting {
    /// The crate's first root, `lib.rs` ahead of `main.rs`: the library target, and a target
    /// whose one table names a file directly in `src`, with `Binary` taking `src/main.rs`.
    First,
    /// The crate's binary root: the target's one table names `src/main.rs`.
    Binary,
    Tests,
    Elsewhere(String),
    /// `Unbuilt` means the named test target at `tests/<target>.rs` falls outside the set the
    /// manifest builds.
    Unbuilt,
    Unread(String),
}

impl Rooting {
    pub(super) fn refusal(&self, krate: &str, target: &str, read: &str) -> Option<String> {
        match self {
            Self::Elsewhere(path) => Some(format!(
                "the manifest of {krate} roots {target} at {path}, and {read} is read from \
                 tests/{target}.rs alone"
            )),
            Self::Unbuilt => Some(format!(
                "the manifest of {krate} builds no test target {target} at tests/{target}.rs"
            )),
            Self::Unread(clause) => Some(format!("the manifest of {krate} {clause}")),
            Self::First | Self::Binary | Self::Tests => None,
        }
    }
}

enum Declaration {
    Inferred,
    At(String, bool),
    Untyped,
}

struct Declared {
    automatic: bool,
    tables: Vec<Declaration>,
}

fn member<'a, 'i>(table: &'a DeTable<'i>, key: &str) -> Option<&'a DeValue<'i>> {
    table.get(key).map(Spanned::get_ref)
}

fn declared(text: &str, target: &str) -> Result<Declared, String> {
    let document = DeTable::parse(text).map_err(|error| error.message().to_owned())?;
    let tables = document.get_ref();
    let Some(DeValue::Table(package)) = member(tables, "package") else {
        return Err("the manifest holds no [package] table".to_owned());
    };
    let automatic = match member(package, "autotests") {
        None => true,
        Some(DeValue::Boolean(on)) => *on,
        Some(_) => return Err("package.autotests is no boolean".to_owned()),
    };
    let mut found = Vec::new();
    for kind in ["test", "bin"] {
        let unread = || format!("{kind} is no array of tables");
        let items = match member(tables, kind) {
            None => continue,
            Some(DeValue::Array(items)) => items,
            Some(_) => return Err(unread()),
        };
        for item in items {
            let DeValue::Table(table) = item.get_ref() else {
                return Err(unread());
            };
            let Some(DeValue::String(name)) = member(table, "name") else {
                return Err(format!("a [[{kind}]] table holds no name that is a string"));
            };
            if name.as_ref() != target {
                continue;
            }
            match member(table, "path") {
                None if kind == "test" => found.push(Declaration::Inferred),
                None => {}
                Some(DeValue::String(path)) => {
                    found.push(Declaration::At(path.to_string(), kind == "test"));
                }
                Some(_) => found.push(Declaration::Untyped),
            }
        }
    }
    Ok(Declared {
        automatic,
        tables: found,
    })
}

fn components(path: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = path.split('/').collect();
    let file = parts.last().is_some_and(|last| !matches!(*last, "" | "."));
    if path.starts_with('/') || parts.contains(&"..") || !file {
        return None;
    }
    let named = parts.into_iter().filter(|part| !matches!(*part, "" | "."));
    Some(named.collect())
}

fn rooted_at(path: &str, test: bool, target: &str) -> Rooting {
    let flat = format!("{target}.rs");
    match components(path).as_deref() {
        Some(["tests", file]) if test && *file == flat => Rooting::Tests,
        Some(["src", "main.rs"]) => Rooting::Binary,
        Some(["src", file]) if file.ends_with(".rs") => Rooting::First,
        _ => Rooting::Elsewhere(path.to_owned()),
    }
}

pub(super) fn rooting(top: &Path, krate: &str, target: &str) -> Result<Rooting, Fault> {
    let target = component(target, "target")?;
    if target == component(krate, "crate")?.replace('-', "_") {
        return Ok(Rooting::First);
    }
    let package = top.join("crates").join(krate);
    let manifest = package.join("Cargo.toml");
    let text = source_text(&manifest)?;
    let declared = on_stack(|| declared(&text, target))
        .map_err(|error| {
            let words = format!("the manifest's reader thread does not start: {error}");
            Fault::new("RuntimeError", words)
        })?
        .map_err(|words| Fault::new("ValueError", text!(spelled(&manifest), ": ", words)))?;
    let inferred = || -> Result<Rooting, Fault> {
        let tests = package.join("tests");
        let flat = ownership::is_file(&tests.join(format!("{target}.rs")))?;
        let nested = ownership::is_file(&tests.join(target).join("main.rs"))?;
        Ok(match (flat, nested) {
            (true, false) => Rooting::Tests,
            (false, true) => Rooting::Elsewhere(format!("tests/{target}/main.rs")),
            (true, true) => Rooting::Unread(format!(
                "leaves {target} to tests/{target}.rs and tests/{target}/main.rs, which both stand"
            )),
            (false, false) => Rooting::Unbuilt,
        })
    };
    Ok(match declared.tables.as_slice() {
        [] if !declared.automatic => Rooting::Unbuilt,
        [] | [Declaration::Inferred] => inferred()?,
        [Declaration::At(path, test)] => rooted_at(path, *test, target),
        [Declaration::Untyped] => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
        _ => Rooting::Unread(format!("declares the target {target} more than once")),
    })
}

#[cfg(test)]
#[path = "rooting_tests.rs"]
mod tests;
