//! The rule scan derives each scanned file's module label.
//!
//! A file loaded through an explicit path uses its containing directory
//! as the base for child module lookup.
//!
//! A file's key is its path from the source root. A module's path that
//! leaves the root keeps each `..` it cannot apply ([`reached`]), so the
//! key of a file outside the root is one or more `..` and then names, and
//! no `..` cancels another. A path can still name one file by more than
//! one such key; the corpus reader reads a file under the key with the
//! fewest `..`. An `include!` keeps its join ([`joined`]), which takes a
//! `..` off the directory it starts from and refuses one only where that
//! directory is the root.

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
    /// `test_gated` is true when attributes on the item, an enclosing
    /// inline module or the file exclude the item from every build with
    /// `test` set to false.
    pub(super) test_gated: bool,
    /// Whether the item stands under a `cfg` predicate the scan cannot
    /// decide, so the module stands in some builds alone.
    pub(super) conditional: bool,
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

/// Cargo's target discovery reads `lib.rs`, `main.rs`, `bin/NAME.rs` and
/// `bin/NAME/main.rs` as crate roots.
fn target_root(path: &str) -> bool {
    matches!(path, "lib.rs" | "main.rs")
        || path.strip_prefix("bin/").is_some_and(|rest| {
            let name = rest
                .strip_suffix("/main.rs")
                .or_else(|| rest.strip_suffix(".rs"));
            name.is_some_and(|name| !name.contains('/'))
        })
}

/// A file that `target_root` reads as a crate root loads its child modules
/// from its own directory, as a file loaded through an explicit path does,
/// alongside any lookup modes that `owners` supplies for `source`.
fn lookup_mode(owners: &BTreeMap<&str, Modes>, source: &str) -> Modes {
    let mut mode = owners.get(source).copied().unwrap_or_default();
    mode.explicit |= target_root(source);
    mode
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

/// The key that a module's `path` names from `dir`, itself a key. A `..`
/// removes the last component where that is a name and is kept where the
/// result is empty or ends in `..`, so no `..` cancels another; a `.` adds
/// nothing. `None` for an absolute path or a prefix.
fn reached(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut result = dir.to_path_buf();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                let named = matches!(result.components().next_back(), Some(Component::Normal(_)));
                if !(named && result.pop()) {
                    result.push("..");
                }
            }
            _ => return None,
        }
    }
    Some(result)
}

/// `child_dir` returns the directory from which the inline module chain
/// `inline` of `source` loads its out-of-line children.
fn child_dir(source: &str, inline: &[Part], loaded_by_path: bool) -> Option<PathBuf> {
    let top_path = inline.first().is_some_and(|part| part.path.is_some());
    let mut dir = if loaded_by_path || root(source) || source.ends_with("/mod.rs") || top_path {
        parent(source).to_path_buf()
    } else {
        Path::new(source).with_extension("")
    };
    for part in inline {
        dir = reached(&dir, part.path.as_deref().unwrap_or(&part.name))?;
    }
    Some(dir)
}

/// `child_dirs` returns the `child_dir` of `inline` for each lookup mode
/// of `source`.
fn child_dirs(source: &str, inline: &[Part], mode: Modes) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = child_dir(source, inline, mode.explicit)
        .into_iter()
        .collect();
    if mode.explicit && mode.plain {
        dirs.extend(child_dir(source, inline, false));
    }
    dirs
}

/// Whether the inline module `declaration` of `source` loads its
/// out-of-line children from a directory outside the source root under the
/// lookup mode `loaded_by_path`. A `path` for which the module map gives no
/// directory, an absolute one, counts as outside the root.
pub(super) fn children_outside(
    source: &str,
    declaration: &Declaration,
    loaded_by_path: bool,
) -> bool {
    let mut parts = declaration.inline.clone();
    parts.push(declaration.external.clone());
    child_dir(source, &parts, loaded_by_path).is_none_or(|dir| dir.starts_with(".."))
}

/// `inline_parts` uses the active inline declaration matching `label`;
/// otherwise it returns one pathless `Part` per slash-separated name in
/// `label`.
fn inline_parts(declarations: &[Declaration], label: &str) -> Vec<Part> {
    let found = declarations
        .iter()
        .find(|found| found.is_inline && found.active && found.label == label);
    if let Some(found) = found {
        let mut parts = found.inline.clone();
        parts.push(found.external.clone());
        return parts;
    }
    label
        .split_terminator('/')
        .map(|name| Part {
            name: name.to_owned(),
            path: None,
        })
        .collect()
}

pub(super) fn candidates(
    source: &str,
    declaration: &Declaration,
    loaded_by_path: bool,
) -> Option<Vec<PathBuf>> {
    let dir = child_dir(source, &declaration.inline, loaded_by_path)?;
    let part = &declaration.external;
    if let Some(path) = &part.path {
        let base = if declaration.inline.is_empty() {
            parent(source)
        } else {
            &dir
        };
        Some(vec![reached(base, path)?])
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
                let mode = lookup_mode(&owners, source);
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
    // A macro of a live file can declare a module by name alone. `named`
    // holds the files that the live files' possible declarations name.
    // `holders` pairs each live item macro with the directories that hold
    // the children of its module.
    let mut named: BTreeSet<&str> = BTreeSet::new();
    let mut holders: Vec<(PathBuf, &str)> = Vec::new();
    for (&source, &declarations) in files.iter().filter(|(source, _)| !dead.contains(*source)) {
        let mode = lookup_mode(&owners, source);
        for label in possible
            .get(source)
            .into_iter()
            .flat_map(|labels| labels.iter())
        {
            let stem = label.strip_suffix('/').unwrap_or(label);
            let (holder, name) = stem.split_at(stem.rfind('/').map_or(0, |at| at + 1));
            for dir in child_dirs(source, &inline_parts(declarations, holder), mode) {
                let paths = [
                    dir.join(format!("{name}.rs")),
                    dir.join(name).join("mod.rs"),
                ];
                named.extend(
                    paths
                        .iter()
                        .filter_map(|path| files.get_key_value(path.to_str()?))
                        .map(|(&path, _)| path),
                );
            }
        }
        for (holder, name) in item_macros
            .get(source)
            .into_iter()
            .flat_map(|macros| macros.iter())
        {
            for dir in child_dirs(source, &inline_parts(declarations, holder), mode) {
                holders.push((dir, name.as_str()));
            }
        }
    }
    // A known-false out-of-line declaration, or an out-of-line declaration
    // in a dead file, supplies its route's lookup mode for targets the scan
    // classifies as inactive.
    let mut inactive_modes: BTreeMap<&str, Modes> = BTreeMap::new();
    let mut work: Vec<(&str, Modes, bool)> = files
        .keys()
        .map(|&source| {
            let mode = lookup_mode(&owners, source);
            (source, mode, dead.contains(source))
        })
        .collect();
    while let Some((source, mode, dead_source)) = work.pop() {
        for declaration in files[source]
            .iter()
            .filter(|declaration| !declaration.is_inline && (dead_source || !declaration.active))
        {
            for target in inactive_target(&files, source, declaration, mode) {
                // A file stays in the scan when an active declaration owns
                // it, an `include!` names it, `target_root` recognizes its
                // path as a possible crate root, or a macro can declare it.
                if edges.contains_key(target)
                    || included.contains(target)
                    || target_root(target)
                    || named.contains(target)
                {
                    continue;
                }
                // An item macro can expand to `mod name;`, which resolves
                // the module file under the enclosing module's child
                // directory.
                let holder = holders
                    .iter()
                    .find(|(dir, _)| Path::new(target).starts_with(dir));
                if let Some((_, name)) = holder {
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
