//! Rule attribution across the scanned files.
//!
//! Pruning a declaration can reduce another candidate's name count to one.

use super::super::{FORWARDS, Forward};
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering::Relaxed;

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;

/// The failure of a corpus whose dead module routes did not hold within
/// its rounds.
const UNSETTLED: &str = "dead module routes did not stabilize";

#[derive(Default, Debug)]
pub(in super::super) struct Report {
    pub(in super::super) rules: BTreeSet<String>,
    /// Each helper's module group, name, parameter index and whether it is
    /// a method.
    pub(in super::super) helpers: BTreeSet<(String, String, usize, bool)>,
    /// Each index identifies a [`FORWARDS`] entry used by a scanned site.
    pub(in super::super) forwarded: BTreeSet<usize>,
    pub(in super::super) failures: Vec<String>,
}

pub(in super::super) struct Corpus {
    files: Vec<File>,
    pub(in super::super) modules: BTreeMap<String, String>,
    pruned: Vec<Vec<bool>>,
    module_errors: Vec<String>,
    module_names: BTreeSet<String>,
    /// The crate roots of each file: the file its owners' chain ends at,
    /// and each root whose files `include!` that file. Separate roots share
    /// module labels, so a match across them names no item.
    roots: Vec<BTreeSet<String>>,
    /// The module groups whose constants a macro of an enclosing block can
    /// declare.
    guarded: Vec<String>,
    /// The module groups that stand in some builds alone: each module
    /// declared under an undecided `cfg` or in a file that a conditional
    /// `include!` reads. Every module under such a group stands with it.
    conditional_modules: BTreeSet<String>,
}

impl Corpus {
    pub(in super::super) fn new(input: &[(String, String)], prune: bool) -> Self {
        let scanned = || input.iter().filter(|(path, _)| !sources::excluded(path));
        let mut definitions = index::Definitions::new();
        for (_, text) in scanned() {
            index::definitions(text, &mut definitions);
        }
        loop {
            let mut grew = false;
            let names: Vec<String> = definitions.keys().cloned().collect();
            for name in names {
                let reached: Vec<String> = definitions[&name]
                    .iter()
                    .filter_map(|word| definitions.get(word))
                    .flatten()
                    .cloned()
                    .collect();
                let words = definitions.entry(name).or_default();
                let held = words.len();
                words.extend(reached);
                grew |= words.len() > held;
            }
            if !grew {
                break;
            }
        }
        let definitions = std::sync::Arc::new(definitions);
        let files = scanned()
            .map(|(path, text)| index::parse(path, text, &definitions))
            .collect();
        Self::of(files, input, prune)
    }

    /// The corpus of `files`, the parse of each source of `input` that the
    /// corpus filter keeps, in `input`'s order.
    pub(super) fn of(mut files: Vec<File>, input: &[(String, String)], prune: bool) -> Self {
        let omitted: BTreeSet<&str> = input
            .iter()
            .map(|(path, _)| path.as_str())
            .filter(|path| sources::excluded(path))
            .collect();
        let possible = files
            .iter()
            .map(|file| (file.path.as_str(), &file.possible_modules))
            .collect();
        let item_macros = files
            .iter()
            .map(|file| (file.path.as_str(), &file.item_macros))
            .collect();
        // Rust rejects cyclic `include!` expansion, and a file that its own
        // includes reach would keep itself live in the dead-route pass.
        let graph: BTreeMap<&str, &[String]> = files
            .iter()
            .map(|file| (file.path.as_str(), file.includes.as_slice()))
            .collect();
        let mut cycle_errors = Vec::new();
        for (start, includes) in &graph {
            let mut stack: Vec<&str> = includes.iter().map(String::as_str).collect();
            let mut seen = BTreeSet::new();
            while let Some(next) = stack.pop() {
                if next == *start {
                    cycle_errors.push(format!("{start}: an include! cycle reaches the file"));
                    break;
                }
                if seen.insert(next)
                    && let Some(more) = graph.get(next)
                {
                    stack.extend(more.iter().map(String::as_str));
                }
            }
        }
        // A file that only known-false routes reach contributes no owner,
        // diagnostic or include, so the map is read again without the dead
        // files until the dead set holds.
        let mut dead = BTreeSet::new();
        let mut rounds = 0;
        let (mut modules, inactive, chain_roots, mut module_errors) = loop {
            rounds += 1;
            let mut errors = Vec::new();
            let included = files
                .iter()
                .filter(|file| !dead.contains(file.path.as_str()))
                .flat_map(|file| file.includes.iter().map(String::as_str))
                .collect();
            let routes = modules::Routes {
                omitted: &omitted,
                included: &included,
                dead: &dead,
                possible: &possible,
                item_macros: &item_macros,
            };
            let map = modules::map(
                files
                    .iter()
                    .map(|file| (file.path.as_str(), file.modules.as_slice())),
                &routes,
                &mut errors,
            );
            let next: BTreeSet<&str> = files
                .iter()
                .map(|file| file.path.as_str())
                .filter(|path| map.inactive.contains(*path))
                .collect();
            if next == dead {
                break (map.labels, map.inactive, map.roots, errors);
            }
            if rounds > files.len() {
                errors.push(UNSETTLED.into());
                break (map.labels, map.inactive, map.roots, errors);
            }
            dead = next;
        };
        module_errors.extend(cycle_errors);
        // A lossy path conversion can merge two files under one key.
        let mut keys = BTreeSet::new();
        for (path, _) in input {
            if path.contains(char::REPLACEMENT_CHARACTER) {
                module_errors.push(format!("{path}: source path is not valid UTF-8"));
            }
            if !keys.insert(path.as_str()) {
                module_errors.push(format!("{path}: two sources share the path"));
            }
        }
        module_errors.sort_unstable();
        module_errors.dedup();
        // A file that every route reaches through a known-false `mod`
        // declaration is outside the build, so it holds no rule evidence.
        files.retain(|file| !inactive.contains(&file.path));
        modules.retain(|path, _| !inactive.contains(path));
        // The catalog check needs the target text to detect rules that a
        // live file's literal `include!` introduces.
        for file in &files {
            for path in &file.includes {
                if !modules.contains_key(path) {
                    module_errors.push(format!(
                        "{}: include path {path} has no scanned source",
                        file.path
                    ));
                }
            }
        }
        let included: BTreeSet<&str> = files
            .iter()
            .flat_map(|file| file.includes.iter().map(String::as_str))
            .collect();
        for file in files
            .iter()
            .filter(|file| included.contains(file.path.as_str()))
        {
            if !file.includes.is_empty() {
                module_errors.push(format!("{}: an included file issues an include", file.path));
            }
        }
        let mut placed: BTreeMap<String, BTreeSet<(String, bool, &String, bool)>> = BTreeMap::new();
        for file in &files {
            let Some(group) = modules.get(&file.path) else {
                continue;
            };
            let root = &chain_roots[&file.path];
            for (target, inline) in &file.include_modules {
                placed.entry(target.clone()).or_default().insert((
                    format!("{group}{inline}"),
                    !inline.is_empty(),
                    root,
                    *root == file.path,
                ));
            }
        }
        let mut moved = BTreeSet::new();
        for (target, labels) in placed {
            if !modules.contains_key(&target) {
                continue;
            }
            // An external `mod` declaration loads the file's items into the
            // declared child module, and an `include!` of the same file loads
            // them into the includer's module as well.
            if chain_roots.get(&target) != Some(&target) {
                module_errors.push(format!(
                    "{target}: an included file stands in more than one module"
                ));
                continue;
            }
            let nested = labels.iter().any(|(_, nested, ..)| *nested);
            // Two includers that one crate root reaches build the file under
            // both of their labels.
            let shared = labels.iter().any(|(label, _, root, _)| {
                labels
                    .iter()
                    .any(|(other, _, other_root, _)| root == other_root && label != other)
            });
            // For `rooted` to hold, each includer that supplies a label other
            // than the target's own must be its own chain root.
            let rooted = labels
                .iter()
                .all(|(label, .., at_root)| *at_root || *label == modules[&target]);
            let labels: BTreeSet<String> = labels.into_iter().map(|(label, ..)| label).collect();
            let own = labels.contains(&modules[&target]);
            let mut labels = labels.into_iter();
            match (labels.next(), labels.next()) {
                (Some(label), None) => {
                    if modules.get(&target) != Some(&label) {
                        moved.insert(target.clone());
                    }
                    modules.insert(target, label);
                }
                _ if nested || shared || !own || !rooted => module_errors.push(format!(
                    "{target}: an included file stands in more than one module"
                )),
                _ => {}
            }
        }
        for file in files.iter().filter(|file| moved.contains(&file.path)) {
            if file
                .modules
                .iter()
                .any(|decl| decl.active && !decl.is_inline)
            {
                module_errors.push(format!(
                    "{}: an included file declares an out-of-line module",
                    file.path
                ));
            }
        }
        // An undecided `cfg` on a module-level `include!` leaves the
        // included file's declarations conditional.
        let conditional: BTreeSet<String> = files
            .iter()
            .flat_map(|file| file.conditional_includes.iter().cloned())
            .collect();
        for file in files
            .iter_mut()
            .filter(|file| conditional.contains(&file.path))
        {
            for (_, event) in &mut file.found {
                if let Event::Const { conditional, .. } = event {
                    *conditional = true;
                }
            }
            for function in &mut file.functions {
                function.definite = false;
            }
        }
        let conditional_modules = files
            .iter()
            .flat_map(|file| {
                let group = &modules[&file.path];
                let included = conditional.contains(&file.path);
                file.modules
                    .iter()
                    .filter(move |decl| decl.active && (decl.conditional || included))
                    .map(move |decl| format!("{group}{}", decl.label))
            })
            .collect();
        let module_names = modules
            .values()
            .cloned()
            .chain(files.iter().flat_map(|file| {
                let group = &modules[&file.path];
                file.modules
                    .iter()
                    .filter(|decl| decl.active)
                    .map(move |decl| format!("{group}{}", decl.label))
            }))
            .collect();
        let roots = files
            .iter()
            .map(|file| {
                let root = chain_roots[&file.path].clone();
                let mut set: BTreeSet<String> = files
                    .iter()
                    .filter(|other| other.includes.contains(&root))
                    .map(|other| chain_roots[&other.path].clone())
                    .collect();
                set.insert(root);
                // A file under `bin/` that no declaration owns is the crate
                // root of a binary target.
                set.retain(|root| {
                    matches!(root.as_str(), "lib.rs" | "main.rs" | "mod.rs")
                        || root.starts_with("bin/")
                });
                set
            })
            .collect();
        let guarded = files
            .iter()
            .flat_map(|file| {
                let group = &modules[&file.path];
                file.guarded
                    .iter()
                    .map(move |module| format!("{group}{module}"))
            })
            .collect();
        let mut corpus = Self {
            roots,
            pruned: files
                .iter()
                .map(|file| vec![false; file.owners.len()])
                .collect(),
            files,
            modules,
            module_errors,
            module_names,
            guarded,
            conditional_modules,
        };
        if prune && corpus.module_errors.is_empty() {
            corpus.prune();
        }
        corpus
    }

    /// Whether the dead module routes held within the rounds of the read,
    /// so that each file the corpus drops as dead is proved dead.
    pub(super) fn settled(&self) -> bool {
        !self.module_errors.iter().any(|error| error == UNSETTLED)
    }

    /// Files whose chains end at separate crate roots name separate items.
    /// A file that no root owns reads by its fallback label alone.
    fn same_root(&self, file: usize, other: usize) -> bool {
        let (a, b) = (&self.roots[file], &self.roots[other]);
        a.is_empty() || b.is_empty() || !a.is_disjoint(b)
    }

    /// Considers free functions named `name` in module `group` of the same
    /// crate as `site_file`: `Some(true)` where one of them is definite,
    /// `Some(false)` where the module has matching declarations and all
    /// have `definite == false`, and `None` where it has none.
    fn declares_function(&self, site_file: usize, group: &str, name: &str) -> Option<bool> {
        let mut found = None;
        for (file, source) in self.files.iter().enumerate() {
            for other in &source.functions {
                if !other.local
                    && !other.associated
                    && other.name == name
                    && self.same_root(file, site_file)
                    && !self.pruned[file][other.site.owner]
                    && self.group(file, &other.site.inline) == group
                {
                    found = Some(found.unwrap_or(false) || other.definite);
                }
            }
        }
        found
    }

    fn group(&self, file: usize, inline: &str) -> String {
        format!("{}{inline}", self.modules[&self.files[file].path])
    }

    fn conditional_module(&self, group: &str) -> bool {
        self.conditional_modules
            .iter()
            .any(|module| group.starts_with(module.as_str()))
    }

    /// `conditional_supply` returns true if a module-scope import in the
    /// parent of a conditional module on `target`'s path can supply a
    /// same-named module: a named import of that name, or a glob. An
    /// unresolved glob source can supply any module name.
    fn conditional_supply(&self, file: usize, target: &str) -> bool {
        self.conditional_modules
            .iter()
            .filter(|module| target.starts_with(module.as_str()))
            .any(|module| {
                let module = module.strip_suffix('/').unwrap_or(module);
                let (parent, name) = match module.rsplit_once('/') {
                    Some((parent, name)) => (format!("{parent}/"), name),
                    None => (String::new(), module),
                };
                self.events().any(|(other, at, event)| match event {
                    Event::PathImport {
                        name: imported,
                        source,
                        block: None,
                        ..
                    } if (imported == "*" || imported == name)
                        && self.same_root(file, other)
                        && self.group(other, &at.inline) == parent =>
                    {
                        imported == name
                            || self.qualify(other, at, source).is_none_or(|glob| {
                                self.module_names.contains(&format!("{glob}{name}/"))
                                    || self.reexports(&glob, name)
                            })
                    }
                    _ => false,
                })
            })
    }

    /// `conditional_tie` returns true if `target` passes a conditional
    /// module whose name an import can supply: a module-scope import in
    /// that module's parent, or a glob in scope at `site` for the first
    /// segment of a relative `prefix`.
    fn conditional_tie(&self, file: usize, site: &Site, prefix: &[String], target: &str) -> bool {
        self.conditional_module(target)
            && (self.conditional_supply(file, target)
                || prefix.first().is_some_and(|first| {
                    !matches!(first.as_str(), "crate" | "self" | "super")
                        && self
                            .imports(file, site, "*", true, true)
                            .any(|(at, source)| {
                                self.qualify(file, at, source).is_none_or(|glob| {
                                    self.module_names.contains(&format!("{glob}{first}/"))
                                        || self.reexports(&glob, first)
                                })
                            })
                }))
    }

    fn guarded(&self, file: usize) -> bool {
        let group = &self.modules[&self.files[file].path];
        self.guarded.iter().any(|module| group.starts_with(module))
    }

    fn prune(&mut self) {
        let mut candidates = Vec::new();
        let mut counts = BTreeMap::<_, BTreeMap<_, usize>>::new();
        let names: BTreeSet<_> = self
            .files
            .iter()
            .flat_map(|file| &file.owners)
            .filter_map(|owner| owner.candidate.as_deref())
            .collect();
        for (file, source) in self.files.iter().enumerate() {
            let group = &self.modules[&source.path];
            for (id, owner) in source.owners.iter().enumerate() {
                if let Some(name) = &owner.candidate {
                    candidates.push((file, id, name));
                }
                for (word, count) in &owner.words {
                    if names.contains(word.as_str()) {
                        let tally = counts
                            .entry(word.as_str())
                            .or_default()
                            .entry(group)
                            .or_default();
                        *tally = tally.saturating_add(*count);
                    }
                }
            }
        }
        loop {
            let mut changed = false;
            candidates.retain(|&(file, id, name)| {
                let group = &self.modules[&self.files[file].path];
                let count = counts
                    .get(name.as_str())
                    .into_iter()
                    .flat_map(|uses| uses.range::<&String, _>(group..))
                    .take_while(|(module, _)| module.starts_with(group.as_str()))
                    .fold(0usize, |a, (_, b)| a.saturating_add(*b));
                if count != 1 {
                    return true;
                }
                self.pruned[file][id] = true;
                changed = true;
                for (word, count) in &self.files[file].owners[id].words {
                    if let Some(tally) = counts
                        .get_mut(word.as_str())
                        .and_then(|uses| uses.get_mut(group))
                    {
                        *tally = tally
                            .checked_sub(*count)
                            .expect("each owner is removed once");
                    }
                }
                false
            });
            if !changed {
                break;
            }
        }
    }

    fn events(&self) -> impl Iterator<Item = (usize, &Site, &Event)> {
        self.files
            .iter()
            .enumerate()
            .flat_map(move |(file, source)| {
                source.found.iter().filter_map(move |(site, event)| {
                    (!self.pruned[file][site.owner]).then_some((file, site, event))
                })
            })
    }

    pub(in super::super) fn scan(&self) -> Report {
        if self.module_errors.is_empty() {
            Solver::new(self).scan()
        } else {
            Report {
                failures: self.module_errors.clone(),
                ..Report::default()
            }
        }
    }

    pub(in super::super) fn catalog_constants(
        &self,
        path: &str,
    ) -> Result<Vec<(String, String)>, String> {
        if let Some(error) = self.module_errors.first() {
            return Err(error.clone());
        }
        let mut out = Vec::new();
        for (file, site, event) in self
            .events()
            .filter(|(file, _, _)| self.files[*file].path == path)
        {
            match event {
                Event::Const {
                    name,
                    value,
                    local: false,
                    string_type,
                    conditional: true,
                } if value.is_some() || *string_type => {
                    return Err(self.diagnostic(
                        file,
                        site,
                        &format!("conditional rule constant {name}"),
                    ));
                }
                Event::Const {
                    name,
                    value: Some(value),
                    local: false,
                    ..
                } => out.push((name.clone(), value.clone())),
                Event::Const {
                    name,
                    value: None,
                    local: false,
                    string_type: true,
                    ..
                } => {
                    return Err(self.diagnostic(
                        file,
                        site,
                        &format!("unsupported initializer for {name}"),
                    ));
                }
                Event::Error(error) => return Err(self.diagnostic(file, site, error)),
                _ => {}
            }
        }
        Ok(out)
    }

    pub(in super::super) fn writes(
        &self,
        path: impl Fn(&str) -> bool,
        text: &str,
        constants: &[(String, String)],
    ) -> bool {
        self.module_errors.is_empty()
            && self
                .events()
                .filter(|(file, _, _)| path(&self.files[*file].path))
                .any(|(file, site, event)| match event {
                    Event::Text(literal) => literal == text,
                    // A constant of the name in the read's own file, or in
                    // another file of the read's module, shadows the
                    // catalog's.
                    Event::HistoryName(name) => {
                        constants
                            .iter()
                            .any(|(constant, value)| name == constant && value == text)
                            && !self.files.iter().enumerate().any(|(other, source)| {
                                source.found.iter().any(|(at, event)| {
                                    matches!(event, Event::Const { name: declared, .. } if declared == name)
                                        && (other == file
                                            || self.group(other, &at.inline)
                                                == self.group(file, &site.inline))
                                })
                            })
                    }
                    _ => false,
                })
    }

    fn imports<'a>(
        &'a self,
        file: usize,
        site: &'a Site,
        name: &'a str,
        include_block: bool,
        values: bool,
    ) -> impl Iterator<Item = (&'a Site, &'a [String])> {
        let scoped = self.files[file]
            .found
            .iter()
            .filter_map(move |(at, event)| match event {
                Event::PathImport {
                    name: imported,
                    source,
                    block,
                    type_only,
                    ..
                } if imported == name
                    && (!values || !type_only)
                    && at.inline == site.inline
                    && !self.pruned[file][at.owner]
                    && block.is_none_or(|(start, end)| {
                        include_block && (start..=end).contains(&site.place)
                    }) =>
                {
                    Some((at, source.as_slice(), block.map(|(start, _)| start)))
                }
                _ => None,
            });
        // A named import of an inner block hides the outer ones; a glob
        // adds names, so every enclosing scope's globs stay in the read.
        let innermost = scoped.clone().filter_map(|(_, _, start)| start).max();
        scoped
            .filter(move |(_, _, start)| name == "*" || *start == innermost)
            .map(|(at, source, _)| (at, source))
    }

    /// Whether an import of the name, or a glob, under an undecided `cfg`
    /// is in scope: the builds without it read another binding.
    fn conditional_import(&self, file: usize, site: &Site, name: &str) -> bool {
        self.files[file].found.iter().any(|(at, event)| {
            matches!(event, Event::PathImport { name: imported, block, type_only, conditional: true, .. }
                if (imported == name && !type_only || imported == "*")
                    && at.inline == site.inline
                    && !self.pruned[file][at.owner]
                    && block.is_none_or(|(start, end)| (start..=end).contains(&site.place)))
        })
    }

    /// Whether a glob import of module `target` brings module `group`'s
    /// item `name`. `target == group` proves the binding immediately. In
    /// any other `target`, a module-scope import named `name` or a
    /// nonlocal function named `name` blocks the proof. Otherwise, `target`
    /// needs at least one module-scope glob, and every such glob must prove
    /// the binding. A cycle of globs proves nothing.
    fn glob_proves(
        &self,
        target: &str,
        group: &str,
        name: &str,
        visited: &mut BTreeSet<String>,
    ) -> bool {
        if target == group {
            return true;
        }
        if !visited.insert(target.to_owned()) {
            return false;
        }
        let mut globs = Vec::new();
        for (other, at, event) in self.events() {
            if let Event::PathImport {
                name: imported,
                source,
                block: None,
                ..
            } = event
                && self.group(other, &at.inline) == target
            {
                if imported == name {
                    return false;
                }
                if imported == "*" {
                    globs.push(self.qualify(other, at, source));
                }
            }
        }
        let declares = self.files.iter().enumerate().any(|(file, source)| {
            source.functions.iter().any(|function| {
                !function.local
                    && function.name == name
                    && self.group(file, &function.site.inline) == target
            })
        });
        !declares
            && !globs.is_empty()
            && globs.iter().all(|glob| {
                glob.as_deref()
                    .is_some_and(|glob| self.glob_proves(glob, group, name, visited))
            })
    }

    /// Whether a module group holds a module-scope import of the name or a
    /// glob import, either of which can re-export the name.
    fn reexports(&self, target: &str, name: &str) -> bool {
        self.events().any(|(other, at, event)| {
            matches!(event, Event::PathImport { name: imported, block: None, .. }
                if (imported == name || imported == "*") && self.group(other, &at.inline) == target)
        })
    }

    /// The module each glob import of a block that holds the site names,
    /// where the scan reads it as a scanned module.
    fn block_globs(&self, file: usize, site: &Site) -> Vec<Option<String>> {
        self.files[file]
            .found
            .iter()
            .filter_map(|(at, event)| match event {
                Event::PathImport {
                    name,
                    source,
                    block: Some((start, end)),
                    ..
                } if name == "*"
                    && at.inline == site.inline
                    && !self.pruned[file][at.owner]
                    && (start..=end).contains(&&site.place) =>
                {
                    Some(
                        self.qualify(file, at, source)
                            .filter(|target| self.module_names.contains(target)),
                    )
                }
                _ => None,
            })
            .collect()
    }

    /// An included file shares its includer's module, so a module-scope
    /// import in either file makes the imported name visible in both.
    fn imported_beside(&self, file: usize, site: &Site, name: &str) -> bool {
        let group = self.group(file, &site.inline);
        let path = &self.files[file].path;
        self.files.iter().enumerate().any(|(other, source)| {
            if other == file || !self.same_root(file, other) {
                return false;
            }
            let inline = group.strip_prefix(self.modules[&source.path].as_str());
            let includes = source
                .include_modules
                .iter()
                .any(|(target, _)| target == path);
            (inline.is_some() || includes)
                && source.found.iter().any(|(at, event)| {
                    matches!(event, Event::PathImport { name: imported, block: None, .. } if imported == name)
                        && !self.pruned[other][at.owner]
                        && (inline == Some(at.inline.as_str())
                            || self.includes_at(other, &at.inline, file, &site.inline))
                })
        })
    }

    /// Whether `other` includes `file` so that an item of `other` under the
    /// inline modules `at` stands in the module of a read of `file` under
    /// the inline modules `site`.
    fn includes_at(&self, other: usize, at: &str, file: usize, site: &str) -> bool {
        let path = &self.files[file].path;
        self.files[other]
            .include_modules
            .iter()
            .any(|(target, inline)| {
                target == path
                    && at
                        .strip_prefix(inline.as_str())
                        .is_some_and(|rest| rest == site)
            })
    }

    fn imported(&self, file: usize, site: &Site, name: &str, include_block: bool) -> bool {
        self.imports(file, site, name, include_block, false)
            .next()
            .is_some()
    }

    fn import_matches(&self, file: usize, site: &Site, name: &str, group: &str) -> bool {
        self.imports(file, site, name, true, true)
            .all(|(at, source)| {
                source.split_last().is_some_and(|(last, prefix)| {
                    last == name && self.qualify(file, at, prefix).as_deref() == Some(group)
                })
            })
    }

    fn alias_targets(&self, file: usize, site: &Site, prefix: &[String]) -> Vec<Option<String>> {
        let Some((name, tail)) = prefix.split_first() else {
            return Vec::new();
        };
        self.imports(file, site, name, true, false)
            .map(|(at, path)| {
                let mut target = path.to_vec();
                target.extend_from_slice(tail);
                self.qualify(file, at, &target)
            })
            .collect()
    }

    /// Each module-scope `PathImport` that binds a segment of `prefix` past
    /// the first in the module of the segments before it contributes one
    /// target: its source with the later segments appended, or `None`
    /// where the scan cannot place that path.
    fn module_alias_targets(
        &self,
        file: usize,
        site: &Site,
        prefix: &[String],
    ) -> Vec<Option<String>> {
        let mut targets = Vec::new();
        for split in 1..prefix.len() {
            let Some(module) = self.qualify(file, site, &prefix[..split]) else {
                continue;
            };
            for (other, at, event) in self.events() {
                if let Event::PathImport {
                    name,
                    source,
                    block: None,
                    ..
                } = event
                    && name == &prefix[split]
                    && self.same_root(file, other)
                    && self.group(other, &at.inline) == module
                {
                    let mut target = source.clone();
                    target.extend_from_slice(&prefix[split + 1..]);
                    targets.push(self.qualify(other, at, &target));
                }
            }
        }
        targets
    }

    fn qualify(&self, file: usize, site: &Site, prefix: &[String]) -> Option<String> {
        let uses_self = prefix == ["Self"];
        let prefix = if uses_self {
            site.impl_owner.as_deref()?
        } else {
            prefix
        };
        if let Some(first) = prefix.first()
            && (first.is_empty() || self.imported(file, site, first, !uses_self))
        {
            return None;
        }
        path_group(&self.group(file, &site.inline), prefix)
    }

    fn helper_namespace(&self, file: usize, function: &Function) -> Option<String> {
        if function.associated {
            self.qualify(file, &function.site, function.site.impl_owner.as_deref()?)
        } else {
            Some(self.group(file, &function.site.inline))
        }
    }

    fn diagnostic(&self, file: usize, site: &Site, message: &str) -> String {
        format!("{}:{}: {message}", self.files[file].path, site.place)
    }
}

type Helper = (usize, usize, usize);

const GUARDED: &str = "an enclosing block's macro can declare constants of this module";

struct Solver<'a> {
    corpus: &'a Corpus,
    report: Report,
    pending: Vec<Helper>,
    helpers: BTreeSet<Helper>,
    /// The file and function that each used [`FORWARDS`] entry names.
    forward_sites: BTreeMap<usize, (usize, usize)>,
}

impl<'a> Solver<'a> {
    fn new(corpus: &'a Corpus) -> Self {
        Self {
            corpus,
            report: Report::default(),
            pending: Vec::new(),
            helpers: BTreeSet::new(),
            forward_sites: BTreeMap::new(),
        }
    }

    fn error(&mut self, file: usize, site: &Site, message: &str) {
        self.report
            .failures
            .push(self.corpus.diagnostic(file, site, message));
    }

    fn scan(mut self) -> Report {
        for (file, site, event) in self.corpus.events() {
            match event {
                Event::Sink(value) => self.resolve(file, site, value),
                Event::Error(error) => self.error(file, site, error),
                Event::Library { name, method } => {
                    let defined = self.corpus.files.iter().any(|source| {
                        if *method {
                            source
                                .functions
                                .iter()
                                .any(|function| function.name == *name)
                        } else {
                            source.macros.contains(name)
                        }
                    });
                    if defined {
                        self.error(
                            file,
                            site,
                            &format!("a scanned {name} can stand for the library's"),
                        );
                    }
                }
                Event::Opaque {
                    name, sink, module, ..
                } => {
                    let marker = match (*sink, *module) {
                        (true, true) => "a rule sink or module declaration",
                        (true, false) => "a rule sink",
                        (false, true) => "a module declaration",
                        (false, false) => continue,
                    };
                    self.error(file, site, &format!("opaque {name} can hide {marker}"));
                }
                _ => {}
            }
        }
        while let Some(helper) = self.pending.pop() {
            self.helper_calls(helper);
        }
        self.report.failures.sort_unstable();
        self.report.failures.dedup();
        self.report
    }

    fn resolve(&mut self, file: usize, site: &Site, value: &Value) {
        if self.corpus.guarded(file) {
            return self.error(file, site, GUARDED);
        }
        let mut pending = vec![value];
        let mut seen = BTreeSet::new();
        while let Some(value) = pending.pop() {
            if !seen.insert(std::ptr::from_ref(value)) {
                continue;
            }
            match value {
                Value::Text(rule) => {
                    self.report.rules.insert(rule.clone());
                }
                Value::Constant(path, place) => self.bound_constant(file, site, *place, path),
                Value::Parameter(id, arg) => self.helper(file, site, *id, *arg),
                Value::Unbound(name, function, binder) => {
                    self.forward(file, site, *function, name, binder.as_deref())
                }
                Value::Branches(rules) => pending.extend(rules.iter()),
                Value::Binding(bound) if !bound.changed.load(Relaxed) => pending.push(&bound.value),
                Value::Binding(_) => self.error(file, site, "rule binding can be changed"),
                Value::Diverges => {}
                Value::Unknown(reason) => self.error(file, site, reason),
                Value::Declared(name) => {
                    self.constant(file, site, site.place, std::slice::from_ref(name), true)
                }
            }
        }
    }

    /// `bound_constant` resolves the path both at the original read and
    /// where its value reaches the sink, since a binding can carry the value
    /// into a block whose imports or macros name another item. Where either
    /// reading fails, its failures stand; where both credit different
    /// texts, the scan fails.
    fn bound_constant(&mut self, file: usize, site: &Site, place: Place, path: &[String]) {
        let mut readings = [site.place, place].map(|at| {
            let saved = std::mem::take(&mut self.report);
            self.constant(file, site, at, path, false);
            std::mem::replace(&mut self.report, saved)
        });
        let [at_use, at_read] = &mut readings;
        if at_use.failures.is_empty() && at_read.failures.is_empty() {
            if at_use.rules == at_read.rules {
                self.report.rules.append(&mut at_read.rules);
            } else {
                let name = path.join("::");
                self.error(
                    file,
                    site,
                    &format!("bound rule constant {name} names another item where it is used"),
                );
            }
        } else {
            self.report.failures.append(&mut at_use.failures);
            self.report.failures.append(&mut at_read.failures);
        }
    }

    /// Resolves a constant path read at `place`, in the module and the
    /// blocks that contain the read.
    fn constant(
        &mut self,
        file: usize,
        sink: &Site,
        place: Place,
        path: &[String],
        declared: bool,
    ) {
        let site = &Site {
            place,
            owner: sink.owner,
            inline: sink.inline.clone(),
            impl_owner: sink.impl_owner.clone(),
        };
        let (name, prefix) = path.split_last().expect("a constant path has a name");
        if let Some(first) = prefix.first()
            && self.corpus.files[file].type_params.contains(first)
        {
            // A type parameter in scope binds `first` ahead of a module or a type of that name.
            let path = path.join("::");
            return self.error(
                file,
                sink,
                &format!(
                    "a type parameter of the file can bind {first} in rule constant path {path}"
                ),
            );
        }
        let group = self.corpus.group(file, &site.inline);
        let qualified = if prefix.is_empty() {
            None
        } else if let Some(target) = self.corpus.qualify(file, site, prefix) {
            Some(target)
        } else {
            return self.error(
                file,
                sink,
                &format!("cannot resolve rule constant path {}", path.join("::")),
            );
        };
        let imported = prefix.is_empty()
            && self
                .corpus
                .imports(file, site, name, true, true)
                .next()
                .is_some();
        // An unrenamed import whose path names a scanned module binds the
        // constant that module declares, as the qualified path would.
        let qualified = qualified.or_else(|| {
            if !imported {
                return None;
            }
            let mut targets =
                self.corpus
                    .imports(file, site, name, true, true)
                    .map(|(at, source)| {
                        source.split_last().and_then(|(imported, path)| {
                            (imported == name).then(|| self.corpus.qualify(file, at, path))?
                        })
                    });
            let first = targets.next()??;
            targets
                .all(|target| target.as_ref() == Some(&first))
                .then_some(first)
        });
        // An undecided `cfg` can remove a module along the rule constant
        // path. A glob in the conditional module's parent can supply the
        // module's name, and for a relative path a glob in the read's scope
        // can supply the first path segment; either makes the read ambiguous.
        if let Some(target) = &qualified
            && self.corpus.conditional_tie(file, site, prefix, target)
        {
            return self.error(file, sink, &format!("ambiguous rule constant {name}"));
        }
        // A block's glob import stands nearer than the module's items and an
        // outer named import, so its module's declaration ties the module's
        // own, and a named import beside it fails the scan.
        let own_module = prefix.is_empty() || qualified.as_ref() == Some(&group);
        if own_module && self.corpus.imported_beside(file, site, name) {
            return self.error(
                file,
                sink,
                &format!("cannot resolve imported rule constant {name}"),
            );
        }
        if own_module && self.corpus.imported_beside(file, site, "*") {
            return self.error(
                file,
                sink,
                &format!("cannot resolve glob-imported rule constant {name}"),
            );
        }
        if prefix.is_empty() && self.corpus.conditional_import(file, site, name) {
            return self.error(file, sink, &format!("conditional rule import {name}"));
        }
        let block_globs = if prefix.is_empty() {
            self.corpus.block_globs(file, site)
        } else {
            Vec::new()
        };
        let block_glob = !block_globs.is_empty();
        if block_glob && imported {
            return self.error(
                file,
                sink,
                &format!("cannot resolve glob-imported rule constant {name}"),
            );
        }
        let globs: Vec<_> = if prefix.is_empty() && !imported {
            self.corpus
                .imports(file, site, "*", true, true)
                .map(|(at, path)| self.corpus.qualify(file, at, path))
                .collect()
        } else {
            Vec::new()
        };
        // A statement invocation in the read's block can write the items of
        // its macro's definition into that block.
        let invoked: BTreeSet<&str> = if path.len() == 1 {
            self.corpus
                .events()
                .filter_map(|(other, at, event)| match event {
                    Event::Invocation {
                        name: invoked,
                        block: (start, end),
                    } if other == file
                        && at.inline == site.inline
                        && (*start..=*end).contains(&site.place) =>
                    {
                        Some(invoked.as_str())
                    }
                    _ => None,
                })
                .collect()
        } else {
            BTreeSet::new()
        };
        let mut matches = Vec::new();
        let mut hidden = Vec::new();
        let mut guarded = Vec::new();
        let mut beside_file = false;
        for (other, at, event) in self.corpus.events() {
            match event {
                Event::Const {
                    name: declared,
                    value,
                    local: false,
                    conditional,
                    ..
                } if declared == name
                    && (qualified.is_none() || self.corpus.same_root(file, other)) =>
                {
                    let target = self.corpus.group(other, &at.inline);
                    if self.corpus.guarded(other)
                        && (path.len() == 1
                            || qualified.as_ref() == Some(&target)
                            || path_group_matches(&group, path, &target))
                    {
                        guarded.push((other, at));
                    }
                    let includer = own_module
                        && self
                            .corpus
                            .includes_at(other, &at.inline, file, &site.inline);
                    if qualified.as_ref().is_none_or(|group| group == &target) || includer {
                        // Ancestry binds no name: a bare name reads its own
                        // module's declaration, then a glob import's module,
                        // and ties every other module.
                        let rank = if qualified.is_some() {
                            usize::from(other != file)
                        } else if other == file && target == group {
                            0
                        } else if globs.contains(&Some(target.clone())) {
                            usize::from(!block_glob)
                        } else {
                            usize::MAX
                        };
                        let module = qualified.as_ref().unwrap_or(&group);
                        beside_file |= other != file
                            && (&target == module || includer)
                            && self.corpus.same_root(file, other);
                        matches.push((
                            rank,
                            other == file && target == group,
                            target,
                            value,
                            *conditional,
                        ));
                    }
                }
                Event::Opaque {
                    name: macro_name,
                    constants,
                    words,
                    item,
                    block,
                    wide,
                    definition,
                    ..
                } => {
                    let local = path.len() == 1 && other == file && at.inline == site.inline;
                    let shadows = *definition && invoked.contains(macro_name.as_str())
                        || local
                            && block
                                .is_some_and(|(start, end)| (start..=end).contains(&site.place));
                    // A bare read sees its own module, each glob import's
                    // module and, for a header, every module the remote
                    // fallback reaches.
                    let opaque_group = self.corpus.group(other, &at.inline);
                    let (declares, names) = match &qualified {
                        // A declaration of the read's own block shadows an
                        // import of the bare name as it shadows a module
                        // item.
                        _ if shadows => (true, true),
                        Some(target) => {
                            // A macro whose tokens write a `mod` can declare
                            // the target module and its body when the macro
                            // appears in the target or an ancestor of it, and
                            // a definition can expand in any module.
                            let here = &opaque_group == target;
                            let writes = words.contains("mod")
                                && (*definition || target.starts_with(opaque_group.as_str()));
                            (here || writes, here)
                        }
                        None => (
                            true,
                            opaque_group == group || globs.contains(&Some(opaque_group.clone())),
                        ),
                    };
                    if (block.is_none() || *wide || shadows)
                        && (declares && constants.contains(name)
                            || *item && names && words.contains(name))
                    {
                        hidden.push((other, at, macro_name, shadows));
                    }
                }
                _ => {}
            }
        }
        matches.sort_unstable_by_key(|matched| matched.0);
        // An opaque macro of the read's module, in another file or in an inline module of the
        // read's own file, can declare the rule constant's name even when the read's own module
        // has a unique match.
        let beside = hidden.iter().any(|(other, at, ..)| {
            (*other != file || !at.inline.is_empty())
                && self.corpus.group(*other, &at.inline) == group
        });
        // A block glob stands nearer than the module's own items, so the
        // own constant is no sure reading beside one.
        let selected_here = !beside
            && !block_glob
            && matches.first().is_some_and(|(rank, here, ..)| {
                *here && matches.get(1).is_none_or(|other| other.0 != *rank)
            });
        let relative = path.len() > 1 && !matches!(path[0].as_str(), "crate" | "self" | "super");
        let mut obstructed = false;
        for (other, at, macro_name, shadows) in hidden {
            if shadows || !selected_here && !declared {
                self.error(
                    other,
                    at,
                    &format!("opaque {macro_name} can declare rule constant {name}"),
                );
                obstructed = true;
            }
        }
        if declared {
            if !obstructed {
                self.error(file, sink, MACRO_CONSTANT);
            }
            return;
        }
        if !guarded.is_empty() && (relative || !selected_here) {
            for &(other, at) in &guarded {
                self.error(other, at, GUARDED);
            }
            obstructed = true;
        }
        if obstructed {
            return;
        }
        let guards = &self.corpus.guarded;
        if guarded.is_empty()
            && path.len() > 1
            && guards.iter().any(|module| {
                qualified.as_ref() == Some(module) || path_group_matches(&group, path, module)
            })
        {
            return self.error(file, sink, GUARDED);
        }
        // A block glob of a module outside the scan can bind the name.
        if block_globs.iter().any(Option::is_none) {
            return self.error(
                file,
                sink,
                &format!("cannot resolve glob-imported rule constant {name}"),
            );
        }
        // A block glob's module can re-export the name through an import.
        if block_globs
            .iter()
            .flatten()
            .any(|target| self.corpus.reexports(target, name))
        {
            return self.error(
                file,
                sink,
                &format!("cannot resolve glob-imported rule constant {name}"),
            );
        }
        // A same-module constant from another file ties every other match.
        if matches.len() > 1 && beside_file {
            return self.error(file, sink, &format!("ambiguous rule constant {name}"));
        }
        // Where module-scope globs decide a bare read, the read is ambiguous
        // once they name two or more modules that each declare or re-export
        // the name. A constant of the read's own module shadows the globs.
        if prefix.is_empty() && !imported && !matches.first().is_some_and(|matched| matched.1) {
            let supplying: BTreeSet<String> = self
                .corpus
                .imports(file, site, "*", false, true)
                .filter_map(|(at, path)| self.corpus.qualify(file, at, path))
                .filter(|target| {
                    matches.iter().any(|matched| &matched.2 == target)
                        || self.corpus.reexports(target, name)
                })
                .collect();
            if supplying.len() > 1 {
                return self.error(file, sink, &format!("ambiguous rule constant {name}"));
            }
        }
        if matches.first().is_some_and(|matched| matched.4) {
            return self.error(file, sink, "conditional rule binding");
        }
        match matches.as_slice() {
            [] if imported => self.error(
                file,
                sink,
                &format!("cannot resolve imported rule constant {name}"),
            ),
            [] => self.error(file, sink, &format!("no string constant {name}")),
            [(_, false, ..), ..] if globs.iter().any(Option::is_none) => {
                self.error(
                    file,
                    sink,
                    &format!("cannot resolve glob-imported rule constant {name}"),
                );
            }
            // A glob of a scanned module can re-export the name from outside
            // the scan, so the remote fallback does not stand beside it.
            [(usize::MAX, ..), ..] if !globs.is_empty() => {
                self.error(
                    file,
                    sink,
                    &format!("cannot resolve glob-imported rule constant {name}"),
                );
            }
            [(_, false, ..), ..] if imported && qualified.is_none() => self.error(
                file,
                sink,
                &format!("cannot resolve imported rule constant {name}"),
            ),
            [(first, ..), (second, ..), ..] if first == second => {
                self.error(file, sink, &format!("ambiguous rule constant {name}"))
            }
            [(_, here, target, Some(_), _), ..]
                if imported
                    && (*here
                        || matches.len() > 1
                        || !self.corpus.import_matches(file, site, name, target)) =>
            {
                self.error(
                    file,
                    sink,
                    &format!("cannot resolve imported rule constant {name}"),
                );
            }
            [(_, _, _, Some(value), _), ..] => {
                self.report.rules.insert(value.clone());
            }
            [(_, _, _, None, _), ..] => {
                self.error(file, sink, &format!("unsupported initializer for {name}"))
            }
        }
    }

    fn forward(
        &mut self,
        file: usize,
        site: &Site,
        id: Option<usize>,
        name: &str,
        binder: Option<&BTreeSet<String>>,
    ) {
        let source = &self.corpus.files[file];
        let Some(id) = id else {
            return self.error(file, site, &format!("unresolved rule {name}"));
        };
        let function = &source.functions[id];
        let Some(at) = FORWARDS.iter().position(|(path, enclosing, arg, _)| {
            *path == source.path && *enclosing == function.name && *arg == name
        }) else {
            return self.error(
                file,
                site,
                &format!("unresolved rule {name} in {}", function.name),
            );
        };
        // The scan treats `target` in the scrutinee words of the pattern
        // that binds this site's `name` as evidence that `name` holds a rule
        // of `target`.
        if let Forward::Returns(target) = FORWARDS[at].3
            && !binder.is_some_and(|words| words.contains(target))
        {
            return self.error(
                file,
                site,
                &format!("cannot establish that {name} holds a rule of {target}"),
            );
        }
        // An entry names one function, so a second function of the name,
        // as in a second block module, fails the scan.
        match self.forward_sites.entry(at) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                if *entry.get() != (file, id) {
                    self.error(
                        file,
                        site,
                        &format!(
                            "the forwarding entry for {name} in {} names more than one function",
                            function.name
                        ),
                    );
                }
                return;
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((file, id));
            }
        }
        self.report.forwarded.insert(at);
        if let Forward::Returns(target) = FORWARDS[at].3 {
            let mut found = source.functions.iter().filter(|function| {
                function.name == target
                    && function.site.inline == site.inline
                    && !self.corpus.pruned[file][function.site.owner]
            });
            let Some(function) = found.next().filter(|_| found.next().is_none()) else {
                return self.error(
                    file,
                    site,
                    &format!("expected one forwarded function {target}"),
                );
            };
            if function.returns.is_empty() {
                self.error(file, site, "the forwarded function returns no rule");
            }
            for (at, value) in &function.returns {
                self.resolve(file, at, value);
            }
        }
    }

    fn helper(&mut self, file: usize, site: &Site, id: usize, arg: usize) {
        let function = &self.corpus.files[file].functions[id];
        if function.changed {
            return self.error(file, site, &format!("{} can be reassigned", function.name));
        }
        if function.visible {
            return self.error(
                file,
                site,
                &format!("{} is a visible helper", function.name),
            );
        }
        if function.associated
            && !function.method
            && (function.local || self.corpus.helper_namespace(file, function).is_none())
        {
            return self.error(
                file,
                site,
                &format!(
                    "cannot resolve the owner of associated helper {}",
                    function.name
                ),
            );
        }
        let helper = (file, id, arg);
        if self.helpers.insert(helper) {
            let group = self.corpus.group(file, &function.site.inline);
            self.report
                .helpers
                .insert((group, function.name.clone(), arg, function.method));
            self.pending.push(helper);
        }
    }

    fn helper_calls(&mut self, (owner, id, arg): Helper) {
        let function = &self.corpus.files[owner].functions[id];
        let group = self.corpus.group(owner, &function.site.inline);
        let namespace = self.corpus.helper_namespace(owner, function);
        let corpus = self.corpus;
        let mut ambiguous = false;
        let mut namesakes = BTreeSet::new();
        for (file, source) in corpus.files.iter().enumerate() {
            for (other, candidate) in source.functions.iter().enumerate() {
                if (file, other) == (owner, id)
                    || !corpus.same_root(file, owner)
                    || corpus.pruned[file][candidate.site.owner]
                    || candidate.name != function.name
                {
                    continue;
                }
                let Some(other_namespace) = corpus.helper_namespace(file, candidate) else {
                    continue;
                };
                ambiguous |= !candidate.local && Some(&other_namespace) == namespace.as_ref();
                // A function that stands in every build beside the helper
                // belongs to another type, and so does a function of a
                // type that a block declares.
                let another_type = if candidate.local {
                    other_namespace.contains('@') && !other_namespace.contains("@?")
                } else {
                    candidate.definite
                        && !corpus.conditional_module(&corpus.group(file, &candidate.site.inline))
                };
                if another_type {
                    namesakes.insert(other_namespace);
                }
            }
        }
        let owner_type = function
            .site
            .impl_owner
            .as_ref()
            .and_then(|owner| owner.last());
        let mut rival_method = false;
        let mut rival_owner = false;
        if function.method {
            for (file, source) in self.corpus.files.iter().enumerate() {
                for (other, candidate) in source.functions.iter().enumerate() {
                    if (file, other) != (owner, id)
                        && self.corpus.same_root(file, owner)
                        && candidate.method
                        && !candidate.local
                        && !self.corpus.pruned[file][candidate.site.owner]
                        && candidate.name == function.name
                    {
                        rival_method = true;
                        rival_owner |=
                            candidate.site.impl_owner.as_ref().and_then(|o| o.last()) == owner_type;
                    }
                }
            }
        }
        for (file, site, event) in self.corpus.events() {
            let base = &self.corpus.modules[&self.corpus.files[file].path];
            let in_group = self.corpus.same_root(file, owner)
                && (base.starts_with(&group)
                    || group
                        .strip_prefix(base)
                        .is_some_and(|suffix| site.inline.starts_with(suffix)));
            let (path, local, call, module) = match event {
                Event::Call(call) if !call.shadowed => {
                    (&call.path, call.local, Some(call), call.undetermined)
                }
                Event::Reference(path, local, module) => (path, *local, None, *module),
                // A possible declaration of macro input can import a
                // function of the helper's name.
                Event::Opaque {
                    name,
                    words,
                    constants,
                    ..
                } if in_group
                    && (words.contains(&function.name) || constants.contains(&function.name)) =>
                {
                    self.error(
                        file,
                        site,
                        &format!("opaque {name} can call helper {}", function.name),
                    );
                    continue;
                }
                _ => continue,
            };
            let Some((last, prefix)) = path
                .split_last()
                .filter(|(last, _)| **last == function.name)
            else {
                continue;
            };
            // A block import can bring in the module's helper beside the
            // callable its name hid, so a call through it also matches by
            // name.
            let imported = call.is_some_and(|call| {
                matches!(call.undetermined, Some(Hiding::Import | Hiding::MacroInput))
            });
            // A block glob can shadow a helper of the module or of an
            // enclosing block, so a bare use of the helper in the glob's
            // block fails the scan.
            let reaches = local.map_or(
                in_group && !function.local && !function.associated,
                |local| file == owner && local == id,
            );
            if prefix.is_empty()
                && reaches
                && !function.method
                && !call.is_some_and(|call| call.method)
                && !self.corpus.block_globs(file, site).is_empty()
            {
                self.error(
                    file,
                    site,
                    &format!("a block glob import can rebind {last}"),
                );
                continue;
            }
            let matches = if let Some(local) = local
                && !(imported && !(file == owner && local == id))
            {
                file == owner && local == id
            } else if function.local {
                false
            } else if prefix.is_empty() {
                let method = call.is_some_and(|call| call.method);
                let typed = owner_type.is_some()
                    && call.and_then(|call| call.receiver.as_ref()) == owner_type
                    && !rival_owner;
                if method && in_group && rival_method && !typed {
                    self.error(
                        file,
                        site,
                        &format!("{last} may name another type's method"),
                    );
                    continue;
                }
                if !method
                    && self.corpus.conditional_import(file, site, last)
                    && (in_group
                        || self
                            .corpus
                            .imports(file, site, last, true, true)
                            .any(|(at, source)| {
                                source.split_last().is_some_and(|(imported, path)| {
                                    imported == last
                                        && self.corpus.qualify(file, at, path) == namespace
                                })
                            }))
                {
                    self.error(file, site, &format!("conditional import of {last}"));
                    continue;
                }
                if !method && in_group && !function.associated {
                    if self.corpus.imported_beside(file, site, last) {
                        self.error(file, site, &format!("an import can rebind {last}"));
                        continue;
                    }
                    if self.corpus.group(file, &site.inline) != group
                        && self.corpus.imported_beside(file, site, "*")
                    {
                        self.error(file, site, &format!("a glob import can rebind {last}"));
                        continue;
                    }
                }
                let mut imports = self
                    .corpus
                    .imports(file, site, last, true, true)
                    .filter(|_| !method)
                    .peekable();
                if imports.peek().is_none() {
                    // A definite function of the call site's own module
                    // shadows an ancestor's helper of the same name; a
                    // conditional or macro-written one leaves the call
                    // undetermined.
                    let site_group = self.corpus.group(file, &site.inline);
                    let redeclared = if method || !in_group || site_group == group {
                        None
                    } else {
                        self.corpus
                            .declares_function(file, &site_group, &function.name)
                    };
                    if redeclared == Some(false) && in_group && !function.associated {
                        self.error(
                            file,
                            site,
                            &format!("a conditional or macro-written function can rebind {last}"),
                        );
                        continue;
                    }
                    // A bare call in a descendant module reaches an
                    // ancestor's helper through a glob import of the
                    // helper's module. A glob with a different or
                    // unresolved target can rebind the helper's name.
                    if !method
                        && in_group
                        && redeclared.is_none()
                        && site_group != group
                        && !function.associated
                    {
                        let globs: Vec<_> = self
                            .corpus
                            .imports(file, site, "*", true, true)
                            .map(|(at, path)| self.corpus.qualify(file, at, path))
                            .collect();
                        if globs.is_empty() {
                            self.error(
                                file,
                                site,
                                &format!("{last} names no import of its helper's module"),
                            );
                            continue;
                        }
                        if !globs.iter().all(|target| {
                            target.as_deref().is_some_and(|target| {
                                self.corpus
                                    .glob_proves(target, &group, last, &mut BTreeSet::new())
                            })
                        }) {
                            self.error(file, site, &format!("a glob import can rebind {last}"));
                            continue;
                        }
                    }
                    let reached =
                        in_group && redeclared.is_none() && (!function.associated || method);
                    // A non-method call can name another function with the
                    // same name in the helper's namespace.
                    if reached && ambiguous && !method {
                        self.error(file, site, &format!("ambiguous helper path {last}"));
                        continue;
                    }
                    reached
                } else {
                    // An import of the called name decides which item the
                    // call names, so the call reaches the helper only
                    // through an import of the helper's own path. An import
                    // of another path can bind a module or a type and leave
                    // the call on the helper, so such a call fails the scan.
                    let through = self.corpus.same_root(file, owner)
                        && !function.associated
                        && namespace.is_some()
                        && imports.all(|(at, source)| {
                            source.split_last().is_some_and(|(imported, path)| {
                                imported == last && self.corpus.qualify(file, at, path) == namespace
                            })
                        });
                    if !through && in_group && !function.associated {
                        self.error(file, site, &format!("an import can rebind {last}"));
                    }
                    if through && ambiguous {
                        self.error(file, site, &format!("ambiguous helper path {last}"));
                        continue;
                    }
                    through
                }
            } else {
                let target = self.corpus.qualify(file, site, prefix);
                match (target.as_ref(), namespace.as_ref()) {
                    (Some(target), Some(expected))
                        if target == expected && self.corpus.same_root(file, owner) =>
                    {
                        if ambiguous {
                            self.error(
                                file,
                                site,
                                &format!("ambiguous helper path {}", path.join("::")),
                            );
                            continue;
                        }
                        true
                    }
                    _ => {
                        let ordinary =
                            !matches!(prefix[0].as_str(), "crate" | "self" | "super" | "Self");
                        let aliases = self.corpus.alias_targets(file, site, prefix);
                        // A module-scope `PathImport` can make `prefix`
                        // resolve to the helper's namespace.
                        let module_aliases = self.corpus.module_alias_targets(file, site, prefix);
                        // A qualified use the scan cannot place fails the
                        // scan: a method helper with no namespace, a `Self`
                        // prefix with no impl owner, and a qualified-self
                        // path.
                        let unplaced = in_group
                            && (function.method && namespace.is_none()
                                || prefix == ["Self"] && target.is_none()
                                || matches!(prefix, [root] if root.is_empty())
                                || prefix.first().is_some_and(|first| first.ends_with("@?")));
                        let reason = || {
                            if function.method && call.is_some() {
                                format!("{last} used as a qualified method call")
                            } else {
                                format!("cannot resolve helper path {}", path.join("::"))
                            }
                        };
                        let namesake = |reading: &Option<String>| {
                            reading
                                .as_ref()
                                .is_some_and(|reading| namesakes.contains(reading))
                        };
                        let named_elsewhere = if target.is_some() {
                            namesake(&target)
                        } else {
                            !aliases.is_empty() && aliases.iter().all(namesake)
                        };
                        // In a build that removes the conditional module, a
                        // glob can supply the prefix's module, which can
                        // hold the helper.
                        let tied = self.corpus.same_root(file, owner)
                            && target.as_ref().is_some_and(|target| {
                                self.corpus.conditional_tie(file, site, prefix, target)
                            });
                        if unplaced
                            || tied
                            || namespace.is_some()
                                && (aliases.contains(&namespace)
                                    || module_aliases.contains(&namespace))
                            || in_group && module_aliases.iter().any(Option::is_none)
                        {
                            self.error(file, site, &reason());
                        } else if !function.method
                            && self.corpus.same_root(file, owner)
                            && target
                                .as_ref()
                                .is_some_and(|target| self.corpus.reexports(target, last))
                        {
                            // A module-scope import of `last` or `*` in the
                            // target module can bind `last` to the helper.
                            self.error(
                                file,
                                site,
                                &format!("cannot resolve helper path {}", path.join("::")),
                            );
                        } else if !function.method
                            && self.corpus.same_root(file, owner)
                            && aliases
                                .iter()
                                .chain(&module_aliases)
                                .flatten()
                                .any(|module| {
                                    self.corpus.reexports(module, last)
                                        && self.corpus.declares_function(file, module, last)
                                            != Some(true)
                                })
                        {
                            // An alias of a module that imports `last` or
                            // `*` can bind `last` to the helper. A definite
                            // function of that module shadows its globs.
                            self.error(
                                file,
                                site,
                                &format!("cannot resolve helper path {}", path.join("::")),
                            );
                        } else if ordinary
                            && (aliases.is_empty() || aliases.iter().any(Option::is_none))
                            && target
                                .as_ref()
                                .is_none_or(|target| !self.corpus.module_names.contains(target))
                            && (namespace
                                .as_ref()
                                .is_some_and(|namespace| shares_suffix(namespace, prefix))
                                || (in_group
                                    && (self.corpus.imported(file, site, &prefix[0], true)
                                        || self.corpus.imported_beside(file, site, &prefix[0]))))
                        {
                            self.error(
                                file,
                                site,
                                &format!("cannot resolve helper path {}", path.join("::")),
                            );
                        } else if let Some(hiding @ Hiding::Rebound) = module
                            && (in_group
                                || path_group_matches(
                                    &self.corpus.group(file, &site.inline),
                                    path,
                                    &group,
                                ))
                        {
                            // A rebound module can stand for the helper's
                            // module when the site belongs to the helper's
                            // group or the path spells that group.
                            self.error(file, site, &format!("{last} may name {hiding}"));
                        } else if in_group && function.associated && !named_elsewhere {
                            // An alias, a glob or a macro's item can bind
                            // the prefix to the helper's type. At a site of
                            // the helper's group the scan reports a
                            // qualified use of an impl helper's name whose
                            // prefix can still refer to that type.
                            self.error(file, site, &reason());
                        }
                        false
                    }
                }
            };
            if !matches {
                continue;
            }
            match call {
                Some(call) => {
                    let name = &function.name;
                    if function.method != call.method {
                        if function.method && call.path.len() > 1 {
                            self.error(
                                file,
                                site,
                                &format!("{name} used as a qualified method call"),
                            );
                        }
                        continue;
                    }
                    // A method helper takes no bare call, so the call's
                    // undetermined name is read after the dispatch test.
                    if let Some(hiding) = call.undetermined {
                        self.error(file, site, &format!("{name} may name {hiding}"));
                        continue;
                    }
                    if call.generic {
                        self.error(
                            file,
                            site,
                            &format!("{name} uses explicit generic arguments"),
                        );
                    } else if call.args.get(arg).is_none() {
                        self.error(file, site, &format!("{name} without its rule argument"));
                    } else if call.args.len() < function.min_arity
                        || call.min_arity > function.arity
                    {
                        let expected = if function.min_arity == function.arity {
                            function.arity.to_string()
                        } else {
                            format!("{}..={}", function.min_arity, function.arity)
                        };
                        self.error(file, site, &format!("{name} expects {expected} arguments"));
                    } else {
                        // A rule parameter's index is below its function's
                        // arity, and this call passes that many arguments.
                        self.resolve(file, site, &call.args[arg]);
                    }
                }
                None => self.error(file, site, &format!("{last} used other than as a call")),
            }
        }
    }
}

/// Whether the module prefix of `path`, read from `group`, can name
/// `target`. A prefix starting with `crate`, `self` or `super` must exactly
/// match `target` once resolved; any other prefix matches the module names
/// at the end of `target`, each the part of a segment ahead of a block
/// module's `@` offset.
fn path_group_matches(group: &str, path: &[String], target: &str) -> bool {
    let mut base: Vec<_> = group.split_terminator('/').collect();
    let mut prefix = path[..path.len() - 1].iter().map(String::as_str).peekable();
    match prefix.peek().copied() {
        Some("crate") => {
            base.clear();
            prefix.next();
        }
        Some("self") => {
            prefix.next();
        }
        Some("super") => {
            while prefix.peek() == Some(&"super") {
                if base.pop().is_none() {
                    return false;
                }
                prefix.next();
            }
        }
        _ => {
            let module = |segment: &str| {
                let name = segment.split_once('@').map_or(segment, |(name, _)| name);
                format!("{name}/")
            };
            let name: String = prefix.map(module).collect();
            let target: String = target.split_terminator('/').map(module).collect();
            return target == name || target.ends_with(&format!("/{name}"));
        }
    }
    base.extend(prefix);
    target.split_terminator('/').eq(base)
}

fn path_group(group: &str, prefix: &[String]) -> Option<String> {
    let mut base: Vec<_> = group.split_terminator('/').collect();
    let mut prefix = prefix.iter().map(String::as_str).peekable();
    match prefix.peek().copied() {
        Some("crate") => {
            base.clear();
            prefix.next();
        }
        Some("self") => {
            prefix.next();
        }
        Some("super") => {
            while prefix.peek() == Some(&"super") {
                base.pop()?;
                prefix.next();
            }
        }
        _ => {}
    }
    base.extend(prefix);
    let mut target = base.join("/");
    if !target.is_empty() {
        target.push('/');
    }
    Some(target)
}

fn shares_suffix(namespace: &str, prefix: &[String]) -> bool {
    let prefix = if prefix[0].is_empty() {
        &prefix[1..]
    } else {
        prefix
    };
    let mut names = namespace.split_terminator('/').rev();
    !prefix.is_empty() && prefix.iter().rev().all(|part| names.next() == Some(part))
}
