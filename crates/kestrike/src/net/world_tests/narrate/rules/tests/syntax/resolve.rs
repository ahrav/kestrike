//! Rule attribution across the scanned files.
//!
//! Pruning a declaration can reduce another candidate's name count to one.

use super::super::{FORWARDS, Forward};
use super::*;
use std::sync::atomic::Ordering::Relaxed;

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
    guarded: Vec<String>,
}

impl Corpus {
    pub(in super::super) fn new(sources: &[(String, String)], prune: bool) -> Self {
        let files: Vec<_> = sources
            .iter()
            .map(|(path, text)| index::parse(path, text))
            .collect();
        let mut module_errors = Vec::new();
        let modules = modules::map(
            files
                .iter()
                .map(|file| (file.path.as_str(), file.modules.as_slice())),
            &mut module_errors,
        );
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
            pruned: files
                .iter()
                .map(|file| vec![false; file.owners.len()])
                .collect(),
            files,
            modules,
            module_errors,
            guarded,
        };
        if prune {
            corpus.prune();
        }
        corpus
    }

    fn group(&self, file: usize, inline: &str) -> String {
        format!("{}{inline}", self.modules[&self.files[file].path])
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
        Solver::new(self).scan()
    }

    pub(in super::super) fn catalog_constants(
        &self,
        path: &str,
    ) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        for (file, site, event) in self
            .events()
            .filter(|(file, _, _)| self.files[*file].path == path)
        {
            match event {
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
        self.events()
            .filter(|(file, _, _)| path(&self.files[*file].path))
            .any(|(_, _, event)| match event {
                Event::Text(literal) => literal == text,
                Event::HistoryName(name) => constants
                    .iter()
                    .any(|(constant, value)| name == constant && value == text),
                _ => false,
            })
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
}

impl<'a> Solver<'a> {
    fn new(corpus: &'a Corpus) -> Self {
        Self {
            corpus,
            report: Report {
                failures: corpus.module_errors.clone(),
                ..Report::default()
            },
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
                    name, words, sink, ..
                } if *sink
                    || words.contains("Failure")
                        && (words.contains("Violation") || words.contains("type"))
                    || words.contains("mod") && words.contains("path") =>
                {
                    self.error(
                        file,
                        site,
                        &format!("opaque {name} can hide a rule sink or module declaration"),
                    );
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
                Value::Constant(path) => self.constant(file, site, path, false),
                Value::Parameter(id, arg) => self.helper(file, site, *id, *arg),
                Value::Unbound(name, function) => self.forward(file, site, *function, name),
                Value::Branches(rules) => pending.extend(rules.iter()),
                Value::Binding(bound) if !bound.changed.load(Relaxed) => pending.push(&bound.value),
                Value::Binding(_) => self.error(file, site, "rule binding can be changed"),
                Value::Diverges => {}
                Value::Unknown(reason) => self.error(file, site, reason),
                Value::Declared(name) => {
                    self.constant(file, site, std::slice::from_ref(name), true)
                }
            }
        }
    }

    fn constant(&mut self, file: usize, site: &Site, path: &[String], declared: bool) {
        let name = path.last().expect("a constant path has a name");
        let group = self.corpus.group(file, &site.inline);
        let mut matches = Vec::new();
        let mut hidden = Vec::new();
        let mut guarded = Vec::new();
        for (other, at, event) in self.corpus.events() {
            match event {
                Event::Const {
                    name: declared,
                    value,
                    local: false,
                    ..
                } if declared == name => {
                    let target = self.corpus.group(other, &at.inline);
                    if path.len() == 1 || path_group_matches(&group, path, &target) {
                        if self.corpus.guarded(other) {
                            guarded.push((other, at));
                        }
                        let rank = if target == group {
                            0
                        } else if group.starts_with(&target) {
                            group.len() - target.len()
                        } else {
                            usize::MAX
                        };
                        matches.push(((rank, rank == 0 && other != file), value));
                    }
                }
                Event::Opaque {
                    name: macro_name,
                    constants,
                    words,
                    item,
                    block,
                    ..
                } => {
                    let local = path.len() == 1 && other == file && at.inline == site.inline;
                    let shadows = local
                        && block.is_some_and(|(start, end)| (start..=end).contains(&site.place));
                    if constants.contains(name)
                        || *item && local && (block.is_none() || shadows) && words.contains(name)
                    {
                        hidden.push((other, at, macro_name, shadows));
                    }
                }
                _ => {}
            }
        }
        matches.sort_unstable_by_key(|(rank, _)| *rank);
        let here = (0, false);
        // An opaque macro in the same inline module can declare the rule constant's name even
        // when `here` has a unique match.
        let beside = hidden.iter().any(|(other, at, ..)| {
            *other == file
                && !at.inline.is_empty()
                && self.corpus.group(*other, &at.inline) == group
        });
        let selected_here = !beside
            && matches.first().is_some_and(|(rank, _)| *rank == here)
            && matches.get(1).is_none_or(|(rank, _)| *rank != here);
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
                self.error(file, site, MACRO_CONSTANT);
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
            && guards
                .iter()
                .any(|module| path_group_matches(&group, path, module))
        {
            return self.error(file, site, GUARDED);
        }
        match matches.as_slice() {
            [] => self.error(file, site, &format!("no string constant {name}")),
            [(first, _), (second, _), ..] if first == second => {
                self.error(file, site, &format!("ambiguous rule constant {name}"))
            }
            [(_, Some(value)), ..] => {
                self.report.rules.insert(value.clone());
            }
            [(_, None), ..] => {
                self.error(file, site, &format!("unsupported initializer for {name}"))
            }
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
        for (file, site, event) in self.corpus.events() {
            let source = &self.corpus.files[file];
            let in_group = self.corpus.modules[&source.path].starts_with(&group)
                || (file == owner && site.inline.starts_with(&function.site.inline));
            let is_target = |path: &[String], local| {
                if path.last() != Some(&function.name) {
                    return false;
                }
                if let Some(local) = local {
                    return file == owner && local == id;
                }
                if function.local {
                    return false;
                }
                if path.len() == 1 {
                    return in_group;
                }
                in_group && function.method
                    || path_group_matches(&self.corpus.group(file, &site.inline), path, &group)
            };
            match event {
                Event::Call(call) if !call.shadowed && is_target(&call.path, call.local) => {
                    let name = &function.name;
                    if let Some(hiding) = call.undetermined {
                        self.error(file, site, &format!("{name} may name {hiding}"));
                        continue;
                    }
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
                    } else if call.args.get(arg).is_none() {
                        self.error(file, site, &format!("{name} without its rule argument"));
                    } else if call.args.len() != function.arity {
                        self.error(
                            file,
                            site,
                            &format!("{name} expects {} arguments", function.arity),
                        );
                    } else {
                        // A rule parameter's index is below its function's
                        // arity, and this call passes that many arguments.
                        self.resolve(file, site, &call.args[arg]);
                    }
                }
                Event::Reference(path, local) if is_target(path, *local) => {
                    self.error(
                        file,
                        site,
                        &format!("{} used other than as a call", function.name),
                    );
                }
                Event::Opaque { name, words, .. } if in_group && words.contains(&function.name) => {
                    self.error(
                        file,
                        site,
                        &format!("opaque {name} can call helper {}", function.name),
                    );
                }
                _ => {}
            }
        }
    }
}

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
            // Relative paths match group segments by module name, the part
            // ahead of a block module's `@` offset.
            let name = prefix.collect::<Vec<_>>().join("/");
            let target: String = target
                .split_terminator('/')
                .map(|segment| {
                    let module = segment
                        .split_once('@')
                        .map_or(segment, |(module, _)| module);
                    format!("{module}/")
                })
                .collect();
            return target == format!("{name}/") || target.ends_with(&format!("/{name}/"));
        }
    }
    base.extend(prefix);
    target.split_terminator('/').eq(base)
}
