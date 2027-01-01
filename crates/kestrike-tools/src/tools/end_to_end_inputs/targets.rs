//! Cargo's own list of the cache crate's binary targets, as `cargo metadata` prints it: the one
//! table's root and every other binary root. The list is Cargo's reading of the manifest and of
//! the directories it infers targets from, so a target that no table spells stands in it.

use std::path::Path;

use super::{BINARY, PACKAGE, ROOT, SOURCES};
use crate::json::{self, Object, Value};

/// The name and the root of each binary target that `package` lists.
///
/// # Errors
///
/// A target that is no object or holds no name or no root as a string, by its place.
fn binaries(package: &Object) -> Result<Vec<(&str, &str)>, String> {
    let Some(Value::Array(targets)) = package.get("targets") else {
        return Err(format!("the package {PACKAGE} lists no targets"));
    };
    let mut found = Vec::new();
    for (at, target) in targets.iter().enumerate() {
        let unread = || format!("target {at} of the package {PACKAGE} has no name, kinds and root");
        let Value::Object(target) = target else {
            return Err(unread());
        };
        let text = |member: &str| match target.get(member) {
            Some(Value::String(text)) => text.to_str(),
            _ => None,
        };
        let Some(Value::Array(kinds)) = target.get("kind") else {
            return Err(unread());
        };
        let (Some(name), Some(root)) = (text("name"), text("src_path")) else {
            return Err(unread());
        };
        let binary = |kind: &Value| matches!(kind, Value::String(kind) if *kind == "bin");
        if kinds.iter().any(binary) {
            found.push((name, root));
        }
    }
    Ok(found)
}

/// The refusals of the binary targets that `metadata` lists for the cache crate of the checkout
/// at `top`, where `metadata` is what `cargo metadata --no-deps --format-version 1` printed
/// there and `top` is the checkout's top as Cargo spells it. One line stands for the table's
/// root where it is another path than [`ROOT`], and one for each other binary target whose root
/// is the table's root or stands outside [`SOURCES`]; a root whose path holds `..` stands
/// outside. No line means that the one binary rooted outside the library's sources is the
/// table's, at its place.
///
/// # Errors
///
/// A sentence for a text that is no JSON of Cargo's form, for a list with another count than
/// one of packages named [`PACKAGE`], and for a package that lists another count than one of
/// binary targets named [`BINARY`].
pub(super) fn refusals(metadata: &str, top: &Path) -> Result<Vec<String>, String> {
    let unread = |reason: &str| format!("Cargo's list of targets is not read: {reason}");
    let listed = json::parse(metadata).map_err(|error| unread(&error.to_string()))?;
    let Value::Object(listed) = listed else {
        return Err(unread("the list is no object"));
    };
    let Some(Value::Array(packages)) = listed.get("packages") else {
        return Err(unread("the list holds no packages"));
    };
    let named = |package: &&Value| match package {
        Value::Object(package) => {
            matches!(package.get("name"), Some(Value::String(name)) if *name == PACKAGE)
        }
        _ => false,
    };
    let absent = || format!("Cargo lists no binary target {BINARY} of the package {PACKAGE}");
    let mut packages = packages.iter().filter(named);
    let (Some(Value::Object(package)), None) = (packages.next(), packages.next()) else {
        return Err(absent());
    };
    let binaries = binaries(package).map_err(|reason| unread(&reason))?;
    let mut tabled = binaries.iter().filter(|(name, _)| *name == BINARY);
    let (Some((_, root)), None) = (tabled.next(), tabled.next()) else {
        return Err(absent());
    };
    // A root as the lines show it: from the top where it stands below the top, and as Cargo
    // spells it elsewhere.
    let shown = |root: &str| {
        let below = Path::new(root).strip_prefix(top).ok();
        below.map_or_else(|| root.to_owned(), |below| below.display().to_string())
    };
    let mut lines = Vec::new();
    if shown(root) != ROOT {
        lines.push(format!(
            "refused: the binary target {BINARY} has its root at {}, not at {ROOT}",
            shown(root)
        ));
    }
    let sources = top.join(SOURCES);
    for (name, other) in binaries.iter().filter(|(name, _)| *name != BINARY) {
        let path = Path::new(other);
        let climbs = path
            .components()
            .any(|part| part == std::path::Component::ParentDir);
        if other == root {
            lines.push(format!(
                "refused: a second binary, {name}, has its root at {}",
                shown(other)
            ));
        } else if climbs || !path.starts_with(&sources) {
            lines.push(format!(
                "refused: a second binary root outside {SOURCES}: {name} at {}",
                shown(other)
            ));
        }
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "targets_tests.rs"]
mod tests;
