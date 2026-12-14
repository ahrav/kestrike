//! The rule scan derives each scanned file's module label.
//!
//! Module identity pairs a crate root with its scoped module path.
//! A file loaded through an explicit path uses its containing directory
//! as the base for child module lookup.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use super::{Place, ScopeId};

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;

#[derive(Clone)]
pub(super) struct Part {
    pub(super) name: String,
    pub(super) path: Option<String>,
    pub(super) scope: Option<ScopeId>,
}

impl Part {
    pub(super) fn scoped_name(&self) -> String {
        match self.scope {
            Some(scope) => format!("{}@{}", self.name, scope.0),
            None => self.name.clone(),
        }
    }
}

pub(super) struct Declaration {
    pub(super) inline: Vec<Part>,
    pub(super) external: Part,
    pub(super) is_inline: bool,
    pub(super) quoted: bool,
    pub(super) place: Place,
}

impl Declaration {
    pub(super) fn name(&self) -> String {
        let mut name = String::new();
        for part in self.inline.iter().chain([&self.external]) {
            name.push_str(&part.name);
            name.push('/');
        }
        name
    }

    pub(super) fn scoped_name(&self) -> String {
        self.inline
            .iter()
            .chain([&self.external])
            .map(|part| format!("{}/", part.scoped_name()))
            .collect()
    }
}

pub(super) struct Location {
    pub(super) root: String,
    pub(super) path: String,
}

#[derive(Copy, Clone, Default, PartialEq, Eq)]
struct Modes {
    explicit: bool,
    plain: bool,
}

struct Edge<'a> {
    parent: &'a str,
    name: String,
    modes: Modes,
}

fn parent(path: &str) -> &Path {
    Path::new(path).parent().unwrap_or_else(|| Path::new(""))
}

fn root(path: &str) -> bool {
    matches!(path, "lib.rs" | "main.rs" | "mod.rs")
}

pub(super) fn display_path(path: &str) -> String {
    path.split_terminator('/')
        .map(|part| format!("{}/", part.split('@').next().unwrap_or(part)))
        .collect()
}

pub(super) fn fallback(path: &str) -> String {
    if root(path) {
        return String::new();
    }
    let stem = path
        .strip_suffix("/mod.rs")
        .or_else(|| path.strip_suffix(".rs"));
    format!("{}/", stem.unwrap_or(path))
}

fn joined(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut result = dir.to_path_buf();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::CurDir => {}
            Component::ParentDir if result.pop() => {}
            _ => return None,
        }
    }
    Some(result)
}

fn candidates(
    source: &str,
    declaration: &Declaration,
    loaded_by_path: bool,
) -> Option<Vec<PathBuf>> {
    let containing = parent(source);
    let top_path = declaration
        .inline
        .first()
        .is_some_and(|part| part.path.is_some());
    let mut dir = if loaded_by_path || root(source) || source.ends_with("/mod.rs") || top_path {
        containing.to_path_buf()
    } else {
        Path::new(source).with_extension("")
    };
    for part in &declaration.inline {
        dir = joined(&dir, part.path.as_deref().unwrap_or(&part.name))?;
    }
    let part = &declaration.external;
    if let Some(path) = &part.path {
        let base = if declaration.inline.is_empty() {
            containing
        } else {
            &dir
        };
        Some(vec![joined(base, path)?])
    } else {
        Some(vec![
            dir.join(format!("{}.rs", part.name)),
            dir.join(&part.name).join("mod.rs"),
        ])
    }
}

fn record_body<'a>(
    bodies: &mut BTreeMap<(&'a str, String), Option<&'a str>>,
    source: &'a str,
    declaration: &Declaration,
    path: Option<&'a str>,
    errors: &mut Vec<String>,
) {
    if let Some(previous) = bodies.insert((source, declaration.scoped_name()), path)
        && (path.is_none() || previous != path)
    {
        let site = declaration.place;
        let name = declaration.name();
        errors.push(format!(
            "{source}:{site}: module {name} has multiple source bodies"
        ));
    }
}

pub(super) fn map<'a>(
    files: impl Iterator<Item = (&'a str, &'a [Declaration])>,
    omitted: &BTreeSet<&str>,
    failures: &mut Vec<String>,
) -> BTreeMap<String, Location> {
    let files: BTreeMap<_, _> = files.collect();
    let mut owners: BTreeMap<&str, Modes> = BTreeMap::new();
    let mut edges = BTreeMap::new();
    for round in 0..=files.len() {
        let mut errors = Vec::new();
        let mut next: BTreeMap<_, Edge<'_>> = BTreeMap::new();
        let mut bodies = BTreeMap::new();
        for (&source, declarations) in &files {
            for declaration in *declarations {
                let site = declaration.place;
                if declaration.is_inline {
                    record_body(&mut bodies, source, declaration, None, &mut errors);
                    continue;
                }
                let mode = owners.get(source).copied().unwrap_or_default();
                let Some(mut paths) = candidates(source, declaration, mode.explicit) else {
                    errors.push(format!(
                        "{source}:{site}: module path leaves the source root"
                    ));
                    continue;
                };
                if mode.explicit && mode.plain {
                    let Some(plain) = candidates(source, declaration, false) else {
                        errors.push(format!(
                            "{source}:{site}: module path leaves the source root"
                        ));
                        continue;
                    };
                    paths.extend(plain);
                    paths.sort();
                    paths.dedup();
                }
                let mut targets = paths
                    .iter()
                    .filter_map(|path| files.get_key_value(path.to_str()?));
                let Some((&target, _)) = targets.next() else {
                    if declaration.external.path.is_some()
                        && !paths
                            .iter()
                            .any(|path| path.to_str().is_some_and(|path| omitted.contains(path)))
                    {
                        errors.push(format!(
                            "{source}:{site}: module path {} has no scanned source",
                            paths[0].display()
                        ));
                    }
                    continue;
                };
                if targets.next().is_some() {
                    errors.push(format!("{source}:{site}: ambiguous module file"));
                    continue;
                }
                record_body(&mut bodies, source, declaration, Some(target), &mut errors);
                let name = declaration.scoped_name();
                let has_path = declaration.external.path.is_some();
                let mut modes = Modes {
                    explicit: has_path,
                    plain: !has_path,
                };
                if let Some(previous) = next.get(&target) {
                    if previous.parent != source || previous.name != name {
                        errors.push(format!(
                            "{source}:{site}: {target}: conflicting module owners"
                        ));
                        continue;
                    }
                    modes.explicit |= previous.modes.explicit;
                    modes.plain |= previous.modes.plain;
                }
                next.insert(
                    target,
                    Edge {
                        parent: source,
                        name,
                        modes,
                    },
                );
            }
        }
        let updated = next
            .iter()
            .map(|(&target, edge)| (target, edge.modes))
            .collect();
        edges = next;
        if updated == owners {
            failures.extend(errors);
            break;
        }
        owners = updated;
        if round == files.len() {
            failures.push("module path ownership did not stabilize".into());
        }
    }
    let mut out = BTreeMap::new();
    for &path in files.keys() {
        let mut names = Vec::new();
        let mut seen = BTreeSet::new();
        let mut current = path;
        while let Some(edge) = edges.get(current) {
            if !seen.insert(current) {
                failures.push(format!("{path}: cycle in module declarations"));
                break;
            }
            names.push(edge.name.as_str());
            current = edge.parent;
        }
        out.insert(
            path.to_owned(),
            Location {
                root: current.to_owned(),
                path: names.into_iter().rev().collect(),
            },
        );
    }
    out
}
