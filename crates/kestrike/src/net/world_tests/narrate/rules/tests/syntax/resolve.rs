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
    locations: BTreeMap<String, modules::Location>,
    module_errors: Vec<String>,
    module_names: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Ord, PartialOrd, Eq, PartialEq)]
struct Namespace<'a> {
    root: &'a str,
    path: String,
}

struct Import<'a> {
    site: &'a Site,
    source: Option<&'a [String]>,
    block: Option<ScopeId>,
    conditional: bool,
    quoted: Option<&'a str>,
}

impl Corpus {
    pub(in super::super) fn new(input: &[(String, String)], prune: bool) -> Self {
        let omitted: BTreeSet<&str> = input
            .iter()
            .map(|(path, _)| path.as_str())
            .filter(|path| sources::excluded(path))
            .collect();
        let files: Vec<_> = input
            .iter()
            .filter(|(path, _)| !omitted.contains(path.as_str()))
            .map(|(path, text)| index::parse(path, text))
            .collect();
        let mut module_errors = Vec::new();
        let locations = modules::map(
            files
                .iter()
                .map(|file| (file.path.as_str(), file.modules.as_slice())),
            &omitted,
            &mut module_errors,
        );
        module_errors.sort_unstable();
        module_errors.dedup();
        let modules = locations
            .iter()
            .map(|(file, location)| {
                (
                    file.clone(),
                    format!(
                        "{}{}",
                        modules::fallback(&location.root),
                        modules::display_path(&location.path)
                    ),
                )
            })
            .collect();
        let module_names = locations
            .values()
            .map(|location| (location.root.clone(), location.path.clone()))
            .chain(files.iter().flat_map(|file| {
                let location = &locations[&file.path];
                file.modules
                    .iter()
                    .filter(|decl| decl.is_inline && !decl.quoted)
                    .map(move |decl| {
                        (
                            location.root.clone(),
                            format!("{}{}", location.path, decl.scoped_name()),
                        )
                    })
            }))
            .fold(
                BTreeMap::<_, BTreeSet<_>>::new(),
                |mut roots, (root, path)| {
                    roots.entry(root).or_default().insert(path);
                    roots
                },
            );
        let mut corpus = Self {
            pruned: files
                .iter()
                .map(|file| vec![false; file.owners.len()])
                .collect(),
            files,
            modules,
            locations,
            module_errors,
            module_names,
        };
        if prune && corpus.module_errors.is_empty() {
            corpus.prune();
        }
        corpus
    }

    fn group(&self, file: usize, inline: &str) -> Namespace<'_> {
        let location = &self.locations[&self.files[file].path];
        Namespace {
            root: &location.root,
            path: format!("{}{inline}", location.path),
        }
    }

    fn sees_root(&self, caller: &str, target: &str) -> bool {
        caller == target
            || (target == "mod.rs"
                && !caller.contains('/')
                && self
                    .files
                    .iter()
                    .any(|file| file.path == caller && file.includes_root_body))
    }

    fn names(&self, caller: &Namespace<'_>, target: &Namespace<'_>) -> bool {
        caller.path == target.path && self.sees_root(caller.root, target.root)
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
                    local: false,
                    value,
                    string_type,
                    conditional: true,
                } if *string_type || value.is_some() => {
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
                .any(|(_, _, event)| match event {
                    Event::Text(literal) => literal == text,
                    Event::HistoryName(name) => constants
                        .iter()
                        .any(|(constant, value)| name == constant && value == text),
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
    ) -> impl Iterator<Item = Import<'a>> {
        let scoped = self.files[file]
            .found
            .iter()
            .filter_map(move |(at, event)| match event {
                Event::PathImport {
                    name: imported,
                    source,
                    block,
                    type_only,
                    conditional,
                    quoted,
                } if imported == name
                    && (!values || !type_only)
                    && at.inline == site.inline
                    && !self.pruned[file][at.owner]
                    && block.is_none_or(|scope| {
                        include_block && self.within_scope(file, scope, site.scope)
                    }) =>
                {
                    Some(Import {
                        site: at,
                        source: source.as_deref(),
                        block: *block,
                        conditional: *conditional || quoted.is_some(),
                        quoted: quoted.as_deref(),
                    })
                }
                _ => None,
            });
        let cutoff = scoped
            .clone()
            .filter_map(|fact| (!fact.conditional).then_some(fact.block))
            .max();
        scoped.filter(move |fact| name == "*" || cutoff.is_none_or(|cutoff| fact.block >= cutoff))
    }

    fn imported(&self, file: usize, site: &Site, name: &str, include_block: bool) -> bool {
        self.imports(file, site, name, include_block, false)
            .next()
            .is_some()
    }

    fn import_matches(&self, file: usize, site: &Site, name: &str, group: &Namespace<'_>) -> bool {
        self.imports(file, site, name, true, true).all(|fact| {
            fact.source
                .and_then(<[_]>::split_last)
                .is_some_and(|(last, prefix)| {
                    last == name
                        && self
                            .qualify(file, fact.site, prefix)
                            .is_some_and(|target| self.names(&target, group))
                })
        })
    }

    fn alias_targets(
        &self,
        file: usize,
        site: &Site,
        prefix: &[String],
    ) -> Vec<Option<Namespace<'_>>> {
        let Some((name, tail)) = prefix.split_first() else {
            return Vec::new();
        };
        let facts = self.imports(file, site, name, true, false);
        let mut definite = false;
        let mut targets: Vec<_> = facts
            .map(|fact| {
                definite |= !fact.conditional;
                let mut target = fact.source?.to_vec();
                target.extend_from_slice(tail);
                self.qualify(file, fact.site, &target)
            })
            .collect();
        if !definite && !targets.is_empty() {
            targets.push(None);
        }
        targets
    }

    fn module_bindings<'a>(
        &'a self,
        module: &'a Namespace<'_>,
        name: &'a str,
        values: bool,
    ) -> impl Iterator<Item = (usize, Import<'a>, bool)> {
        self.events()
            .filter_map(move |(file, site, event)| match event {
                Event::PathImport {
                    name: imported,
                    source,
                    block: None,
                    type_only,
                    conditional,
                    quoted,
                } if (imported == name || imported == "*")
                    && (!values || !type_only)
                    && self.names(module, &self.group(file, &site.inline)) =>
                {
                    Some((
                        file,
                        Import {
                            site,
                            source: source.as_deref(),
                            block: None,
                            conditional: *conditional || quoted.is_some(),
                            quoted: quoted.as_deref(),
                        },
                        imported == "*",
                    ))
                }
                _ => None,
            })
    }

    fn scope_may_supply(
        &self,
        module: &Namespace<'_>,
        name: &str,
        values: bool,
        constant: bool,
        declared: impl Fn(&Namespace<'_>, &str) -> Option<bool>,
        competes: impl Fn(&Namespace<'_>, &str) -> bool,
    ) -> bool {
        let mut pending = vec![(module.clone(), name.to_owned())];
        let mut seen = BTreeSet::new();
        while let Some((module, name)) = pending.pop() {
            if !seen.insert((module.clone(), name.clone())) {
                continue;
            }
            if let Some(definite) = declared(&module, &name) {
                if competes(&module, &name) {
                    return true;
                }
                if definite {
                    continue;
                }
            }
            if constant && (!self.knows_module(&module) || self.opaque_export(&module, &name)) {
                return true;
            }
            let bindings: Vec<_> = self.module_bindings(&module, &name, values).collect();
            let named = bindings
                .iter()
                .any(|(_, fact, glob)| !glob && !fact.conditional);
            for (file, fact, glob) in bindings {
                if named && glob {
                    continue;
                }
                let Some(source) = fact.source else {
                    return true;
                };
                let (prefix, target_name) = if glob {
                    (source, name.as_str())
                } else if let Some((last, prefix)) = source.split_last() {
                    (prefix, last.as_str())
                } else {
                    return true;
                };
                let Some(target) = self.qualify(file, fact.site, prefix) else {
                    return true;
                };
                pending.push((target, target_name.to_owned()));
            }
        }
        false
    }

    fn module_may_export_helper(
        &self,
        module: &Namespace<'_>,
        name: &str,
        namespace: &Namespace<'_>,
    ) -> bool {
        self.scope_may_supply(
            module,
            name,
            true,
            false,
            |group, name| self.function_presence(group, name),
            |group, binding| self.names(group, namespace) && binding == name,
        )
    }

    fn qualify(&self, file: usize, site: &Site, prefix: &[String]) -> Option<Namespace<'_>> {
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
        let group = self.group(file, &site.inline);
        Some(Namespace {
            root: group.root,
            path: path_group(&group.path, prefix)?,
        })
    }

    fn helper_namespace(&self, file: usize, function: &Function) -> Option<Namespace<'_>> {
        if function.associated {
            self.qualify(file, &function.site, function.site.impl_owner.as_deref()?)
        } else {
            Some(self.group(file, &function.site.inline))
        }
    }

    fn knows_module(&self, namespace: &Namespace<'_>) -> bool {
        let contains = |root| {
            self.module_names
                .get(root)
                .is_some_and(|paths| paths.contains(&namespace.path))
        };
        contains(namespace.root) || (self.sees_root(namespace.root, "mod.rs") && contains("mod.rs"))
    }

    fn function_presence(&self, namespace: &Namespace<'_>, name: &str) -> Option<bool> {
        self.files
            .iter()
            .enumerate()
            .flat_map(|(file, source)| {
                source.functions.iter().filter_map(move |function| {
                    (!function.local
                        && function.name == name
                        && self
                            .helper_namespace(file, function)
                            .is_some_and(|scope| self.names(namespace, &scope)))
                    .then_some(!function.conditional)
                })
            })
            .max()
    }

    fn declares_function(&self, namespace: &Namespace<'_>, name: &str) -> bool {
        self.function_presence(namespace, name) == Some(true)
    }

    fn opaque_export(&self, namespace: &Namespace<'_>, name: &str) -> bool {
        self.events().any(|(file, site, event)| {
            matches!(event, Event::Opaque { constants, words, item, block: None, .. }
                if constants.contains(name) || *item && words.contains(name))
                && self.names(namespace, &self.group(file, &site.inline))
        })
    }

    fn constant_glob(
        &self,
        file: usize,
        site: &Site,
        name: &str,
        here: bool,
        target: &Namespace<'_>,
    ) -> bool {
        self.imports(file, site, "*", true, true)
            .filter(|fact| !here || fact.block.is_some())
            .any(|fact| {
                fact.source
                    .and_then(|path| self.qualify(file, fact.site, path))
                    .is_none_or(|module| {
                        self.scope_may_supply(
                            &module,
                            name,
                            true,
                            true,
                            |scope, binding| {
                                self.events()
                                    .filter_map(|(file, at, event)| match event {
                                        Event::Const {
                                            name,
                                            conditional,
                                            local: false,
                                            ..
                                        } if name == binding
                                            && self.names(scope, &self.group(file, &at.inline)) =>
                                        {
                                            Some(!conditional)
                                        }
                                        _ => None,
                                    })
                                    .max()
                            },
                            |scope, binding| !self.names(scope, target) || binding != name,
                        )
                    })
            })
    }

    fn within_scope(&self, file: usize, outer: ScopeId, mut inner: Option<ScopeId>) -> bool {
        while let Some(scope) = inner {
            if scope == outer {
                return true;
            }
            inner = self.files[file].scope_parents[scope.0];
        }
        false
    }

    fn opaque_bindings<'s>(
        &'s self,
        file: usize,
        site: &'s Site,
        name: &'s str,
        prefix: &'s [String],
        declaration: Option<ScopeId>,
    ) -> impl Iterator<Item = (&'s Site, &'s str)> {
        let facts = &self.files[file].found;
        facts.iter().filter_map(move |(at, event)| {
            let Event::Opaque {
                name: origin,
                constants,
                qualifiers,
                words,
                item,
                definition,
                block,
                ..
            } = event
            else {
                return None;
            };
            let could_bind = if prefix.is_empty() {
                constants.contains(name) || *item && words.contains(name)
            } else {
                relative_head(prefix).is_some_and(|head| qualifiers.contains(head))
            };
            if !could_bind || self.pruned[file][at.owner] {
                return None;
            }
            let covers = |scope| match (scope, declaration) {
                (Some(scope), Some(declared)) => {
                    self.within_scope(file, scope, site.scope) && scope > declared
                }
                (Some(scope), None) => self.within_scope(file, scope, site.scope),
                (None, Some(_)) => false,
                (None, None) => true,
            };
            let applies = if *definition {
                facts.iter().any(|(invocation, fact)| {
                    matches!(fact, Event::MacroInvocation { name, block: scope }
                        if name == origin && covers(*scope))
                        && invocation.inline == site.inline
                        && invocation.inline.starts_with(&at.inline)
                        && invocation.ordinal > at.ordinal
                        && block
                            .is_none_or(|scope| self.within_scope(file, scope, invocation.scope))
                        && !self.pruned[file][invocation.owner]
                })
            } else {
                block.is_some() && at.inline == site.inline && covers(*block)
            };
            applies.then_some((at, origin.as_str()))
        })
    }

    fn declares_type(&self, module: &Namespace<'_>, name: &str) -> bool {
        self.knows_module(&Namespace {
            root: module.root,
            path: format!("{}{name}/", module.path),
        }) || self.events().any(|(file, site, event)| {
            matches!(event, Event::TypeDeclaration(declared) if declared == name)
                && self.names(module, &self.group(file, &site.inline))
        })
    }

    fn scoped_relative_glob(&self, file: usize, site: &Site, prefix: &[String]) -> bool {
        let Some(head) = relative_head(prefix) else {
            return false;
        };
        let caller = self.group(file, &site.inline);
        self.imports(file, site, "*", true, false)
            .filter(|fact| fact.block.is_some())
            .any(|fact| {
                fact.source
                    .and_then(|path| self.qualify(file, fact.site, path))
                    .is_none_or(|module| {
                        !self.knows_module(&module)
                            || self.scope_may_supply(
                                &module,
                                head,
                                false,
                                false,
                                |scope, name| self.declares_type(scope, name).then_some(true),
                                |scope, name| !self.names(scope, &caller) || name != head,
                            )
                    })
            })
    }

    fn diagnostic(&self, file: usize, site: &Site, message: &str) -> String {
        format!("{}:{}: {message}", self.files[file].path, site.place)
    }
}

type Helper = (usize, usize, usize);

struct ConstantCandidate<'a> {
    rank: usize,
    here: bool,
    module: Namespace<'a>,
    value: &'a Option<String>,
    conditional: bool,
    file: usize,
}

struct Solver<'a> {
    corpus: &'a Corpus,
    report: Report,
    pending: Vec<Helper>,
    helpers: BTreeSet<Helper>,
}

impl<'a> Solver<'a> {
    fn new(corpus: &'a Corpus) -> Self {
        Self {
            corpus,
            report: Report::default(),
            pending: Vec::new(),
            helpers: BTreeSet::new(),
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
                Value::Constant(read) => {
                    if self.block_constant_obstructed(file, read) {
                        continue;
                    }
                    match &read.binding {
                        Some(bound) if !bound.changed.load(Relaxed) => pending.push(&bound.value),
                        Some(_) => self.error(file, site, "rule binding can be changed"),
                        None => self.constant(file, site, read),
                    }
                }
                Value::Parameter(id, arg) => self.helper(file, site, *id, *arg),
                Value::Unbound(name, function) => self.forward(file, site, *function, name),
                Value::Branches(rules) => pending.extend(rules.iter()),
                Value::Binding(bound) if !bound.changed.load(Relaxed) => pending.push(&bound.value),
                Value::Binding(_) => self.error(file, site, "rule binding can be changed"),
                Value::Diverges => {}
                Value::Unknown(reason) => self.error(file, site, reason),
            }
        }
    }

    fn block_constant_obstructed(&mut self, file: usize, read: &ConstantRead) -> bool {
        let Some((name, prefix)) = read.path.split_last() else {
            return false;
        };
        let declaration = read.binding.as_ref().and_then(|bound| bound.declaration);
        if let Some(declaration) = declaration
            && [name.as_str(), "*"].into_iter().any(|binding| {
                self.corpus
                    .imports(file, &read.site, binding, true, true)
                    .any(|fact| fact.block.is_some_and(|scope| scope > declaration))
            })
        {
            self.error(
                file,
                &read.site,
                &format!("cannot resolve imported rule constant {name}"),
            );
            return true;
        }
        let mut blocked = false;
        for (at, origin) in self
            .corpus
            .opaque_bindings(file, &read.site, name, prefix, declaration)
        {
            self.error(
                file,
                at,
                &format!("opaque {origin} can declare rule constant {name}"),
            );
            blocked = true;
        }
        blocked
    }

    fn constant(&mut self, file: usize, consumer: &Site, read: &ConstantRead) {
        let site = &read.site;
        let path = &read.path;
        let (name, prefix) = path.split_last().expect("a constant path has a name");
        let group = self.corpus.group(file, &site.inline);
        if self.corpus.scoped_relative_glob(file, site, prefix) {
            return self.error(
                file,
                consumer,
                &format!("cannot resolve glob-imported rule constant {name}"),
            );
        }
        let qualified = if prefix.is_empty() {
            None
        } else if let Some(target) = self.corpus.qualify(file, site, prefix) {
            Some(target)
        } else {
            return self.error(
                file,
                consumer,
                &format!("cannot resolve rule constant path {}", path.join("::")),
            );
        };
        let imported = prefix.is_empty()
            && self
                .corpus
                .imports(file, site, name, true, true)
                .next()
                .is_some();
        if imported
            && let Some((at, origin)) = self
                .corpus
                .imports(file, site, name, true, true)
                .find_map(|fact| Some((fact.site, fact.quoted?)))
        {
            return self.error(
                file,
                at,
                &format!("opaque {origin} can declare rule constant {name}"),
            );
        }
        let mut matches = Vec::new();
        let mut hidden = Vec::new();
        for (other, at, event) in self.corpus.events() {
            match event {
                Event::Const {
                    name: declared,
                    value,
                    local: false,
                    conditional,
                    ..
                } if declared == name => {
                    let target = self.corpus.group(other, &at.inline);
                    if qualified
                        .as_ref()
                        .is_none_or(|group| self.corpus.names(group, &target))
                    {
                        let rank = if qualified.is_some() {
                            usize::from(other != file)
                        } else if other == file && target == group {
                            0
                        } else if other == file && !imported && group.path.starts_with(&target.path)
                        {
                            group.path.len().saturating_sub(target.path.len())
                        } else {
                            usize::MAX
                        };
                        matches.push(ConstantCandidate {
                            rank,
                            here: other == file && target == group,
                            module: target,
                            value,
                            conditional: *conditional,
                            file: other,
                        });
                    }
                }
                Event::Opaque {
                    name: macro_name,
                    constants,
                    words,
                    item,
                    block: None,
                    ..
                } => {
                    let ancestor =
                        prefix.is_empty() && other == file && site.inline.starts_with(&at.inline);
                    if constants.contains(name) || *item && ancestor && words.contains(name) {
                        hidden.push((other, at, macro_name));
                    }
                }
                _ => {}
            }
        }
        matches.sort_unstable_by_key(|candidate| candidate.rank);
        let unique = matches
            .first()
            .filter(|first| matches.get(1).is_none_or(|other| other.rank != first.rank));
        let mut obstructed = false;
        for (other, at, macro_name) in hidden {
            let protected = unique.is_some_and(|candidate| {
                !candidate.conditional
                    && (candidate.here
                        || (other == file
                            && candidate.file == file
                            && candidate.module == self.corpus.group(other, &at.inline)))
            });
            if !protected {
                self.error(
                    other,
                    at,
                    &format!("opaque {macro_name} can declare rule constant {name}"),
                );
                obstructed = true;
            }
        }
        if obstructed {
            return;
        }
        match matches.as_slice() {
            [] => self.error(file, consumer, &format!("no string constant {name}")),
            [first, second, ..] if first.rank == second.rank => {
                self.error(file, consumer, &format!("ambiguous rule constant {name}"))
            }
            [
                ConstantCandidate {
                    conditional: true, ..
                },
                ..,
            ] => {
                self.error(file, consumer, &format!("conditional rule constant {name}"));
            }
            [
                ConstantCandidate {
                    here,
                    module: target,
                    value: Some(_),
                    ..
                },
                ..,
            ] if imported
                && (*here
                    || matches.len() > 1
                    || !self.corpus.import_matches(file, site, name, target)) =>
            {
                self.error(
                    file,
                    consumer,
                    &format!("cannot resolve imported rule constant {name}"),
                );
            }
            [
                ConstantCandidate {
                    here,
                    module: target,
                    ..
                },
                ..,
            ] if prefix.is_empty()
                && !imported
                && self.corpus.constant_glob(file, site, name, *here, target) =>
            {
                self.error(
                    file,
                    consumer,
                    &format!("cannot resolve glob-imported rule constant {name}"),
                );
            }
            [
                ConstantCandidate {
                    value: Some(value), ..
                },
                ..,
            ] => {
                self.report.rules.insert(value.clone());
            }
            [ConstantCandidate { value: None, .. }, ..] => self.error(
                file,
                consumer,
                &format!("unsupported initializer for {name}"),
            ),
        }
    }

    fn forward(&mut self, file: usize, site: &Site, id: Option<usize>, name: &str) {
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
        if !self.report.forwarded.insert(at) {
            return;
        }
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
            let file_label = &self.corpus.modules[&self.corpus.files[file].path];
            let label = format!(
                "{file_label}{}",
                modules::display_path(&function.site.inline)
            );
            self.report
                .helpers
                .insert((label, function.name.clone(), arg, function.method));
            self.pending.push(helper);
        }
    }

    fn bare_helper_binding(
        &mut self,
        file: usize,
        site: &Site,
        name: &str,
        expected: &Namespace<'_>,
        declaration: Option<ScopeId>,
        in_group: bool,
    ) -> bool {
        let caller = self.corpus.group(file, &site.inline);
        if !self.corpus.sees_root(caller.root, expected.root) {
            return false;
        }
        if let Some((at, origin)) = self
            .corpus
            .opaque_bindings(file, site, name, &[], declaration)
            .next()
        {
            if in_group {
                self.error(
                    file,
                    at,
                    &format!("opaque {origin} can shadow helper {name}"),
                );
            }
            return false;
        }
        let closer_binding = |scope: Option<ScopeId>| {
            declaration.is_none_or(|outer| scope.is_some_and(|scope| scope > outer))
        };
        let mut imports = self
            .corpus
            .imports(file, site, name, true, true)
            .filter(|fact| closer_binding(fact.block))
            .peekable();
        if imports.peek().is_some() {
            let mut selected = false;
            let mut unrelated = false;
            let mut unknown = false;
            let mut definite = false;
            for fact in imports {
                definite |= !fact.conditional;
                let target = fact
                    .source
                    .and_then(<[_]>::split_last)
                    .and_then(|(last, prefix)| {
                        self.corpus
                            .qualify(file, fact.site, prefix)
                            .map(|scope| (scope, last))
                    });
                match target {
                    Some((scope, last))
                        if declaration.is_none()
                            && last == name
                            && self.corpus.names(&scope, expected) =>
                    {
                        selected = true
                    }
                    Some((scope, last)) if self.corpus.declares_function(&scope, last) => {
                        unrelated = true;
                    }
                    _ => unknown = true,
                }
            }
            if definite && selected && !unrelated && !unknown {
                return true;
            }
            if selected || (in_group && (unknown || !definite)) {
                self.error(
                    file,
                    site,
                    &format!("cannot resolve imported helper {name}"),
                );
            }
            return false;
        }
        if !in_group {
            return false;
        }
        if declaration.is_none()
            && !self.corpus.names(&caller, expected)
            && self.corpus.declares_function(&caller, name)
        {
            return false;
        }
        if self
            .corpus
            .imports(file, site, "*", true, true)
            .filter(|fact| fact.block.is_some() && closer_binding(fact.block))
            .any(|fact| {
                fact.source
                    .and_then(|path| self.corpus.qualify(file, fact.site, path))
                    .is_none_or(|module| {
                        !self.corpus.knows_module(&module)
                            || self.corpus.scope_may_supply(
                                &module,
                                name,
                                true,
                                false,
                                |scope, name| self.corpus.function_presence(scope, name),
                                |scope, binding| {
                                    declaration.is_some()
                                        || !self.corpus.names(scope, expected)
                                        || binding != name
                                },
                            )
                    })
            })
        {
            self.error(
                file,
                site,
                &format!("cannot resolve glob-imported helper {name}"),
            );
            return false;
        }
        true
    }

    fn helper_calls(&mut self, (owner, id, arg): Helper) {
        let function = &self.corpus.files[owner].functions[id];
        let group = self.corpus.group(owner, &function.site.inline);
        let namespace = self.corpus.helper_namespace(owner, function);
        let ambiguous = namespace.as_ref().is_some_and(|namespace| {
            self.corpus.files.iter().enumerate().any(|(file, source)| {
                source
                    .functions
                    .iter()
                    .enumerate()
                    .any(|(other, candidate)| {
                        (file, other) != (owner, id)
                            && !candidate.local
                            && !self.corpus.pruned[file][candidate.site.owner]
                            && candidate.name == function.name
                            && self.corpus.helper_namespace(file, candidate).as_ref()
                                == Some(namespace)
                    })
            })
        });
        for (file, site, event) in self.corpus.events() {
            let caller = self.corpus.group(file, &site.inline);
            let in_group = self.corpus.sees_root(caller.root, group.root)
                && caller.path.starts_with(&group.path);
            let (path, local, call) = match event {
                Event::Call(call) if !call.shadowed => (&call.path, call.local, Some(call)),
                Event::Reference(path, local) => (path, *local, None),
                Event::Opaque { name, words, .. } if in_group && words.contains(&function.name) => {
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
            let method = call.is_some_and(|call| call.method);
            let matches = if let Some(local) = local {
                file == owner
                    && local == id
                    && (function.block.is_none()
                        || self.bare_helper_binding(file, site, last, &group, function.block, true))
            } else if function.local {
                false
            } else if prefix.is_empty() {
                if method {
                    in_group && function.method
                } else {
                    !function.associated
                        && self.bare_helper_binding(file, site, last, &group, None, in_group)
                }
            } else {
                if !self.corpus.sees_root(caller.root, group.root) {
                    continue;
                }
                if let Some((at, origin)) = self
                    .corpus
                    .opaque_bindings(file, site, last, prefix, None)
                    .next()
                {
                    self.error(
                        file,
                        at,
                        &format!("opaque {origin} can shadow helper path {}", path.join("::")),
                    );
                    continue;
                }
                if self.corpus.scoped_relative_glob(file, site, prefix) {
                    if in_group
                        || namespace
                            .as_ref()
                            .is_some_and(|space| shares_suffix(&space.path, prefix))
                    {
                        self.error(
                            file,
                            site,
                            &format!(
                                "cannot resolve glob-imported helper path {}",
                                path.join("::")
                            ),
                        );
                    }
                    continue;
                }
                if let Some(head) = relative_head(prefix)
                    && (in_group
                        || namespace
                            .as_ref()
                            .is_some_and(|space| shares_suffix(&space.path, prefix)))
                    && let Some((at, origin)) = self
                        .corpus
                        .imports(file, site, head, true, false)
                        .find_map(|fact| Some((fact.site, fact.quoted?)))
                {
                    self.error(
                        file,
                        at,
                        &format!("opaque {origin} can shadow helper path {}", path.join("::")),
                    );
                    continue;
                }
                let target = self.corpus.qualify(file, site, prefix);
                match (target.as_ref(), namespace.as_ref()) {
                    (Some(target), Some(expected)) if self.corpus.names(target, expected) => {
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
                        if namespace.as_ref().is_some_and(|namespace| {
                            aliases.iter().flatten().any(|module| {
                                self.corpus.names(module, namespace)
                                    || self
                                        .corpus
                                        .module_may_export_helper(module, last, namespace)
                            })
                        }) {
                            let reason = if function.method && call.is_some() {
                                format!("{last} used as a qualified method call")
                            } else {
                                format!("cannot resolve helper path {}", path.join("::"))
                            };
                            self.error(file, site, &reason);
                        } else if ordinary
                            && (aliases.is_empty() || aliases.iter().any(Option::is_none))
                            && target
                                .as_ref()
                                .is_none_or(|target| !self.corpus.knows_module(target))
                            && (namespace
                                .as_ref()
                                .is_some_and(|namespace| shares_suffix(&namespace.path, prefix))
                                || (in_group && self.corpus.imported(file, site, &prefix[0], true)))
                        {
                            self.error(
                                file,
                                site,
                                &format!("cannot resolve helper path {}", path.join("::")),
                            );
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
                    if call.generic {
                        self.error(
                            file,
                            site,
                            &format!("{name} uses explicit generic arguments"),
                        );
                    } else if let Some(value) = call.args.get(arg) {
                        if call.args.len() < function.min_arity || call.min_arity > function.arity {
                            let expected = if function.min_arity == function.arity {
                                function.arity.to_string()
                            } else {
                                format!("{}..={}", function.min_arity, function.arity)
                            };
                            self.error(file, site, &format!("{name} expects {expected} arguments"));
                        } else {
                            self.resolve(file, site, value);
                        }
                    } else {
                        self.error(file, site, &format!("{name} without its rule argument"));
                    }
                }
                None => self.error(file, site, &format!("{last} used other than as a call")),
            }
        }
    }
}

fn relative_head(prefix: &[String]) -> Option<&str> {
    prefix
        .first()
        .map(String::as_str)
        .filter(|name| !matches!(*name, "" | "crate" | "self" | "super" | "Self"))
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
