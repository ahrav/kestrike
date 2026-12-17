//! The rule scan derives each scanned file's module label.
//!
//! A file loaded through an explicit path uses its containing directory
//! as the base for child module lookup.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use super::Place;

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;

#[derive(Clone)]
pub(super) struct Part {
    pub(super) name: String,
    pub(super) path: Option<String>,
}

/// One `mod` item of a scanned file. `active` is false where the item's
/// configuration, or that of an enclosing module or of the file, is known
/// false, so the declaration is a route the build never takes.
pub(super) struct Declaration {
    pub(super) inline: Vec<Part>,
    pub(super) external: Part,
    pub(super) is_inline: bool,
    pub(super) active: bool,
    /// Whether the item, an enclosing inline module or the file stands
    /// under a `cfg` list that holds the word `test`.
    pub(super) test_gated: bool,
    /// The segments this declaration adds to its file's module label: the
    /// identity of each enclosing inline module, then the declared name, or
    /// the module's identity for an inline declaration.
    pub(super) label: String,
    pub(super) place: Place,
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

fn fallback(path: &str) -> String {
    if root(path) {
        return String::new();
    }
    let stem = path
        .strip_suffix("/mod.rs")
        .or_else(|| path.strip_suffix(".rs"));
    format!("{}/", stem.unwrap_or(path))
}

pub(super) fn joined(dir: &Path, path: &str) -> Option<PathBuf> {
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
    name: String,
    site: Place,
    path: Option<&'a str>,
    errors: &mut Vec<String>,
) {
    if let Some(previous) = bodies.insert((source, name.clone()), path)
        && (path.is_none() || previous != path)
    {
        errors.push(format!(
            "{source}:{site}: module {name} has multiple source bodies"
        ));
    }
}

/// The module label of each scanned file, and the files whose every route
/// passes a known-false `mod` declaration.
pub(super) struct Map {
    pub(super) labels: BTreeMap<String, String>,
    pub(super) inactive: BTreeSet<String>,
    /// The file each file's chain of owners ends at.
    pub(super) roots: BTreeMap<String, String>,
}

/// Each scanned file a known-false external declaration can name, read
/// with its source's final lookup mode.
fn inactive_target<'a>(
    files: &BTreeMap<&'a str, &[Declaration]>,
    source: &str,
    declaration: &Declaration,
    mode: Modes,
) -> Vec<&'a str> {
    let Some(mut paths) = candidates(source, declaration, mode.explicit) else {
        return Vec::new();
    };
    if mode.explicit && mode.plain {
        paths.extend(candidates(source, declaration, false).unwrap_or_default());
    }
    let mut targets: Vec<_> = paths
        .iter()
        .filter_map(|path| files.get_key_value(path.to_str()?).map(|(&path, _)| path))
        .collect();
    targets.sort_unstable();
    targets.dedup();
    targets
}

/// The routes of a module map: `dead` holds the files whose every route
/// passes a known-false declaration, which contribute no owner, body or
/// path diagnostic; `possible` holds, by source, the module names a macro
/// of that source can declare; `item_macros` holds each source's
/// `File::item_macros`.
pub(super) struct Routes<'a, 'b> {
    pub(super) omitted: &'b BTreeSet<&'a str>,
    pub(super) included: &'b BTreeSet<&'a str>,
    pub(super) dead: &'b BTreeSet<&'a str>,
    pub(super) possible: &'b BTreeMap<&'a str, &'a BTreeSet<String>>,
    pub(super) item_macros: &'b BTreeMap<&'a str, &'a BTreeMap<String, String>>,
}

pub(super) fn map<'a>(
    files: impl Iterator<Item = (&'a str, &'a [Declaration])>,
    routes: &Routes<'a, '_>,
    failures: &mut Vec<String>,
) -> Map {
    let Routes {
        omitted,
        included,
        dead,
        possible,
        item_macros,
    } = *routes;
    let files: BTreeMap<_, _> = files.collect();
    let mut owners: BTreeMap<&str, Modes> = BTreeMap::new();
    let mut edges = BTreeMap::new();
    for round in 0..=files.len() {
        let mut errors = Vec::new();
        let mut next: BTreeMap<_, Edge<'_>> = BTreeMap::new();
        let mut bodies = BTreeMap::new();
        for (&source, declarations) in files.iter().filter(|(source, _)| !dead.contains(*source)) {
            for declaration in declarations.iter().filter(|declaration| declaration.active) {
                let site = declaration.place;
                let name = declaration.label.clone();
                if declaration.is_inline {
                    record_body(&mut bodies, source, name, site, None, &mut errors);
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
                    // A test-gated declaration's path can name a file the
                    // corpus filter omits.
                    if declaration.external.path.is_some()
                        && !(declaration.test_gated
                            && paths.iter().any(|path| {
                                path.to_str().is_some_and(|path| omitted.contains(path))
                            }))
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
                record_body(
                    &mut bodies,
                    source,
                    name.clone(),
                    site,
                    Some(target),
                    &mut errors,
                );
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
    // A file that an active declaration owns takes its owner's route. A
    // file that no active declaration owns is a root of its own, as the
    // crate's `include!` root is, unless a known-false declaration names it
    // and no `include!` does.
    // A dead file's own declarations are routes the build never takes
    // either, read with the lookup mode its dead route implies. A name a
    // macro of the source can declare is a possible live route.
    let mut inactive_modes: BTreeMap<&str, Modes> = BTreeMap::new();
    let mut work: Vec<(&str, Modes, bool)> = files
        .keys()
        .map(|&source| {
            let mode = owners.get(source).copied().unwrap_or_default();
            (source, mode, dead.contains(source))
        })
        .collect();
    while let Some((source, mode, dead_source)) = work.pop() {
        for declaration in files[source]
            .iter()
            .filter(|declaration| !declaration.is_inline && (dead_source || !declaration.active))
        {
            // A dead source holds no live macro, and a pathless macro route
            // names no `#[path]` target.
            let pathless = !dead_source && declaration.external.path.is_none();
            let reachable = pathless
                && possible
                    .get(source)
                    .is_some_and(|labels| labels.contains(&declaration.label));
            // An item macro of the declaration's module, or of a module
            // that encloses it, can expand to a pathless declaration of the
            // same file.
            let module = format!("{}/", declaration.external.name);
            let item_macro = declaration
                .label
                .strip_suffix(&module)
                .filter(|_| pathless)
                .and_then(|inline| {
                    item_macros
                        .get(source)?
                        .iter()
                        .find(|(holder, _)| inline.starts_with(holder.as_str()))
                });
            for target in inactive_target(&files, source, declaration, mode) {
                if edges.contains_key(target) || included.contains(target) || reachable {
                    continue;
                }
                if let Some((_, name)) = item_macro {
                    failures.push(format!(
                        "{source}:{}: opaque {name} can hide a module declaration",
                        declaration.place
                    ));
                    continue;
                }
                let has_path = declaration.external.path.is_some();
                let entry = inactive_modes.entry(target).or_default();
                let before = *entry;
                entry.explicit |= has_path;
                entry.plain |= !has_path;
                if *entry != before {
                    work.push((target, *entry, true));
                }
            }
        }
    }
    let routed_inactive: BTreeSet<&str> = inactive_modes.keys().copied().collect();
    let mut labels = BTreeMap::new();
    let mut inactive = BTreeSet::new();
    let mut roots = BTreeMap::new();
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
        if routed_inactive.contains(current) {
            inactive.insert(path.to_owned());
        }
        let mut name = fallback(current);
        for part in names.into_iter().rev() {
            name.push_str(part);
        }
        labels.insert(path.to_owned(), name);
        roots.insert(path.to_owned(), current.to_owned());
    }
    Map {
        labels,
        inactive,
        roots,
    }
}
