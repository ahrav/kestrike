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
    Source(String),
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
            Self::First | Self::Binary | Self::Source(_) | Self::Tests => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn cited_refusal(&self, krate: &str, target: &str) -> Option<String> {
        match self {
            Self::Source(path) => Some(format!(
                "the manifest of {krate} roots {target} at {path}, and a cited test is read from \
                 src/lib.rs or src/main.rs alone"
            )),
            _ => self.refusal(krate, target, "a cited test"),
        }
    }
}

enum Written {
    Absent,
    Text(String),
    Untyped,
}

enum Table {
    Inferred,
    At(String, bool),
    Untyped,
}

struct Library {
    name: Option<String>,
    path: Written,
}

struct Declared {
    package: Option<String>,
    automatic: bool,
    library: Library,
    tables: Vec<Table>,
}

fn member<'a, 'i>(table: &'a DeTable<'i>, key: &str) -> Option<&'a DeValue<'i>> {
    table.get(key).map(Spanned::get_ref)
}

fn string(table: &DeTable<'_>, key: &str, what: &str) -> Result<Option<String>, String> {
    match member(table, key) {
        None => Ok(None),
        Some(DeValue::String(value)) => Ok(Some(value.to_string())),
        Some(_) => Err(format!("{what} is no string")),
    }
}

fn written(table: &DeTable<'_>) -> Written {
    match member(table, "path") {
        None => Written::Absent,
        Some(DeValue::String(path)) => Written::Text(path.to_string()),
        Some(_) => Written::Untyped,
    }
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
    let library = match member(tables, "lib") {
        None => Library {
            name: None,
            path: Written::Absent,
        },
        Some(DeValue::Table(library)) => Library {
            name: string(library, "name", "lib.name")?,
            path: written(library),
        },
        Some(_) => return Err("lib is no table".to_owned()),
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
            match (written(table), kind == "test") {
                (Written::Absent, true) => found.push(Table::Inferred),
                (Written::Absent, false) => {}
                (Written::Text(path), test) => found.push(Table::At(path, test)),
                (Written::Untyped, _) => found.push(Table::Untyped),
            }
        }
    }
    Ok(Declared {
        package: string(package, "name", "package.name")?,
        automatic,
        library,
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
        Some(["src", "lib.rs"]) => Rooting::First,
        Some(["src", "main.rs"]) => Rooting::Binary,
        Some(["src", file]) if file.ends_with(".rs") => Rooting::Source(path.to_owned()),
        _ => Rooting::Elsewhere(path.to_owned()),
    }
}

pub(super) fn names_library(krate: &str, target: &str) -> bool {
    target == krate.replace('-', "_")
}

fn library(declared: &Declared, target: &str) -> Rooting {
    let package = declared.package.as_ref();
    if let Some(name) = package.filter(|name| name.replace('-', "_") != target) {
        return Rooting::Unread(format!("names its package {name}"));
    }
    let named = declared.library.name.as_ref();
    if let Some(name) = named.filter(|name| *name != target) {
        return Rooting::Unread(format!("names its library {name}"));
    }
    if !declared.tables.is_empty() {
        return Rooting::Unread(format!("declares the target {target} more than once"));
    }
    match &declared.library.path {
        Written::Absent => Rooting::First,
        Written::Text(path) if components(path).as_deref() == Some(&["src", "lib.rs"]) => {
            Rooting::First
        }
        Written::Text(path) => Rooting::Unread(format!("roots its library at {path}")),
        Written::Untyped => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
    }
}

pub(super) fn rooting(top: &Path, krate: &str, target: &str) -> Result<Rooting, Fault> {
    let target = component(target, "target")?;
    let package = top.join("crates").join(component(krate, "crate")?);
    let manifest = package.join("Cargo.toml");
    let text = source_text(&manifest)?;
    let declared = on_stack(|| declared(&text, target))
        .map_err(|error| {
            let words = format!("the manifest's reader thread does not start: {error}");
            Fault::new("RuntimeError", words)
        })?
        .map_err(|words| Fault::new("ValueError", text!(spelled(&manifest), ": ", words)))?;
    if names_library(krate, target) {
        return Ok(library(&declared, target));
    }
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
        [] | [Table::Inferred] => inferred()?,
        [Table::At(path, test)] => rooted_at(path, *test, target),
        [Table::Untyped] => Rooting::Unread(format!(
            "gives the target {target} a path that is no string"
        )),
        [_, _, ..] => Rooting::Unread(format!("declares the target {target} more than once")),
    })
}

#[cfg(test)]
#[path = "rooting_tests.rs"]
mod tests;
