//! The cases hold the three measuring tools of the device kind `io2-served`, and the directory of the hosted
//! adapter, to the files that the kind's workload file lists under `inputs`. They read the list through the
//! workload reader, from the workload file that [`WORKLOAD`] alone names below the top of the checkout they
//! run in. They read the paths of the list and compare no row's digest with its file. [`scan`] opens no
//! file: of the tools crate's other sources it asks only whether a file stands at a path.
//!
//! Of the adapter's directory, [`ADAPTER`], the cases read the name and the kind of each entry at every
//! depth and hold the regular files to the paths of the list, both ways; [`adapter_held`] states what
//! passes. Ahead of that walk they look at each directory on the way from the checkout's top down to
//! [`ADAPTER`], through no link, and refuse a tree in which one of them is a link or no directory, or
//! cannot be looked at, by that path's own name; [`standing`] states it. An entry that is neither a regular
//! file nor a directory, a link among them, is refused by its own name, and the comparison asks its reader
//! for no such entry. Of a regular file of that directory that has a row and is no test file they search
//! each line for the texts `fixture` and `_tests`, compare the line ahead of it, without the blanks at its
//! ends, with the text `#[cfg(test)]`, and read nothing else of its text; that rule reads no other file of
//! the list. They leave out what the adapter's files name: those files name the cache library, which the
//! list leaves out, so [`scan`] is not turned on them. [`adapter_present`] holds the directory and the list
//! to a floor: the root of the end-to-end program, which [`MANIFEST`] names, is a regular file of the
//! directory and has a row. The checkout's case takes the refusals of both from [`adapter_refusals`], which
//! walks the directory once for the two, and calls neither of the two itself. The checkout's case reads
//! its list ahead of the walk: a workload file that does not read, or that the workload reader does not
//! take, ends the case in a panic, ahead of the line on a link.
//!
//! [`scan`] states what a file passes. Of the names that reach other code it judges each `use`, each path
//! written with `::`, each module's declaration, each `extern crate`, the word `super` in a root and the
//! names of [`LOADERS`]. Code that a text reaches by none of these passes the scan: a method whose `impl`
//! stands in a file outside the list, a macro called by its bare name, the loaders aside, a function of an
//! `extern` block. So do a full path into another crate outside a `use`, an item that a listed module
//! re-exports from a file the list lacks, a declaration or a path that a macro's expansion writes, a
//! visibility that the macro is given among them, and a `path` attribute in a file outside the three
//! directories that names a `_tests.rs` file inside them. The scan evaluates no `cfg`: a module that a text
//! declares under a false one still opens a `use`, and of the `cfg` on a module of a `_tests.rs` file it
//! reads the words alone.
//!
//! The cases pass only where the tools, the adapter's directory, the workload list and the manifest below
//! one top agree. They take each by its name below that top, [`top`], which the system resolves from the
//! tools crate's path and `../..`. Each case that reads the checkout takes the inputs that it uses below
//! that one top, and no case refuses a name of that path that is a link. Three things are assumed and not
//! looked at. The workload file and the
//! manifest are regular files of that tree. The directories that hold the workload file are that tree's
//! own. The tree stands still while a case runs. Where the name of one of the two files, or of a directory
//! above the workload file, is a link, or an entry is replaced under a case, the cases read through it
//! with nothing to tell of it. An entry of the adapter's directory has a name in UTF-8, and another name
//! ends the case in a panic. The cases read no record of a build and hold no row's digest against its
//! file. No case counts the walks of [`adapter_refusals`]: the case whose reader moves a directory aside
//! holds the floor to the entries of the walk that was made ahead of the move. The case on a place that
//! cannot be looked at
//! holds one error of the system, that of a path that does not stand, in the English words of the C
//! library.
//!
//! One name of another crate is admitted, in one file: [`ADMITTED`]. The scan takes the name and reads nothing
//! behind it. The lock of the commit that the tools are built at selects the crate, and the order of a counted
//! run pins the built tool by its digest; the run's record does not carry that digest. The scan checks
//! none of this.
//!
//! The scan looks at each entry of a file's token table a fixed number of times. It reads a path up to
//! [`NAMES_MAX`] names of [`NAME_MAX_BYTES`] bytes and takes one such path for a name that a `use` binds, so
//! its work grows with the text and not with the square of it.
//!
//! The cases are compiled on Linux, where a file's name is matched by its bytes: on a file system that folds
//! case, a type's name would be found as the file of a module.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::measure::workload::Workload;
use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind};

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

/// The workload file of the kind whose tools the cases hold, from the top of the checkout.
const WORKLOAD: &str = "verification/measurement/targets/workload-io2-served.json";

/// The tools crate's sources, from the top of the checkout.
const SOURCES: &str = "crates/kestrike-tools/src";

/// The three tool directories under `tools/` of [`SOURCES`].
const TOOLS: [&str; 3] = ["measure_drive", "measure_pair", "measure_raw_pair"];

/// The directory of the hosted adapter, from the top of the checkout.
const ADAPTER: &str = "crates/kestrike/benches/end_to_end";

/// The manifest of the cache crate, from the top of the checkout, and the name of its `bin` table whose
/// `path` is the root of the end-to-end program.
const MANIFEST: &str = "crates/kestrike/Cargo.toml";
const PROGRAM: &str = "kestrike-end-to-end";

/// The one file, under `tools/` of [`SOURCES`], whose `use` opens with the name of another crate, and that
/// name. No other file's `use` opens with it, and this file's `use` opens with no other crate.
const ADMITTED: (&str, &str) = ("measure_drive/command.rs", "sha2");

/// For each tool directory one of its files, a path that a case plants ahead of that file's text, and the
/// file of that path under [`SOURCES`], which the cases take out of their list.
const UNLISTED: [(&str, &str, &str); 3] = [
    ("measure_drive/stand_in.rs", "crate::args", "args.rs"),
    (
        "measure_pair/rows.rs",
        "crate::hit_gate::generator",
        "hit_gate/generator.rs",
    ),
    ("measure_raw_pair/derive.rs", "crate::git", "git.rs"),
];

/// The names a `use` opens with, beside a module the file itself declares.
const ROOTS: [&str; 5] = ["std", "core", "self", "super", "crate"];

/// The names no file holds: each loads a file by a path the scan does not read.
const LOADERS: [&str; 3] = ["include", "include_str", "include_bytes"];

/// The most names of a path the scan reads, and the most bytes of one of them. A path past either is
/// refused.
const NAMES_MAX: usize = 16;
const NAME_MAX_BYTES: usize = 64;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The paths under `inputs` of the workload file of the checkout at `top`.
fn listed(top: &Path) -> BTreeSet<String> {
    let bytes = fs::read(top.join(WORKLOAD)).expect("the workload file reads");
    let workload = Workload::read(&bytes).expect("the workload reader takes the workload file");
    let paths = workload.inputs().iter();
    paths.map(|input| input.path().to_owned()).collect()
}

/// The list of the checkout at `top` without the files that the cases plant as unlisted, those of
/// [`UNLISTED`] and the crate's root, so that a path to one of them is refused whatever the workload file
/// lists.
fn listed_without_the_planted(top: &Path) -> BTreeSet<String> {
    let mut listed = listed(top);
    for file in UNLISTED.iter().map(|(_, _, file)| *file).chain(["lib.rs"]) {
        listed.remove(&format!("{SOURCES}/{file}"));
    }
    listed
}

/// Whether `name`, the text of a `path`, names a file of the same directory whose name ends in `_tests.rs`.
fn tests_file(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.';
    name.ends_with("_tests.rs") && name.bytes().all(plain)
}

/// One path of a `use` declaration: its names from the declaration's first, the entry of its last name and
/// the name the declaration binds to it, which `as _` and a path ahead of empty braces leave out.
struct Leaf<'t> {
    at: usize,
    path: Vec<&'t str>,
    bound: Option<&'t str>,
}

struct Scan<'t> {
    text: &'t str,
    entries: &'t [Entry],
    /// The two paths that name the text's own module, under `super` and under `crate`.
    own: [Vec<&'t str>; 2],
    listed: &'t BTreeSet<String>,
    top: &'t Path,
    /// The files outside the list that a refusal names, each named once.
    lacked: BTreeSet<String>,
    /// Each refusal with its line.
    refusals: Vec<(usize, String)>,
}

impl<'t> Scan<'t> {
    fn ident(&self, at: usize) -> bool {
        matches!(
            self.entries.get(at).map(Entry::kind),
            Some(Kind::Ident { .. })
        )
    }

    /// The name or the sign at `at`, a raw name without its `r#`, and no text for another entry or none.
    fn word(&self, at: usize) -> &'t str {
        match self.entries.get(at).map(Entry::kind) {
            Some(Kind::Ident { .. } | Kind::Punct) => {
                self.text[self.entries[at].range()].trim_start_matches("r#")
            }
            _ => "",
        }
    }

    /// Whether the entries at `at` and `to` stand in one group. The table holds no entry for a closing
    /// bracket, so two neighbours of the table that one group holds stand side by side in the text.
    fn joined(&self, at: usize, to: usize) -> bool {
        let group = |at: usize| self.entries.get(at).map(Entry::group);
        group(at).is_some() && group(at) == group(to)
    }

    /// The word directly behind the name or the sign at `at`, in its own group.
    fn behind(&self, at: usize) -> &'t str {
        let next = at + 1;
        if self.joined(at, next) {
            self.word(next)
        } else {
            ""
        }
    }

    /// The word directly ahead of the entry at `at`, in its own group.
    fn ahead(&self, at: usize) -> &'t str {
        match at.checked_sub(1) {
            Some(before) if self.joined(before, at) => self.word(before),
            _ => "",
        }
    }

    fn refuse(&mut self, at: usize, what: &str) {
        let line = self.entries[at].line();
        self.refusals.push((line, format!("line {line}: {what}")));
    }

    /// Whether `path` stands within the two bounds of a path the scan reads.
    fn bounded(path: &[&str]) -> bool {
        path.len() <= NAMES_MAX && path.iter().all(|name| name.len() <= NAME_MAX_BYTES)
    }

    /// The file of the longest module prefix of the path `crate::names`, from the top of the checkout: the
    /// file that stands at [`SOURCES`] under the most of the names, as a module's own file or as its
    /// `mod.rs`, and the crate's root where none stands.
    fn file_of(&self, names: &[&str]) -> String {
        let modules = (1..=names.len())
            .rev()
            .map(|count| names[..count].join("/"));
        let files = modules.flat_map(|module| {
            [
                format!("{SOURCES}/{module}.rs"),
                format!("{SOURCES}/{module}/mod.rs"),
            ]
        });
        let mut files = files.chain([format!("{SOURCES}/lib.rs")]);
        let file = files.find(|file| self.top.join(file).is_file());
        file.expect("the tools crate holds its root")
    }

    /// Whether `path`, a bounded path under `crate`, names a module: the crate itself, or a file that
    /// stands under all of its names. A name bound to a module opens paths into the module's files.
    fn module(&self, path: &[&str]) -> bool {
        let whole = path[1..].join("/");
        let own = [
            format!("{SOURCES}/{whole}.rs"),
            format!("{SOURCES}/{whole}/mod.rs"),
        ];
        path.len() == 1 || own.iter().any(|file| self.top.join(file).is_file())
    }

    /// Refuses a path, as written or with the path of the `use` that binds its first name in that name's
    /// place: one past a bound, one that holds `super` behind its first name, which leaves the directory
    /// whatever stands ahead, one that names the text's own module, whose names it would reach unread, as
    /// `self` alone does, and one under `crate` whose file the list lacks.
    fn judge(&mut self, at: usize, path: &[&'t str]) {
        if !Self::bounded(path) {
            let what =
                format!("a path of more than {NAMES_MAX} names or {NAME_MAX_BYTES} bytes a name");
            return self.refuse(at, &what);
        }
        let shown = path.join("::");
        if path.iter().skip(1).any(|name| *name == "super") {
            return self.refuse(at, &format!("{shown} holds super behind its first name"));
        }
        if path == ["self"] || self.own.iter().any(|own| path.starts_with(own)) {
            return self.refuse(at, &format!("{shown} names the text's own module"));
        }
        if path[0] == "crate" {
            let file = self.file_of(&path[1..]);
            if !self.listed.contains(&file) && self.lacked.insert(file.clone()) {
                self.refuse(at, &format!("{shown} names {file}, which the list lacks"));
            }
        }
    }

    /// Whether the name at `at` stands directly in an attribute's brackets or directly in the parentheses of
    /// a `cfg_attr`, where a `path` names the file of a module.
    fn attribute(&self, at: usize) -> bool {
        let Some(group) = self.entries[at].group() else {
            return false;
        };
        match self.entries[group].kind() {
            Kind::Group { bracket, .. } if *bracket == Bracket::Square => true,
            Kind::Group { bracket, .. } if *bracket == Bracket::Parenthesis => {
                self.ahead(group) == "cfg_attr"
            }
            _ => false,
        }
    }

    /// The file name that the attribute `path` at `at` gives a module, and no text where the attribute holds
    /// no string behind its `=`.
    fn named(&self, at: usize) -> &'t str {
        match self.entries.get(at + 2).map(Entry::kind) {
            Some(Kind::Literal {
                kind: LiteralKind::Str | LiteralKind::RawStr,
                content: Some(content),
            }) if self.joined(at, at + 2) => &self.text[content.clone()],
            _ => "",
        }
    }

    /// The file name that the `path` at `at` gives a module, where the entry is the `path` of an attribute.
    fn path(&self, at: usize) -> Option<&'t str> {
        let path = self.word(at) == "path" && self.behind(at) == "=" && self.attribute(at);
        path.then(|| self.named(at))
    }

    /// The entry directly ahead of the entry at `at` in its own group, and none ahead of the group's first.
    /// The entry ahead of any other in its own group is its neighbour in the table or a group that holds
    /// that neighbour, and each such group closes ahead of the entry at `at`.
    fn before(&self, at: usize) -> Option<usize> {
        if self.entries[at].place() == 0 {
            return None;
        }
        let mut before = at - 1;
        while !self.joined(before, at) {
            let group = self.entries[before].group();
            before =
                group.expect("an entry behind the first of its group stands behind a neighbour");
        }
        Some(before)
    }

    /// The attributes on the item whose keyword stands at `at`: each bracket group behind a `#` that stands
    /// ahead of the keyword in its group, past a doc comment and past `pub` with its reach.
    fn attributes(&self, mut at: usize) -> Vec<usize> {
        let mut attributes = Vec::new();
        while let Some(before) = self.before(at) {
            let ahead = self.ahead(before);
            match self.entries[before].kind() {
                Kind::Group { bracket, .. } if *bracket == Bracket::Square && ahead == "#" => {
                    attributes.push(before);
                    at = before - 1;
                }
                Kind::Group { bracket, .. }
                    if *bracket == Bracket::Parenthesis && ahead == "pub" =>
                {
                    at = before;
                }
                Kind::DocComment => at = before,
                Kind::Ident { .. } if self.word(before) == "pub" => at = before,
                _ => break,
            }
        }
        attributes
    }

    /// Whether the attribute at `at`, a bracket group, is a `cfg` that requires `test`: `cfg(test)`, or
    /// `cfg(all(test, ..))`, with `test` the first predicate of the `all`. The words are read as they stand
    /// and no predicate is evaluated, so `cfg(any(test, ..))` requires nothing.
    fn tested(&self, at: usize) -> bool {
        let holds =
            |group: usize, at: usize| self.entries.get(at).map(Entry::group) == Some(Some(group));
        let (cfg, predicate, first) = (at + 1, at + 2, at + 3);
        if self.word(cfg) != "cfg" || !holds(at, predicate) || !holds(predicate, first) {
            return false;
        }
        let (group, test) = match self.word(first) {
            "all" => (first + 1, first + 2),
            _ => (predicate, first),
        };
        let ends = !holds(group, test + 1) || self.word(test + 1) == ",";
        holds(group, test) && self.word(test) == "test" && ends
    }

    /// Whether the `use` at `at` stands behind `pub`, with a reach in parentheses or without one. A `use`
    /// that opens its group stands behind nothing.
    fn public(&self, at: usize) -> bool {
        let public = |before: usize| self.word(before) == "pub" || self.ahead(before) == "pub";
        self.before(at).is_some_and(public)
    }

    /// Adds the path of `names` under `prefix` to `leaves`, with the entry `at` of its last name and the
    /// name it binds: `alias` where the path is renamed, and its last name otherwise. A closing `self`
    /// names the module ahead of it. No names give no path.
    fn leaf(
        leaves: &mut Vec<Leaf<'t>>,
        at: usize,
        prefix: &[&'t str],
        names: Vec<&'t str>,
        alias: Option<&'t str>,
    ) {
        if names.is_empty() {
            return;
        }
        let mut path = prefix.to_vec();
        path.extend(names);
        if path.len() > 1 && path.last() == Some(&"self") {
            path.pop();
        }
        let bound = alias.or(path.last().copied()).filter(|name| *name != "_");
        leaves.push(Leaf { at, path, bound });
    }

    /// Reads the `use` declaration whose word stands at `at` into `leaves` and returns the entry behind
    /// it: the one behind its `;`, or the first that stands outside the group of its word. A path in
    /// braces holds the names ahead of the braces, of which the reader keeps one more than [`NAMES_MAX`],
    /// and braces that hold no entry give those names as a path that binds no name. A path that opens with
    /// `::`, a glob and an entry of no form of a `use` are refused.
    fn declaration(&mut self, at: usize, leaves: &mut Vec<Leaf<'t>>) -> usize {
        let group = self.entries[at].group();
        // The open braces, the innermost last, each with the names ahead of it.
        let mut open: Vec<(Option<usize>, Vec<&'t str>)> = vec![(group, Vec::new())];
        // The names of the path being read.
        let mut names: Vec<&'t str> = Vec::new();
        let (mut last, mut next) = (at, at + 1);
        while let Some(entry) = self.entries.get(next) {
            while let Some((_, prefix)) = open.pop_if(|(brace, _)| *brace != entry.group()) {
                Self::leaf(leaves, last, &prefix, std::mem::take(&mut names), None);
            }
            let Some((_, prefix)) = open.last() else {
                return next;
            };
            let word = self.word(next);
            match entry.kind() {
                Kind::Group { .. } => {
                    let mut path = prefix.clone();
                    path.append(&mut names);
                    path.truncate(NAMES_MAX + 1);
                    let empty = self.entries.get(next + 1).map(Entry::group) != Some(Some(next));
                    if empty && !path.is_empty() {
                        let (path, bound) = (path.clone(), None);
                        leaves.push(Leaf {
                            at: last,
                            path,
                            bound,
                        });
                    }
                    open.push((Some(next), path));
                }
                Kind::Ident { raw: false } if word == "as" => {
                    let alias = Some(self.behind(next)).filter(|alias| !alias.is_empty());
                    Self::leaf(leaves, last, prefix, std::mem::take(&mut names), alias);
                    next += 1;
                }
                Kind::Ident { .. } => {
                    names.push(word);
                    last = next;
                }
                Kind::Punct if word == ";" && entry.group() == group => {
                    Self::leaf(leaves, last, prefix, names, None);
                    return next + 1;
                }
                Kind::Punct if word == "," => {
                    Self::leaf(leaves, last, prefix, std::mem::take(&mut names), None);
                }
                Kind::Punct if word == "::" && !(prefix.is_empty() && names.is_empty()) => {}
                Kind::Punct if word == "::" => self.refuse(next, "a use that opens with ::"),
                _ => {
                    names.clear();
                    self.refuse(
                        next,
                        "a use of a glob or of another form the scan does not read",
                    );
                }
            }
            next += 1;
        }
        while let Some((_, prefix)) = open.pop() {
            Self::leaf(leaves, last, &prefix, std::mem::take(&mut names), None);
        }
        next
    }
}

/// The refusals of the text of `file`, a file of a tool directory by its path under `tools/` of [`SOURCES`],
/// in the order of their lines. The directory's root is its `mod.rs`. A text passes where:
///
/// 1. each `use` opens with `std`, `core`, `self`, `super`, `crate` or a module the text declares at its top
///    level, and under `self` with such a module; the `use` of the file of [`ADMITTED`] opens with that
///    entry's name as well. A name that a `use` binds opens no `use`, no module of the crate is bound to one
///    of those names, the parent module through `super` no more than another, and `use<..>`, the bound of
///    a return type, is no declaration;
/// 2. each path that opens with `crate`, in a `use` or elsewhere, names a listed file: the file of its
///    longest module prefix under [`SOURCES`] stands in `listed`. A path that opens with a name a `use` binds
///    under `crate` or `super` is read with that `use`'s path in the name's place, and a name is bound by one
///    such path. A module of the crate is bound for its own text alone: not in a root, whose names the
///    files beside it read through `super`, and not behind `pub`; and no path names the text's own module,
///    through which it would reach its own bound names unread, as a `use` of `self` alone does. A name that
///    another file of the directory binds to the text's own module falls to the two refusals ahead: the text
///    reads such a name in its root or behind `pub` alone. No `use` holds a glob;
/// 3. no path holds `super` behind its first name, and the root names no `super`;
/// 4. each `path` of an attribute names a file of the same directory whose name ends in `_tests.rs`, and a
///    module of such a file, which a `path` or the module's own name gives it, stands under a `cfg`
///    attribute that requires `test`: `cfg(test)`, or `cfg(all(test, ..))` with `test` the first of its
///    predicates. The words of the attribute are read and nothing is evaluated, so `cfg(any(test, ..))` is
///    refused;
/// 5. it holds none of [`LOADERS`], no `extern crate`, which names a crate anew, and no module in braces,
///    whose names would be read as the text's own.
///
/// A `use` binds a module of the crate where a file stands at its path under `crate` or under `super`, which
/// stands for the tool's own module, and in a root where its path is one module that the root declares, by
/// the module's name or under `self`. The crate of `pub(crate)` opens no path. A text the token reader
/// refuses gives that refusal alone.
fn scan(text: &str, file: &str, listed: &BTreeSet<String>, top: &Path) -> Vec<String> {
    let tokens = match rust_tokens::read(text) {
        Ok(tokens) => tokens,
        Err(refusal) => return vec![format!("line {}: {}", refusal.line(), refusal.reason())],
    };
    let (tool, name) = file.split_once('/').expect("a file of a tool directory");
    let (root, stem) = (name == "mod.rs", name.trim_end_matches(".rs"));
    let own = [vec!["super", stem], vec!["crate", "tools", tool, stem]];
    let (lacked, refusals) = (BTreeSet::new(), Vec::new());
    let entries = tokens.entries();
    let mut scan = Scan {
        text,
        entries,
        own,
        listed,
        top,
        lacked,
        refusals,
    };
    // The modules the text declares, the paths of its `use` declarations, whether each stands behind `pub`,
    // and whether an entry stands in a declaration, whose names are read as that declaration's paths.
    let (mut modules, mut leaves, mut public) = (BTreeSet::new(), Vec::new(), Vec::new());
    let mut declared = vec![false; entries.len()];
    // The attributes that hold the entry at hand, the innermost last, and whether an attribute holds a
    // `path` of a file that ends in `_tests.rs`.
    let (mut open, mut pathed) = (Vec::new(), vec![false; entries.len()]);
    for (at, entry) in entries.iter().enumerate() {
        let word = scan.word(at);
        while open.pop_if(|group| entry.group() < Some(*group)).is_some() {}
        if matches!(entry.kind(), Kind::Group { bracket, .. } if *bracket == Bracket::Square)
            && scan.ahead(at) == "#"
        {
            open.push(at);
        }
        if root && word == "super" {
            scan.refuse(at, "the directory's root names super");
        }
        if LOADERS.contains(&word) {
            scan.refuse(at, &format!("names {word}"));
        }
        match (scan.path(at), open.last()) {
            (Some(sibling), _) if !tests_file(sibling) => {
                let what = format!(
                    "a path of {sibling:?}, no file of the directory that ends in _tests.rs"
                );
                scan.refuse(at, &what);
            }
            (Some(_), Some(attribute)) => pathed[*attribute] = true,
            _ => {}
        }
        let named = scan.ident(at + 1) && scan.joined(at, at + 1);
        match word {
            // A keyword is a name written without `r#`.
            _ if declared[at] || !matches!(entry.kind(), Kind::Ident { raw: false }) => {}
            "extern" if scan.behind(at) == "crate" => scan.refuse(at, "an extern crate"),
            "mod" if named && scan.behind(at + 1) != ";" => scan.refuse(at, "a module in braces"),
            "mod" if named => {
                let name = scan.word(at + 1);
                if entry.group().is_none() {
                    modules.insert(name);
                }
                let attributes = scan.attributes(at);
                let tests = name.ends_with("_tests") || attributes.iter().any(|at| pathed[*at]);
                if tests && !attributes.iter().any(|at| scan.tested(*at)) {
                    let what = "a module of a _tests.rs file under no cfg that requires test";
                    scan.refuse(at, what);
                }
            }
            "use" if scan.behind(at) != "<" => {
                let end = scan.declaration(at, &mut leaves);
                declared[at..end].fill(true);
                public.resize(leaves.len(), scan.public(at));
            }
            _ => {}
        }
    }
    // The path each name is bound to by a `use` under `crate` or `super`.
    let mut bound: BTreeMap<&str, &[&str]> = BTreeMap::new();
    for (leaf, public) in leaves.iter().zip(public) {
        let first = leaf.path[0];
        let own = leaf.path.iter().find(|name| **name != "self");
        if !Scan::bounded(&leaf.path) {
            scan.judge(leaf.at, &leaf.path);
            continue;
        }
        if !ROOTS.contains(&first) && !modules.contains(first) && (file, first) != ADMITTED {
            scan.refuse(leaf.at, &format!("a use that opens with {first}"));
        } else if let ("self", Some(name)) = (first, own.filter(|name| !modules.contains(*name))) {
            let what = format!("a use under self of {name}, which the text does not declare");
            scan.refuse(leaf.at, &what);
        } else {
            scan.judge(leaf.at, &leaf.path);
        }
        let Some(name) = leaf.bound else {
            continue;
        };
        let selfs = leaf.path.iter().take_while(|name| **name == "self");
        let module = match first {
            "crate" => scan.module(&leaf.path),
            "super" => scan.module(&[&["crate", "tools", tool], &leaf.path[1..]].concat()),
            _ => root && matches!(&leaf.path[selfs.count()..], [name] if modules.contains(name)),
        };
        if module && (ROOTS.contains(&name) || modules.contains(name)) {
            let what = format!("a module of the crate bound to {name}, a name that opens a use");
            scan.refuse(leaf.at, &what);
        }
        if module && (root || public) {
            let what =
                "a module of the crate bound in a root or behind pub, where another file reads it";
            scan.refuse(leaf.at, what);
        }
        if matches!(first, "crate" | "super")
            && bound
                .insert(name, &leaf.path)
                .is_some_and(|other| other != leaf.path)
        {
            scan.refuse(
                leaf.at,
                &format!("a second path that a use binds {name} to"),
            );
        }
    }
    for at in (0..entries.len()).filter(|at| !declared[*at]) {
        if !scan.ident(at) || scan.ahead(at) == "::" || scan.behind(at) != "::" {
            continue;
        }
        let (mut names, mut last) = (vec![scan.word(at)], at);
        while names.len() <= NAMES_MAX
            && scan.behind(last) == "::"
            && scan.ident(last + 2)
            && scan.joined(last, last + 2)
        {
            last += 2;
            names.push(scan.word(last));
        }
        let own = names.iter().position(|name| *name != "self");
        let names = &names[own.unwrap_or(names.len())..];
        let binding = names.first().and_then(|first| bound.get(first));
        match (binding, names) {
            (Some(path), [_, rest @ ..]) => scan.judge(at, &[*path, rest].concat()),
            (None, [_, ..]) => scan.judge(at, names),
            _ => {}
        }
    }
    scan.refusals.sort();
    scan.refusals.dedup();
    scan.refusals.into_iter().map(|(_, what)| what).collect()
}

/// The names of the entries of the tool directory `tool` that do not end in `_tests.rs`, in their order.
fn files(top: &Path, tool: &str) -> Vec<String> {
    let directory = top.join(SOURCES).join("tools").join(tool);
    let entries = fs::read_dir(&directory).expect("the tool's directory lists");
    let names = entries.map(|entry| entry.expect("an entry reads").file_name());
    let names = names.map(|name| name.into_string().expect("a UTF-8 name"));
    let mut names: Vec<String> = names.filter(|name| !name.ends_with("_tests.rs")).collect();
    names.sort();
    names
}

/// The refusals of the three tool directories of the checkout at `top` against the list `listed`, each
/// behind its file: an entry whose name does not end in `_tests.rs` is a Rust file that the list names and
/// that passes [`scan`], and each directory holds its root.
fn held(top: &Path, listed: &BTreeSet<String>) -> Vec<String> {
    let mut refusals = Vec::new();
    for tool in TOOLS {
        let names = files(top, tool);
        assert!(
            names.iter().any(|name| name == "mod.rs"),
            "{tool} holds its root"
        );
        for name in names {
            let file = format!("{tool}/{name}");
            if !name.ends_with(".rs") {
                refusals.push(format!(
                    "{file}: no Rust file, so the scan reads none of it"
                ));
                continue;
            }
            if !listed.contains(&format!("{SOURCES}/tools/{file}")) {
                refusals.push(format!("{file}: the list lacks the file"));
            }
            let text = top.join(SOURCES).join("tools").join(&file);
            let text = fs::read_to_string(text).expect("the file reads");
            let refused = scan(&text, &file, listed, top);
            refusals.extend(refused.iter().map(|refusal| format!("{file}: {refusal}")));
        }
    }
    refusals
}

/// Each entry of the three tool directories whose name does not end in `_tests.rs` is a Rust file that the
/// list of the checkout's workload file names and that passes [`scan`] against that list. A file whose name
/// ends in `_tests.rs` is left unread: a text passes only where each module it declares of such a file
/// stands under a `cfg` that requires `test`, which a build of the tools does not set. So the scan reads
/// every production file of the three, as far as it reads a module's declaration, and a figure is computed
/// through listed files as far as the scan reads.
#[test]
fn the_three_measuring_tools_name_std_their_own_directory_and_listed_files_alone() {
    let top = top();
    let refusals = held(&top, &listed(&top));
    assert!(
        refusals.is_empty(),
        "the list of {WORKLOAD} does not hold the three tools:\n{}",
        refusals.join("\n")
    );
}

/// A file of a tool directory that the list does not name is refused by its name, whatever it names itself:
/// with the row of one file taken out of the list that the workload file gives, the three directories are
/// refused on that file alone. No file names the chosen one by a path under `crate`, so no other line
/// changes.
#[test]
fn a_file_of_a_tool_directory_that_the_list_lacks_is_refused() {
    let top = top();
    let mut listed = listed(&top);
    let row = format!("{SOURCES}/tools/measure_pair/rows.rs");
    assert!(listed.remove(&row), "the list names {row}");
    assert_eq!(
        held(&top, &listed),
        ["measure_pair/rows.rs: the list lacks the file"]
    );
}

/// A planted `use`, set ahead of the text of a file of the three directories, is refused at line 1 and is the
/// one refusal of that text. For each directory the path of a file that stands in the tree and that the case
/// takes out of its list is refused with the path and the file. The name of [`ADMITTED`] is refused in
/// another file than its own, where a scan that admitted it in every file passes it, and another crate's name
/// is refused in that entry's file, where a scan that admitted every crate there passes it.
#[test]
fn a_planted_use_is_refused_in_each_directory_and_beside_the_admitted_name() {
    let top = top();
    let listed = listed_without_the_planted(&top);
    let planted = |file: &str, line: &str| {
        let text = top.join(SOURCES).join("tools").join(file);
        let text = fs::read_to_string(text).expect("the file reads");
        scan(&format!("{line}\n{text}"), file, &listed, &top)
    };
    for (file, path, unlisted) in UNLISTED {
        let unlisted = format!("{SOURCES}/{unlisted}");
        assert!(
            top.join(&unlisted).is_file(),
            "{unlisted} stands in the tree"
        );
        let refusal = format!("line 1: {path} names {unlisted}, which the list lacks");
        assert_eq!(planted(file, &format!("use {path};")), [refusal], "{file}");
    }
    let (own, name) = ADMITTED;
    let other = "measure_drive/stand_in.rs";
    let refusal = format!("line 1: a use that opens with {name}");
    assert_eq!(
        planted(other, &format!("use {name}::Sha256;")),
        [refusal],
        "{other}"
    );
    let refusal = "line 1: a use that opens with libc";
    assert_eq!(planted(own, "use libc::c_int;"), [refusal], "{own}");
}

/// Each way out of the list is refused with its line, and each form the tools use is taken. The texts are
/// read as `measure_pair/gate.rs`, a file beside its root, or as that root. The planted paths name files of
/// the tree: `args.rs`, `git.rs`, `hit_gate/generator.rs` and the crate's root, which the case takes out of
/// its list, the third under a listed module, and files of the `measure` module, which the list holds.
///
/// Three texts hold what a looser reading passes or a stricter one refuses. A `use` that opens with a name
/// another `use` binds to a function is refused, where a scan that took every bound name for a root passes
/// it. A path that leaves the directory through a name bound to the whole parent module is refused, where a
/// scan that looked for the text `super::super` passes it. The bound `use<'a>` of a return type is taken,
/// where a scan that read every `use` as a declaration refuses it.
///
/// The last five texts hold what the scan does not read: a full path into another crate outside a `use`, a
/// path that a macro builds from a name it is given, a method called on a value, a macro called by its bare
/// name and a function of an `extern` block.
#[test]
fn the_scan_refuses_each_way_out_of_the_list_and_takes_the_forms_the_tools_use() {
    let top = top();
    let listed = listed_without_the_planted(&top);
    let refused = |text: &str, file: &str| scan(text, file, &listed, &top);
    let check = |text: &str, refusals: &[&str]| {
        assert_eq!(refused(text, "measure_pair/gate.rs"), refusals, "{text}");
    };
    let lacks = |line: usize, path: &str, file: &str| {
        format!("line {line}: {path} names {SOURCES}/{file}, which the list lacks")
    };
    // The first rule: what a `use` opens with, and what it binds.
    check(
        "use regex::Regex;",
        &["line 1: a use that opens with regex"],
    );
    check("use ::std::io;", &["line 1: a use that opens with ::"]);
    let function = "use std::convert::identity as regex;\nuse regex::escape;";
    check(function, &["line 2: a use that opens with regex"]);
    let named =
        |name: &str| format!("a module of the crate bound to {name}, a name that opens a use");
    let root = "use crate::measure::input as core;\nuse core::flags;";
    check(root, &[&format!("line 1: {}", named("core"))]);
    let declared =
        "mod command;\nfn f() { use crate::hit_gate as command; use command::generator::draw; }";
    check(declared, &[&format!("line 2: {}", named("command"))]);
    // The parent module bound to a root's name opens a `use` into the text's own module, and so into the
    // names that the text binds.
    let aliased = "use crate::hit_gate;\nuse super as core;\nuse core::gate::hit_gate::generator;";
    check(aliased, &[&format!("line 2: {}", named("core"))]);
    check(
        "use super::rows as core;",
        &[&format!("line 1: {}", named("core"))],
    );
    let tests = "#[cfg(test)]\n#[path = \"gate_tests.rs\"]\nmod tests;\nuse super as tests;";
    check(tests, &[&format!("line 4: {}", named("tests"))]);
    check(
        "mod inner { pub fn f() {} }",
        &["line 1: a module in braces"],
    );
    check(
        "fn f() { mod sha2 {} }\nuse sha2::Sha256;",
        &[
            "line 1: a module in braces",
            "line 2: a use that opens with sha2",
        ],
    );
    // The module in the function stands under no `cfg`, so the fourth rule refuses it as well.
    let untested = "a module of a _tests.rs file under no cfg that requires test";
    let nested = "fn f() {\n    #[path = \"plan_tests.rs\"]\n    mod sha2;\n}\nuse sha2::Sha256;";
    check(
        nested,
        &[
            &format!("line 3: {untested}"),
            "line 5: a use that opens with sha2",
        ],
    );
    check(
        "use self::regex::Regex;",
        &["line 1: a use under self of regex, which the text does not declare"],
    );
    check(
        "use crate::measure::*;",
        &["line 1: a use of a glob or of another form the scan does not read"],
    );

    // The second rule: the file of a path under `crate`, as written and through a bound name.
    let flags = lacks(1, "crate::args::flags", "args.rs");
    check("fn f() -> usize { crate::args::flags as usize }", &[&flags]);
    check(
        "use crate::args::{};",
        &[&lacks(1, "crate::args", "args.rs")],
    );
    let generator = lacks(1, "crate::hit_gate::generator", "hit_gate/generator.rs");
    check("use crate::hit_gate::{self, generator};", &[&generator]);
    let drawn = lacks(
        2,
        "crate::hit_gate::generator::draw",
        "hit_gate/generator.rs",
    );
    check(
        "use crate::hit_gate;\nfn f() { hit_gate::generator::draw(); }",
        &[&drawn],
    );
    check(
        "use crate::hit_gate as gate;\nfn f() { gate::generator::draw(); }",
        &[&drawn],
    );
    check(
        "use crate::hit_gate as gate;\nfn f() { self::gate::generator::draw(); }",
        &[&drawn],
    );
    let renamed = [
        lacks(1, "crate", "lib.rs"),
        lacks(2, "crate::args::flags", "args.rs"),
    ];
    let whole = "use crate as tools;\nfn f() { tools::args::flags(); }";
    check(whole, &[&renamed[0], &renamed[1]]);
    let raw = "fn r#use<T>(x: T) -> T { x }\nfn f() { r#use(crate::git::caller_environ()); }";
    check(raw, &[&lacks(2, "crate::git::caller_environ", "git.rs")]);
    let twice = "fn f() { use crate::measure::input as read; }\nfn g() { use crate::measure::tape as read; }";
    check(twice, &["line 2: a second path that a use binds read to"]);
    check("extern crate self as tools;", &["line 1: an extern crate"]);
    // A module of the crate is bound for its own text: in a root or behind `pub` a file beside it reads the
    // name, and through the text's own module the text reads it past the scan. An item is bound in either
    // place, and a file beside the text is named through `super`.
    let shared = |line: usize| {
        format!(
            "line {line}: a module of the crate bound in a root or behind pub, where another file reads it"
        )
    };
    assert_eq!(
        refused("use crate::hit_gate;", "measure_pair/mod.rs"),
        [shared(1)]
    );
    check("pub(super) use crate::hit_gate;", &[&shared(1)]);
    check(
        "pub use crate::{\n    hit_gate,\n    measure::input,\n};",
        &[&shared(2), &shared(3)],
    );
    let item = "pub(crate) use crate::measure::workload::Workload;";
    assert_eq!(refused(item, "measure_pair/mod.rs"), [""; 0]);
    // A text reads the names of its root, and behind `pub` the names of a file beside it. There a module
    // that the root declares, a file beside the text and the parent module are refused as a module under
    // `crate` is, and a path through a declared module to an item is taken.
    for twin in [
        "mod gate;\nuse gate as twin;",
        "mod gate;\nuse self::gate as twin;",
    ] {
        assert_eq!(refused(twin, "measure_pair/mod.rs"), [shared(2)], "{twin}");
    }
    for text in [
        "pub(super) use super::gate;",
        "pub(super) use super as parent;",
    ] {
        assert_eq!(refused(text, "measure_pair/rows.rs"), [shared(1)], "{text}");
    }
    let reexported = "mod command;\npub use command::run;\npub use self::command::USAGE;";
    assert_eq!(refused(reexported, "measure_pair/mod.rs"), [""; 0]);
    let own = "names the text's own module";
    let through = "use crate::hit_gate;\nfn f() { super::gate::hit_gate::generator::draw(); }";
    check(
        through,
        &[&format!(
            "line 2: super::gate::hit_gate::generator::draw {own}"
        )],
    );
    let whole = "crate::tools::measure_pair::gate::hit_gate::generator::draw";
    let through = format!("use crate::hit_gate;\nfn f() {{ {whole}(); }}");
    check(&through, &[&format!("line 2: {whole} {own}")]);
    let itself =
        "use crate::hit_gate;\nuse self as me;\nfn f() { me::hit_gate::generator::draw(); }";
    check(itself, &[&format!("line 2: self {own}")]);

    // The third rule: no way out of the directory through `super`.
    let above = "super::super::measure_tape::NAME holds super behind its first name";
    let parent =
        "use super as parent;\nfn f() -> &'static str { parent::super::measure_tape::NAME }";
    check(parent, &[&format!("line 2: {above}")]);
    let outward = "fn f() -> &'static str { super::super::measure_tape::NAME }";
    check(outward, &[&format!("line 1: {above}")]);
    for text in [
        "use super::measure_tape::NAME;",
        "fn f() -> &'static str { super::measure_tape::NAME }",
        "pub(super) fn f() {}",
    ] {
        let named = "line 1: the directory's root names super";
        assert_eq!(refused(text, "measure_pair/mod.rs"), [named], "{text}");
        check(text, &[]);
    }

    // The fourth and the fifth rule: a module's file, and a file that a macro loads. A module of a file
    // that ends in `_tests.rs`, by a `path` or by its own name, is refused under no `cfg` and under one
    // that holds without `test`.
    for (text, line) in [
        ("#[path = \"helper_tests.rs\"]\nmod helper;", 2),
        (
            "#[cfg(any(test, unix))]\n#[path = \"helper_tests.rs\"]\nmod helper;",
            3,
        ),
        (
            "#[cfg_attr(not(test), path = \"helper_tests.rs\")]\nmod helper;",
            2,
        ),
    ] {
        check(text, &[&format!("line {line}: {untested}")]);
    }
    let bare = |text: &str| refused(text, "measure_pair/mod.rs");
    for (text, line) in [
        ("mod helper_tests;", 1),
        ("#[cfg(not(test))]\nmod helper_tests;", 2),
        ("#[cfg(test)]\nmod a_tests;\nmod helper_tests;", 3),
    ] {
        assert_eq!(bare(text), [format!("line {line}: {untested}")], "{text}");
    }
    assert_eq!(bare("#[cfg(test)]\nmod helper_tests;"), [""; 0]);
    let sibling = |name: &str| {
        format!("line 1: a path of {name}, no file of the directory that ends in _tests.rs")
    };
    let other = "#[path = \"../measure_tape.rs\"]\nmod other;";
    check(other, &[&sibling("\"../measure_tape.rs\"")]);
    check(
        "#[path = \"plan.rs\"]\nmod twin;",
        &[&sibling("\"plan.rs\"")],
    );
    let escaped = "#[cfg_attr(test, path = \"..\\x2fraw_tests.rs\")]\nmod tests;";
    check(escaped, &[&sibling("\"..\\\\x2fraw_tests.rs\"")]);
    check("include!(\"plan.rs\");", &["line 1: names include"]);
    check(
        "const ROOT: &str = include_str!(\"mod.rs\");",
        &["line 1: names include_str"],
    );
    check(
        "use std::include_bytes as bytes_of;",
        &["line 1: names include_bytes"],
    );

    // The bounds: a path past `NAMES_MAX` names or `NAME_MAX_BYTES` bytes a name is refused and binds no
    // name, and a text that does not lex is refused whole.
    let long = format!("std::{}", ["a"; NAMES_MAX].join("::"));
    let past =
        format!("line 1: a path of more than {NAMES_MAX} names or {NAME_MAX_BYTES} bytes a name");
    check(&format!("fn f() {{ {long}::f(); }}"), &[&past]);
    check(&format!("use {long};"), &[&past]);
    let far = ["a"; NAMES_MAX].join("::");
    check(
        &format!("use crate::{far} as far;\nfn f() {{ far::g(); }}"),
        &[&past],
    );
    let wide = "a".repeat(NAME_MAX_BYTES + 1);
    check(&format!("use std::{wide}::{{b, c}};"), &[&past]);
    let lex = format!("line 1: {}", rust_tokens::Reason::Lex);
    check("fn f() { let _ = \"unclosed; }", &[&lex]);

    let longest = format!(
        "std::{}::{}",
        ["a"; NAMES_MAX - 2].join("::"),
        "a".repeat(NAME_MAX_BYTES)
    );
    for text in [
        "fn f<'a>(x: &'a u8) -> impl Sized + use<'a> { x }",
        "fn f(r#use: u8) -> u8 { r#use }",
        "use std::io::{self, Write};\nuse core::fmt;\nfn f() -> io::Result<()> { io::stdout().flush() }",
        "use crate::measure::workload::Workload;\nfn f(b: &[u8]) -> bool { Workload::read(b).is_ok() }",
        "use crate::measure::reader::{self, Value};\nfn f() -> Option<Value> { reader::parse(b\"1\").ok() }",
        "use crate::measure::{input as read, sha256 as _};\nfn f() { read::flags(&[], []); }",
        "use super::rows::ROWS;\nfn f() -> usize { ROWS.len() + super::NAME.len() }",
        "use super::rows;\nfn f() -> usize { rows::ROWS.len() }",
        "mod command;\npub use command::run;\npub use self::command::USAGE;",
        "#[cfg(test)]\n#[path = \"plan_tests.rs\"]\npub(crate) mod tests;",
        "#[cfg(test)]\n/// The cases.\n#[path = \"plan_tests.rs\"]\nmod tests;",
        "#[cfg(test)]\n#[cfg_attr(test, path = \"raw_tests.rs\")]\nmod tests;",
        "#[cfg(all(test, target_os = \"linux\"))]\n#[path = \"helper_tests.rs\"]\nmod helper;",
        "use super::NAME;\npub(super) fn f() -> &'static str { NAME }\npub(crate) fn g() {}",
        "/// Names crate::args in a comment.\nconst TEXT: &str = \"use crate::git;\";",
        "fn f() -> &'static str { let path = \"../measure_tape.rs\"; path }",
        &format!("fn f() {{ {longest}(); }}"),
        "fn f() -> i32 { libc::EINTR }",
        "macro_rules! named { ($root:ident) => { $root::args::flags() } }",
        "fn f(drawn: &Drawn) -> u64 { drawn.caller_environ() }",
        "fn f() { flags!(); }",
        "unsafe extern \"C\" { fn flags() -> i32; }\nfn f() -> i32 { unsafe { flags() } }",
    ] {
        check(text, &[]);
    }
}

/// A `use` with no `;` behind it is read once, to the end of the group it stands in, and the names behind
/// it are one path. Two such words on two lines give no refusal, where a scan that read the second as a
/// declaration of its own refuses the crate it opens with; 65,536 of them give the one refusal of a path
/// past [`NAMES_MAX`] names, at the path's last name, where a search from each of them to the text's end
/// reads the text 65,536 times. With the rows of the case above on the two bounds of a path and on a name's
/// one path, this is the scan's bound: no step of it looks further than a bounded path or at a second path
/// of a name.
#[test]
fn a_use_with_no_end_is_read_once() {
    let top = top();
    let listed = listed(&top);
    let file = "measure_pair/gate.rs";
    assert_eq!(
        scan("use std::io\nuse regex::Regex", file, &listed, &top),
        [""; 0]
    );
    let text = "use std::io\n".repeat(1 << 16);
    let refusal = format!(
        "line 65536: a path of more than {NAMES_MAX} names or {NAME_MAX_BYTES} bytes a name"
    );
    assert_eq!(scan(&text, file, &listed, &top), [refusal]);
}

/// Whether `file`, a path below [`ADAPTER`], is a test file: one whose name ends in `_tests.rs`, at any depth,
/// or one under the directory's own `fixture/`.
fn adapter_test_file(file: &str) -> bool {
    file.ends_with("_tests.rs") || file.starts_with("fixture/")
}

/// A look at `place`, a path from `top`, through no link. Where the look does not find a directory, it
/// gives one line, which opens with the place. The line tells two causes apart. A place that is a link or
/// no directory gets one sentence: a link there hands a read that follows it the files of another
/// directory. A place that the system does not let the look reach, one that does not stand among them,
/// gets another, with the system's error behind the place's name.
fn looked_at(top: &Path, place: &Path) -> Result<(), String> {
    let way = "on the way down to the adapter's files";
    let shown = place.display();
    match fs::symlink_metadata(top.join(place)) {
        Ok(kind) if kind.is_dir() => Ok(()),
        Ok(_) => Err(format!("{shown}: a link or no directory {way}")),
        Err(error) => {
            let what = "the path cannot be looked at";
            Err(format!("{shown}: {error}: {what} {way}"))
        }
    }
}

/// The entries under [`ADAPTER`] of the tree at `top`, at every depth, that are no directories, each by its
/// path from the top, with whether it is a regular file. An entry's kind is read as its directory gives
/// it, through no link: a link is no regular file whatever it names, and a linked directory below
/// [`ADAPTER`] is not walked.
///
/// Ahead of the walk each directory on the way from `top` down to [`ADAPTER`], that one among them, is
/// looked at through no link, by [`looked_at`]. Where the look at one of them does not find a directory,
/// the walk reads nothing below it and gives that look's line in place of the entries. `top` itself is
/// the caller's and is not looked at. The tree stands still under the walk: an entry that is replaced
/// between the look at it and the read of it is not covered. A directory that does not list, an entry or
/// a kind that does not read and a name that is no UTF-8 end the walk in a panic.
fn standing(top: &Path) -> Result<BTreeMap<String, bool>, String> {
    let ends = ADAPTER.match_indices('/').map(|(end, _)| end);
    for start in ends.chain([ADAPTER.len()]).map(|end| &ADAPTER[..end]) {
        looked_at(top, Path::new(start))?;
    }
    let mut standing = BTreeMap::new();
    let mut directories = vec![ADAPTER.to_owned()];
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(top.join(&directory));
        for entry in entries.expect("the directory lists") {
            let entry = entry.expect("an entry reads");
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            let path = format!("{directory}/{name}");
            let kind = entry.file_type().expect("the entry's type reads");
            if kind.is_dir() {
                directories.push(path);
            } else {
                standing.insert(path, kind.is_file());
            }
        }
    }
    Ok(standing)
}

/// The entries of the walk of the planted tree at `top`, for a case that asks one half by itself. The case
/// ends in a panic where the walk ends at a directory on the way down.
fn walked(top: &Path) -> BTreeMap<String, bool> {
    standing(top).unwrap_or_else(|refusal| panic!("the walk ends at {refusal}"))
}

/// The plain read of a file: the reader that the checkout's case hands [`adapter_refusals`].
fn plain(path: &Path) -> Vec<u8> {
    fs::read(path).expect("the listed file reads")
}

/// The refusals of the adapter's directory of the tree at `top` against the list `listed`, in the order of
/// the paths, each behind its path from the top. `standing` holds the entries of the directory as one walk
/// of [`standing`] gave them, and the comparison walks nothing itself. The directory and the list are held
/// to each other by their paths, and no row's digest is read:
///
/// 1. each regular file that stands under the directory, at any depth, and is no [`adapter_test_file`] has
///    a row;
/// 2. each row below the directory names a regular file that stands there and is no [`adapter_test_file`];
/// 3. no line of a file with such a row holds the text `fixture`, and none holds the text `_tests` unless
///    the line directly ahead of it, without the blanks at its ends, is `#[cfg(test)]`, a gate line: a test
///    file that a listed file reads, or declares as a module of every build, would pass as a test file, with
///    no row. The rule reads the regular files below the directory that have a row and are no test files,
///    and no other file of the list.
///
/// An entry under the directory that is neither a regular file nor a directory, a link among them, is
/// refused by its own name, with a row or without one and under a test file's name as well, and is held to
/// none of the three rules. The comparison asks its reader for no such entry, so a row that names a link
/// does not pass as the file that the link names; the tool `workload-inputs` refuses such a row as well.
/// The text of a file is taken from `read` alone, which is asked for the path of a regular file that has a
/// row and is no test file, and for no other path. A case hands in a reader that notes each path it is
/// asked for.
///
/// The third rule searches each line as text and parses no predicate. The rule does not find a path that
/// the file puts together from parts or a declaration that a macro writes, so a pass does not show that no
/// listed file reaches a test file.
///
/// A row is one below the directory where its path opens with [`ADAPTER`] and a `/`, as written. The cases
/// read no other spelling of the directory: the tool `workload-inputs` refuses a row whose path holds an
/// empty part, `.` or `..`.
fn adapter_held(
    top: &Path,
    standing: &BTreeMap<String, bool>,
    listed: &BTreeSet<String>,
    mut read: impl FnMut(&Path) -> Vec<u8>,
) -> Vec<String> {
    let directory = format!("{ADAPTER}/");
    let mut refusals = Vec::new();
    let paths: BTreeSet<&String> = standing.keys().chain(listed).collect();
    for path in paths {
        let Some(file) = path.strip_prefix(&directory) else {
            continue;
        };
        let mut refuse = |what: &str| refusals.push(format!("{path}: {what}"));
        match (standing.get(path), listed.contains(path)) {
            (Some(false), _) => refuse("neither a regular file nor a directory"),
            (Some(true), false) if adapter_test_file(file) => {}
            (Some(true), false) => refuse("the list lacks the file"),
            (None, _) => refuse("the list names the file, which does not stand"),
            (Some(true), true) if adapter_test_file(file) => refuse("the list names a test file"),
            (Some(true), true) => {
                let text = read(&top.join(path));
                let mut gated = false;
                for (at, line) in String::from_utf8_lossy(&text).lines().enumerate() {
                    let line_no = at + 1;
                    if line.contains("fixture") {
                        refuse(&format!("line {line_no} holds the text fixture"));
                    }
                    if line.contains("_tests") && !gated {
                        let what = "holds the text _tests behind no line #[cfg(test)]";
                        refuse(&format!("line {line_no} {what}"));
                    }
                    gated = line.trim() == "#[cfg(test)]";
                }
            }
        }
    }
    refusals
}

/// The root of the end-to-end program of the tree at `top`, by its path from the top: the `path` of the
/// one `bin` table of [`MANIFEST`] whose `name` is [`PROGRAM`], below the manifest's directory. The read
/// ends in a panic that gives the count of the `bin` tables of that name, where that count is not one and
/// where the one table states no `path`.
fn adapter_root(top: &Path) -> String {
    let text = fs::read_to_string(top.join(MANIFEST)).expect("the manifest reads");
    let document = toml::de::DeTable::parse(&text).expect("the manifest parses");
    let bins = document.get_ref().get("bin");
    let bins = bins.and_then(|bins| bins.get_ref().as_array());
    let tables = bins.into_iter().flat_map(|bins| bins.iter());
    let named = tables.filter_map(|bin| {
        let bin = bin.get_ref().as_table()?;
        let text = |key: &str| bin.get(key).and_then(|value| value.get_ref().as_str());
        (text("name") == Some(PROGRAM)).then(|| text("path"))
    });
    let named: Vec<Option<&str>> = named.collect();
    let [Some(root)] = named[..] else {
        let count = named.len();
        panic!(
            "the manifest names the program's root in one bin table; tables of its name: {count}"
        );
    };
    let member = MANIFEST.trim_end_matches("/Cargo.toml");
    format!("{member}/{root}")
}

/// The refusals of the floor of the adapter's directory of the tree at `top` against the list `listed`: the
/// root of the end-to-end program, which [`adapter_root`] reads from the manifest, is a regular file under
/// [`ADAPTER`] and has a row. `standing` holds the entries of the directory as the walk gave them to the
/// comparison: the floor walks nothing itself and judges the root by the entries that the comparison
/// judged. [`adapter_held`] holds the directory and the list to each other and passes a tree in which no
/// measuring file stands and no row names one; the floor refuses that tree.
fn adapter_present(
    top: &Path,
    standing: &BTreeMap<String, bool>,
    listed: &BTreeSet<String>,
) -> Vec<String> {
    let root = adapter_root(top);
    let mut refusals = Vec::new();
    if standing.get(&root) != Some(&true) {
        let what = "is no regular file below the adapter's directory";
        refusals.push(format!("{root}: the root of {PROGRAM} {what}"));
    }
    if !listed.contains(&root) {
        refusals.push(format!("{root}: the list lacks the root of {PROGRAM}"));
    }
    refusals
}

/// The refusals of the adapter's directory of the tree at `top` against the list `listed`: those of
/// [`adapter_held`], which reads a listed file's text through `read`, and, behind them, those of the floor,
/// [`adapter_present`]. The function walks the tree once, by [`standing`], and hands the entries of that
/// walk to both. Where the walk ends at a directory on the way down to [`ADAPTER`], the walk's line is the
/// only one and nothing more of the tree is read: no entry, no file's text and no manifest, which stands
/// below two of those paths.
///
/// This is the joined function of the cases below. The checkout's case takes its lines on the adapter's
/// directory from it alone. A planted tree of test files alone is held
/// to the floor's two lines through it, so a function that loses the floor fails that case. A planted tree
/// with a list that is not empty is held through it to the comparison's line and, behind it, the floor's
/// two, so a function that loses the comparison, asks the floor under an empty list alone or joins the two
/// in the other order fails that case. Two planted trees more are held through it: an empty directory under
/// a list of one row outside it to the floor's two lines, so a function that returns once the comparison
/// passes under a list that is not empty fails; and a root with its row beside a file with no row to the
/// comparison's one line, so a function that asks the floor under an empty list in the place of its own
/// fails. A root
/// that stands under a test file's name with no row is held through it to the floor's one line on the row,
/// so a function that hands the floor the standing files in the place of the list fails. A tree whose place
/// on the way down is moved aside by the case's reader is held through it to the floor's two lines, so a
/// function whose floor walks again, and takes a look that fails for a floor that passed, fails. A second
/// such tree, whose root stands under a test file's name with no row, is held through it to the floor's
/// one line on the row, so a function whose floor walks again behind the move, and takes a look that fails
/// for an empty directory, fails. A tree
/// that is refused on the way down is asked twice. Its manifest parses at the first call, so a function
/// whose walk follows a link there gives no line and fails. Its manifest does not parse at the second, so a
/// function that reads and parses the manifest ahead of the walk's answer ends that case in the parser's
/// panic. A root that the manifest names outside the directory, with a row, is held through it to the
/// floor's one line on the file, so a function that skips the floor where the root has a row fails.
///
/// Five trees of the comparison's own cases are asked through it as well: a file with no row at two depths,
/// a row whose file is gone, a row of a test file, and a listed file with each of the third rule's two
/// texts. Each stands beside a manifest that names the tree's listed `mod.rs` as the root: the floor gives
/// such a tree no line, and the function's answer is the comparison's lines, whole. So a function that
/// hands the comparison only the rows that stand, or the entries of the directory's own depth alone, or
/// the list without the rows of test files, or an empty text in the place of the one that its reader
/// gave, fails.
///
/// Three shapes more are asked through it beside the comparison, each beside a manifest that names a
/// listed file of the tree as the root. A listed file that is not the root holds the text `fixture`, so a
/// function that hands the comparison the root's text and an empty one for each other file fails. A row
/// names a file that does not stand where a standing file's name opens the row's, and a file stands with
/// no row where a row's name opens the file's, so a function that takes such a row out of the list, or
/// such a file out of the entries, fails. Links and a socket stand below the directory, with a row and
/// without one, so a function that hands the comparison the regular files alone fails.
fn adapter_refusals(
    top: &Path,
    listed: &BTreeSet<String>,
    read: impl FnMut(&Path) -> Vec<u8>,
) -> Vec<String> {
    let standing = match standing(top) {
        Ok(standing) => standing,
        Err(refusal) => return vec![refusal],
    };
    let mut refusals = adapter_held(top, &standing, listed, read);
    refusals.extend(adapter_present(top, &standing, listed));
    refusals
}

/// Writes `text` to `file`, a path from the top of `tree`, and makes the directories above it.
fn written(tree: &Scratch, file: &str, text: &str) {
    let path = tree.0.join(file);
    let directory = path.parent().expect("a file stands in a directory");
    fs::create_dir_all(directory).expect("the directory is made");
    fs::write(path, text).expect("the file is written");
}

/// A tree of its own under the scratch root that holds each of `files`, a path below [`ADAPTER`], with its
/// text. The value's drop removes the tree.
fn planted(files: &[(&str, &str)]) -> Scratch {
    let scratch = Scratch::within(scratch_root(), "listed-inputs");
    for (file, text) in files {
        written(&scratch, &format!("{ADAPTER}/{file}"), text);
    }
    scratch
}

/// Makes `link`, a path below [`ADAPTER`] of `tree`, a symbolic link that names `target`.
fn linked(tree: &Scratch, link: &str, target: &str) {
    let link = tree.0.join(ADAPTER).join(link);
    std::os::unix::fs::symlink(target, link).expect("the link is made");
}

/// Makes `name` an entry of [`ADAPTER`] of `tree` that is a socket: neither a regular file, a directory nor
/// a link. The socket is bound by its name below the descriptor of the directory, since a socket's address
/// holds fewer bytes than the path of a scratch tree can have. The entry stays when the listener is dropped.
fn socketed(tree: &Scratch, name: &str) {
    let directory = fs::File::open(tree.0.join(ADAPTER)).expect("the directory opens");
    let held = std::os::fd::AsRawFd::as_raw_fd(&directory);
    let bound = std::os::unix::net::UnixListener::bind(format!("/proc/self/fd/{held}/{name}"));
    drop(bound.expect("the socket is bound"));
}

/// Makes `name` an entry of [`ADAPTER`] of `tree` that is a FIFO: neither a regular file, a directory nor
/// a link. No process holds it open, so an open of it for reading has no end.
fn fifoed(tree: &Scratch, name: &str) {
    let fifo = tree.0.join(ADAPTER).join(name);
    let name = std::ffi::CString::new(fifo.to_str().expect("UTF-8")).expect("no NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

/// The whole text of the panic that ends `floor`, a call of the floor. The unwind of that call alone is
/// caught. Where the call returns, this function panics with the lines that it returned, and where the
/// panic carries no text, it panics as well: a case that compares the text passes on that text alone.
fn panic_text(floor: impl FnOnce() -> Vec<String>) -> String {
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(floor));
    let payload = caught.expect_err("the floor's read of the manifest ends in a panic");
    let text = payload.downcast::<String>();
    *text.expect("the panic carries a text")
}

/// The rows of `files`, paths below [`ADAPTER`], as a list gives them.
fn rows(files: &[&str]) -> BTreeSet<String> {
    let rows = files.iter().map(|file| format!("{ADAPTER}/{file}"));
    rows.collect()
}

/// Writes the manifest of `tree` so that it names `root`, a file of the adapter's directory, as the root
/// of the end-to-end program. Where that file stands with a row, the floor gives the tree no line, and the
/// joined function's answer is the comparison's.
fn rooted_at(tree: &Scratch, root: &str) {
    let manifest =
        format!("[[bin]]\nname = \"kestrike-end-to-end\"\npath = \"benches/end_to_end/{root}\"\n");
    written(tree, "crates/kestrike/Cargo.toml", &manifest);
}

/// Each regular file that stands under the adapter's directory of the checkout, at any depth, and is no
/// test file has a row in the list of the checkout's workload file; each row below the directory names a
/// regular file that stands there and is no test file; and no line of a file with such a row holds the text
/// `fixture`, or the text `_tests` directly behind no gate line. No entry under the directory is of another
/// kind than a regular file or a directory, each directory on the way from the checkout's top down to the
/// adapter's directory is a directory and no link, and the root of the end-to-end program, which the cache
/// crate's manifest names, is a regular file of the directory with a row. The list is read ahead of each
/// look at a directory. A case that walks the three tool directories alone passes a measuring file that is
/// added here with no row, a case that compares the count of the directory's files with the count of its
/// rows passes a file that takes the place of another, and a case that holds the directory and the list to
/// each other alone passes a tree that has lost both.
#[test]
fn the_adapter_s_directory_and_the_list_name_the_same_measuring_files() {
    let top = top();
    let listed = listed(&top);
    let refusals = adapter_refusals(&top, &listed, plain);
    assert!(
        refusals.is_empty(),
        "the list of {WORKLOAD} and the adapter's directory do not hold each other:\n{}",
        refusals.join("\n")
    );
}

/// A measuring file with no row is refused in the directory and in a directory below it, where a walk of
/// the directory's own entries alone passes the second. The test files beside them, by their names at both
/// depths and under `fixture/`, need no row of [`adapter_held`]. `deeper/fixture/plan`, `fixtures.rs`
/// and `deeper_tests/page.rs` are no test files, where a rule that looks for either text anywhere in the
/// path passes them. The joined function gives the tree the same five lines beside a manifest that names
/// the listed `mod.rs` as the root, where a join that hands the comparison the entries of the directory's
/// own depth alone loses the three lines on a file below.
#[test]
fn a_measuring_file_that_the_list_lacks_is_refused_in_the_adapter_s_directory_and_below_it() {
    let files = [
        "mod.rs",
        "page.rs",
        "deeper/page.rs",
        "mod_tests.rs",
        "deeper/page_tests.rs",
        "fixture/plan",
        "deeper/fixture/plan",
        "fixtures.rs",
        "deeper_tests/page.rs",
    ];
    let tree = planted(&files.map(|file| (file, "")));
    rooted_at(&tree, "mod.rs");
    let lacked = [
        "deeper/fixture/plan",
        "deeper/page.rs",
        "deeper_tests/page.rs",
        "fixtures.rs",
        "page.rs",
    ];
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["mod.rs"]), plain),
        lacked.map(|file| format!("{ADAPTER}/{file}: the list lacks the file"))
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["mod.rs"]), plain),
        lacked.map(|file| format!("{ADAPTER}/{file}: the list lacks the file"))
    );
}

/// A row whose file is gone is refused, beside the file that the list lacks: the directory holds as many
/// measuring files as the list has rows below it, so a comparison of the two counts passes the pair. The
/// joined function gives the tree the same two lines beside a manifest that names the listed `mod.rs` as
/// the root, where a join that hands the comparison only the rows that stand, and the floor the list
/// whole, loses the line on the row.
#[test]
fn a_row_whose_file_is_gone_is_refused_where_the_two_counts_agree() {
    let tree = planted(&[("mod.rs", ""), ("page.rs", "")]);
    rooted_at(&tree, "mod.rs");
    assert_eq!(
        adapter_held(
            &tree.0,
            &walked(&tree.0),
            &rows(&["mod.rs", "gone.rs"]),
            plain
        ),
        [
            format!("{ADAPTER}/gone.rs: the list names the file, which does not stand"),
            format!("{ADAPTER}/page.rs: the list lacks the file"),
        ]
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["mod.rs", "gone.rs"]), plain),
        [
            format!("{ADAPTER}/gone.rs: the list names the file, which does not stand"),
            format!("{ADAPTER}/page.rs: the list lacks the file"),
        ]
    );
}

/// A row of a test file is refused, by the file's name and under `fixture/`, where a comparison that takes
/// the test files out of the directory and out of the list alike passes both rows. The joined function
/// gives the tree the same two lines beside a manifest that names the listed `mod.rs` as the root, where
/// a join that takes the rows of test files out of the list that it hands the comparison gives none.
#[test]
fn a_row_of_a_test_file_is_refused_by_its_name_and_under_fixture() {
    let files = ["mod.rs", "mod_tests.rs", "fixture/plan"];
    let tree = planted(&files.map(|file| (file, "")));
    rooted_at(&tree, "mod.rs");
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&files), plain),
        [
            format!("{ADAPTER}/fixture/plan: the list names a test file"),
            format!("{ADAPTER}/mod_tests.rs: the list names a test file"),
        ]
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&files), plain),
        [
            format!("{ADAPTER}/fixture/plan: the list names a test file"),
            format!("{ADAPTER}/mod_tests.rs: the list names a test file"),
        ]
    );
}

/// The listed `mod.rs` is refused at each line that holds the text `fixture`, in a literal at line 1, in a
/// comment at line 3 and in the declaration of a module at line 4, where a comparison of the paths alone
/// passes the file and the fixture it reads passes as a test file. The joined function gives the tree the
/// same three lines beside a manifest that names the listed `mod.rs` as the root, where a join that asks
/// its reader for the file and hands the comparison an empty text gives none.
///
/// In a second tree the text stands in a listed file that is not the root, on the first line of `page.rs`,
/// beside the listed root `mod.rs`, which is empty. The comparison and the joined function give the one
/// line on `page.rs`, where a join that hands the comparison the root's text and an empty one for each
/// other listed file gives none.
#[test]
fn a_listed_file_that_names_a_path_under_fixture_is_refused() {
    let text = "const PLAN: &str = include_str!(\"fixture/plan\");\nmod page;\n\
                // The tape of the cases is fixture/tape.\nmod fixture;\n";
    let tree = planted(&[("mod.rs", text), ("fixture/plan", "")]);
    rooted_at(&tree, "mod.rs");
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["mod.rs"]), plain),
        [1, 3, 4].map(|line| format!("{ADAPTER}/mod.rs: line {line} holds the text fixture"))
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["mod.rs"]), plain),
        [1, 3, 4].map(|line| format!("{ADAPTER}/mod.rs: line {line} holds the text fixture"))
    );

    let tree = planted(&[("mod.rs", ""), ("page.rs", "// fixture\n")]);
    rooted_at(&tree, "mod.rs");
    let listed = rows(&["mod.rs", "page.rs"]);
    let line = ["crates/kestrike/benches/end_to_end/page.rs: line 1 holds the text fixture"];
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &listed, plain),
        line
    );
    assert_eq!(adapter_refusals(&tree.0, &listed, plain), line);
}

/// The listed `mod.rs` is refused at each line that holds the text `_tests` and stands directly behind no
/// gate line: line 3, behind line 2, and line 5, behind line 4, `#[cfg(any(test, unix))]`. Line 2, directly
/// behind the gate line at line 1, passes. A look at the names of the files alone passes all three, and
/// each test file passes with no row. The joined function gives the tree the same two lines beside a
/// manifest that names the listed `mod.rs` as the root, where a join that asks its reader for the file and
/// hands the comparison an empty text gives none.
#[test]
fn a_listed_file_that_names_a_test_file_behind_no_cfg_test_is_refused() {
    let text = "#[cfg(test)]\nmod page_tests;\nmod double_tests;\n\
                #[cfg(any(test, unix))]\nmod hosted_tests;\n";
    let files = [
        ("mod.rs", text),
        ("page_tests.rs", ""),
        ("double_tests.rs", ""),
        ("hosted_tests.rs", ""),
    ];
    let tree = planted(&files);
    rooted_at(&tree, "mod.rs");
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["mod.rs"]), plain),
        [3, 5].map(|line| {
            format!(
                "{ADAPTER}/mod.rs: line {line} holds the text _tests behind no line #[cfg(test)]"
            )
        })
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["mod.rs"]), plain),
        [3, 5].map(|line| {
            format!(
                "{ADAPTER}/mod.rs: line {line} holds the text _tests behind no line #[cfg(test)]"
            )
        })
    );
}

/// An entry under the adapter's directory that is neither a regular file nor a directory is refused by its
/// own name, and the comparison asks its reader for no such entry. A link with a row, `linked.rs`, is
/// refused where the file that it names is a regular file with a row of its own: a walk that takes every
/// entry that is no directory as a file passes the row as the file that the link names, and a helper that
/// admits a listed link where its target has a row as well, and turns every other link away without
/// reading it, gives no line for the link. A link with no row is refused in the same words, where a
/// refusal that a row alone brings names it as a file that the list lacks, and a link with a test file's
/// name is refused, where a rule that takes the test files first passes it. A link to a directory is
/// refused and the directory behind it is not walked, where a walk that reads an entry's kind through the
/// link refuses a file below it instead. A row of a link whose target does not stand is refused in the
/// same words. An entry of another kind than a link, a socket under a test file's name with no row, is
/// refused in the same words, where a walk that turns links alone away, or that takes a socket for a
/// regular file, takes the entry for a test file and passes it. A walk that knows a socket and no other
/// entry that is neither a file, a directory nor a link passes this case; the case of the FIFO holds it.
///
/// A second link with a row, `watched.rs`, names `fixture/plan`, a file with no row. The helper is handed a
/// reader that holds the texts of the two regular files with a row, `mod.rs` and `page.rs`, itself, both
/// empty as the files are, and opens nothing. It notes each path that it is asked for, and a path that is
/// neither of the two ends the case at once. Across the helper's calls of the case the notes are those two
/// paths and no link, whichever file a link names: a helper that reads a listed link through its reader
/// and throws the text away gives the same lines and asks the reader for the link's path. The reader is
/// not asked for the socket.
///
/// The joined function is asked beside the comparison at each of the three steps, beside a manifest that
/// names the listed `mod.rs` as the root, with the same reader, and gives the same lines: a join that
/// hands the comparison the regular files alone gives a link with no row, and the socket, no line, and a
/// link with a row the line of a file that does not stand.
///
/// The notes hold the paths that the comparison asks its reader for, and no open. The case watches
/// `fixture/plan` itself, by its inode, for events of opens across the six calls and counts
/// none, where a helper that opens a listed link by a read of its own and throws the text away gives the
/// same lines and the same notes. It then reads the file once itself and counts one event, so a watch
/// that sees nothing does not pass. Two opens with no other event between them can read as one event, and
/// a count of 0 says nothing of another file, `page.rs` among them.
///
/// The watch is an inotify watch of [`crate::measure`], so the blocks on it are built where that module is
/// built, on 64-bit Linux for x86-64 and aarch64. There a host that gives no watch is named on standard
/// error where the error is one that the module's `held` takes, and any other error ends the case. On
/// another target one line on standard error says that the opens are unobserved. A run without a watch
/// counted nothing, which is no count of 0: it holds the lines and the notes alone.
#[test]
fn a_link_below_the_adapter_s_directory_is_refused_by_its_own_name_and_no_reader_is_asked_for_it() {
    let tree = planted(&[
        ("mod.rs", ""),
        ("page.rs", ""),
        ("fixture/plan", "fixture\n"),
    ]);
    rooted_at(&tree, "mod.rs");
    for (link, target) in [
        ("linked.rs", "page.rs"),
        ("loose.rs", "page.rs"),
        ("linked_tests.rs", "page.rs"),
        ("deeper", "fixture"),
        ("watched.rs", "fixture/plan"),
    ] {
        linked(&tree, link, target);
    }
    let refused = |entry: &str| {
        format!(
            "crates/kestrike/benches/end_to_end/{entry}: neither a regular file nor a directory"
        )
    };
    let held = ["mod.rs", "page.rs"].map(|file| tree.0.join(ADAPTER).join(file));
    #[cfg(all(
        target_pointer_width = "64",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    let watched = {
        let plan = tree.0.join(ADAPTER).join("fixture/plan");
        let watch = crate::measure::Opens::of(&plan, libc::IN_OPEN);
        let opens = crate::measure::held("a link below the adapter's directory", watch);
        opens.map(|opens| (opens, plan))
    };
    #[cfg(not(all(
        target_pointer_width = "64",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    eprintln!(
        "a link below the adapter's directory: the opens are unobserved, the target builds no watch"
    );
    let mut asked = BTreeSet::new();
    let mut noting = |path: &Path| {
        let regular = held.iter().any(|held| held == path);
        let asks = "the helper asks its reader for";
        assert!(
            regular,
            "{asks} {}, no regular file with a row",
            path.display()
        );
        asked.insert(path.to_owned());
        Vec::new()
    };
    assert_eq!(
        adapter_held(
            &tree.0,
            &walked(&tree.0),
            &rows(&["mod.rs", "page.rs", "linked.rs", "watched.rs"]),
            &mut noting
        ),
        [
            "deeper",
            "linked.rs",
            "linked_tests.rs",
            "loose.rs",
            "watched.rs"
        ]
        .map(refused)
    );
    assert_eq!(
        adapter_refusals(
            &tree.0,
            &rows(&["mod.rs", "page.rs", "linked.rs", "watched.rs"]),
            &mut noting
        ),
        [
            "deeper",
            "linked.rs",
            "linked_tests.rs",
            "loose.rs",
            "watched.rs"
        ]
        .map(refused)
    );
    linked(&tree, "gone.rs", "absent.rs");
    let listed = rows(&["mod.rs", "page.rs", "linked.rs", "gone.rs", "watched.rs"]);
    let links = [
        "deeper",
        "gone.rs",
        "linked.rs",
        "linked_tests.rs",
        "loose.rs",
        "watched.rs",
    ];
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &listed, &mut noting),
        links.map(refused)
    );
    assert_eq!(
        adapter_refusals(&tree.0, &listed, &mut noting),
        links.map(refused)
    );
    socketed(&tree, "socket_tests.rs");
    let entries = [
        "deeper",
        "gone.rs",
        "linked.rs",
        "linked_tests.rs",
        "loose.rs",
        "socket_tests.rs",
        "watched.rs",
    ];
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &listed, &mut noting),
        entries.map(refused)
    );
    assert_eq!(
        adapter_refusals(&tree.0, &listed, &mut noting),
        entries.map(refused)
    );
    #[cfg(all(
        target_pointer_width = "64",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    if let Some((mut opens, plan)) = watched {
        assert_eq!(
            opens.taken(),
            0,
            "the helper opened the file that a listed link names"
        );
        fs::read(plan).expect("the plan reads");
        assert_eq!(opens.taken(), 1, "the watch counts one open of the plan");
    }
    assert_eq!(
        Vec::from_iter(asked),
        held,
        "the helper asks its reader for each regular file with a row and for no other path"
    );
}

/// The variable that names, to the child that the FIFO's case starts, the top of the tree that the case
/// planted, where the token of that start stands.
const FIFO_TREE: &str = "KESTRIKE_LISTED_INPUTS_FIFO_TREE";

/// The line that the started child prints behind its assertion.
const FIFO_REFUSED: &str = "the comparison refused the FIFO by its own name";

/// The time that the started child has from its start to its end. It must not pass: it holds the start
/// of the test executable beside the comparison, and it stops a child whose read blocks on the FIFO,
/// which has no end.
const CHILD: std::time::Duration = std::time::Duration::from_secs(60);

/// A FIFO with no writer under a test file's name, `bound_tests.rs`, with no row, is refused by its own
/// name beside a regular file with a row, where a walk that knows a link and a socket and no other entry
/// that is neither a file nor a directory takes it for a test file and passes it. An open of such a FIFO
/// for reading has no end, so the comparison is asked in a child: the case starts the test executable once
/// more for this one case, under the bound [`CHILD`], and a helper whose read of the entry blocks
/// ends the case in the panic of that bound. Ahead of the start the case puts a token of [`crate::restart`]
/// at the top of its tree, which is no entry of the adapter's directory. The started process that takes
/// the token is the child: it holds the tree that [`FIFO_TREE`] names to the FIFO's one line and prints
/// [`FIFO_REFUSED`] behind that assertion. A process whose variable names no directory, or a directory in
/// which it finds no token that its parent wrote, plants a tree of its own and runs the whole case; a
/// token's place that it cannot read ends its case in a panic. The pass is the child's own assertion: the
/// child exits with success and prints [`FIFO_REFUSED`] behind it. A child that ends quietly, one that
/// runs no case among them, prints no such line.
#[test]
fn a_fifo_with_no_writer_under_a_test_file_s_name_is_refused_by_its_own_name_in_a_bounded_child() {
    if let Some(top) = crate::restart::started_again(FIFO_TREE) {
        assert_eq!(
            adapter_held(&top, &walked(&top), &rows(&["mod.rs"]), plain),
            [
                "crates/kestrike/benches/end_to_end/bound_tests.rs: neither a regular file nor a directory"
            ]
        );
        println!("{FIFO_REFUSED}");
        return;
    }
    let tree = planted(&[("mod.rs", "")]);
    fifoed(&tree, "bound_tests.rs");
    crate::restart::expect_child(&tree.0);
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    let own = "a_fifo_with_no_writer_under_a_test_file_s_name_is_refused_by_its_own_name_in_a_bounded_child";
    let case = crate::case_id(module_path!(), own);
    command
        .args(["--exact", &case, "--nocapture", "--test-threads", "1"])
        .env(FIFO_TREE, &tree.0);
    let output = crate::restart::bounded(command, CHILD);
    let shown = String::from_utf8_lossy(&output.stdout);
    let failed = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{}: {shown}{failed}",
        output.status
    );
    assert!(shown.contains(FIFO_REFUSED), "{shown}");
}

/// Each directory on the way from the tree's top down to the adapter's directory is looked at through no
/// link, ahead of the walk. A tree whose adapter's directory holds the root with its row passes. The same
/// files are then reached through a link: the directory at one of the four places is moved aside, and a
/// link onto it stands at its name. In a fifth tree a plain file stands at `crates/kestrike/benches`, where
/// the directory stood. The tree is refused by the place's own name, in one line and with no panic, and
/// the reader is asked for nothing. The joined function is asked twice. At the first call the manifest
/// still parses: a walk that opens the directory by its name follows the link, passes the tree and fails
/// there by its own answer, and so does a helper that gives the place's line and then asks its reader for
/// the root. Ahead of the second call the manifest is written anew, by its name, as a text
/// that does not parse: a function that reads and parses the manifest ahead of the walk's answer ends the
/// case there in the panic of the parser. A walk that turns links alone away goes on to list a directory
/// below the plain file and ends the case at the first call.
#[test]
fn a_link_on_the_way_down_to_the_adapter_s_directory_is_refused_by_its_own_name_and_not_followed() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";
    let listed = rows(&["kestrike-end-to-end.rs"]);
    for (place, aside, link) in [
        ("crates", "crates.aside", true),
        ("crates/kestrike", "kestrike.aside", true),
        ("crates/kestrike/benches", "benches.aside", true),
        (
            "crates/kestrike/benches/end_to_end",
            "end_to_end.aside",
            true,
        ),
        ("crates/kestrike/benches", "benches.aside", false),
    ] {
        let tree = planted(&[("kestrike-end-to-end.rs", "")]);
        written(&tree, "crates/kestrike/Cargo.toml", manifest);
        assert_eq!(adapter_refusals(&tree.0, &listed, plain), [""; 0]);
        let stood = tree.0.join(place);
        fs::rename(&stood, stood.with_file_name(aside)).expect("the directory moves aside");
        if link {
            std::os::unix::fs::symlink(aside, stood).expect("the link is made");
        } else {
            fs::write(stood, "").expect("the file is written");
        }
        let asked_of_the_joined_function = || {
            let mut asked = Vec::new();
            let noting = |path: &Path| {
                asked.push(path.to_owned());
                Vec::new()
            };
            (adapter_refusals(&tree.0, &listed, noting), asked)
        };
        let line =
            format!("{place}: a link or no directory on the way down to the adapter's files");
        let refused = (vec![line], Vec::<PathBuf>::new());
        let first = asked_of_the_joined_function();
        assert_eq!(first, refused, "{place}: the manifest parses");
        written(&tree, "crates/kestrike/Cargo.toml", "[[bin]\n");
        let second = asked_of_the_joined_function();
        assert_eq!(second, refused, "{place}: the manifest does not parse");
    }
}

/// The joined function hands the floor the entries that the comparison had. The tree holds one measuring
/// file with its row, and the manifest names a root that neither stands nor has a row. The case's reader,
/// which the comparison asks for the listed file behind the walk, moves `crates/kestrike/benches` aside.
/// The floor's two lines come from the entries of the walk that was made ahead of the move, where a floor
/// that walks again finds the place gone, takes the look that fails for a floor that passed and gives no
/// line. The case holds the entries of that walk and counts no walks: a function that walks twice ahead of
/// its first request to the reader passes it.
///
/// The place then does not stand, and the manifest is written anew as a text that does not parse. The
/// joined function gives the place's one line, with the system's error behind the place's name and in
/// other words than those of a link, and the reader is asked for nothing. A function that reads and parses
/// the manifest ahead of the walk's answer ends the case in the panic of the parser. The case holds one
/// error of the system, that of a path that does not stand, in the English words that the C library gives
/// it.
///
/// In a second tree the manifest names a root that stands under a test file's name, `root_tests.rs`, with
/// no row, beside the listed file, and the reader moves the same place aside. The entries of the walk that
/// was made ahead of the move hold the root, so the floor gives its one line on the row, where a floor
/// that walks again behind the move and takes the look that fails for an empty directory gives its line on
/// the file as well. A floor that walks again ahead of the reader's first request passes both trees.
#[test]
fn the_joined_function_walks_once_and_names_a_place_that_does_not_stand_with_the_system_s_error() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";
    let tree = planted(&[("mod.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let listed = rows(&["mod.rs"]);
    let benches = tree.0.join("crates/kestrike/benches");
    let mut asked = Vec::new();
    let moving = |path: &Path| {
        asked.push(path.to_owned());
        let aside = benches.with_file_name("benches.aside");
        fs::rename(&benches, aside).expect("the directory moves aside");
        Vec::new()
    };
    assert_eq!(
        adapter_refusals(&tree.0, &listed, moving),
        [
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );
    assert_eq!(asked, [tree.0.join(ADAPTER).join("mod.rs")]);

    written(&tree, "crates/kestrike/Cargo.toml", "[[bin]\n");
    let mut asked = Vec::new();
    let noting = |path: &Path| {
        asked.push(path.to_owned());
        Vec::new()
    };
    assert_eq!(
        adapter_refusals(&tree.0, &listed, noting),
        [
            "crates/kestrike/benches: No such file or directory (os error 2): the path cannot be looked at on the way down to the adapter's files"
        ]
    );
    assert_eq!(asked, [""; 0].map(PathBuf::from));

    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/root_tests.rs\"\n";
    let tree = planted(&[("mod.rs", ""), ("root_tests.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let benches = tree.0.join("crates/kestrike/benches");
    let mut asked = Vec::new();
    let moving = |path: &Path| {
        asked.push(path.to_owned());
        let aside = benches.with_file_name("benches.aside");
        fs::rename(&benches, aside).expect("the directory moves aside");
        Vec::new()
    };
    assert_eq!(
        adapter_refusals(&tree.0, &listed, moving),
        [
            "crates/kestrike/benches/end_to_end/root_tests.rs: the list lacks the root of kestrike-end-to-end"
        ]
    );
    assert_eq!(asked, [tree.0.join(ADAPTER).join("mod.rs")]);
}

/// A tree in which no measuring file stands under the adapter's directory and no row names one is refused,
/// also where test files remain: the directory and the list hold each other there, and the root that the
/// manifest names for the end-to-end program neither stands nor has a row. A comparison of the directory
/// with the list alone passes that tree. A tree in which the root stands with its row passes the floor, by
/// the `bin` table of the program's name and not by the manifest's first table. A root that the manifest
/// names outside the directory is refused where it stands with a row, where a floor that asks whether the
/// named file stands passes it. The joined function gives that tree the same one line, where a join that
/// skips the floor where the root has a row gives it none. The tree of test files alone gets the floor's
/// two lines from the joined function, where a function that holds the directory and the list to each
/// other and asks no floor gives it none.
#[test]
fn a_directory_and_a_list_that_are_both_empty_are_refused_by_the_root_that_the_manifest_names() {
    let manifest = |root: &str| {
        format!(
            "[[bin]]\nname = \"kestrike-measure\"\npath = \"src/bin/kestrike-measure.rs\"\n\n\
             [[bin]]\nname = \"kestrike-end-to-end\"\npath = \"{root}\"\n"
        )
    };
    let inside = manifest("benches/end_to_end/kestrike-end-to-end.rs");
    let root = "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";
    let absent = "the root of kestrike-end-to-end is no regular file below the adapter's directory";

    let tree = planted(&[("mod_tests.rs", ""), ("fixture/plan", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", &inside);
    let standing = walked(&tree.0);
    assert_eq!(adapter_held(&tree.0, &standing, &rows(&[]), plain), [""; 0]);
    assert_eq!(
        adapter_present(&tree.0, &standing, &rows(&[])),
        [
            format!("{root}: {absent}"),
            format!("{root}: the list lacks the root of kestrike-end-to-end"),
        ]
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&[]), plain),
        [
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );

    let tree = planted(&[("kestrike-end-to-end.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", &inside);
    let listed = rows(&["kestrike-end-to-end.rs"]);
    assert_eq!(adapter_present(&tree.0, &walked(&tree.0), &listed), [""; 0]);

    let outside = "crates/kestrike/src/bin/kestrike-inspect.rs";
    let tree = planted(&[("mod_tests.rs", "")]);
    let named = manifest("src/bin/kestrike-inspect.rs");
    written(&tree, "crates/kestrike/Cargo.toml", &named);
    written(&tree, outside, "");
    let listed = BTreeSet::from([outside.to_owned()]);
    let refused = [format!("{outside}: {absent}")];
    assert_eq!(adapter_present(&tree.0, &walked(&tree.0), &listed), refused);
    assert_eq!(adapter_refusals(&tree.0, &listed, plain), refused);
}

/// The joined function gives the comparison's lines and, behind them, the floor's,
/// also under a list that is not empty: a measuring file stands with no row beside a listed one, and the
/// root that the manifest names neither stands nor has a row. The comparison's line stands first, though
/// the root's path sorts ahead of the file's. A function that gives the floor's lines alone loses the
/// first line, a function that asks the floor only where the list is empty loses the other two, and a
/// function that joins the two halves in the other order gives the floor's two lines first.
#[test]
fn the_joined_function_gives_the_comparison_s_line_ahead_of_the_floor_s_two_lines() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";
    let tree = planted(&[("mod.rs", ""), ("page.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["mod.rs"]), plain),
        [
            "crates/kestrike/benches/end_to_end/page.rs: the list lacks the file",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );
}

/// The joined function asks the floor where the comparison passes under a list
/// that is not empty, and gives the comparison's line alone where the floor passes. In the first tree the
/// adapter's directory stands and is empty, the manifest names the root and the list holds one row, outside
/// the directory: the comparison gives no line and the floor its two, where a function that returns once
/// the comparison passes under a list that is not empty gives none. In the second tree the root stands
/// with its row beside a file with no row: the comparison gives its one line and the floor none, where a
/// function that asks the floor under an empty list in place of its own gives the line on the root's row
/// as well.
#[test]
fn the_joined_function_asks_the_floor_under_a_list_of_another_row_and_is_silent_where_it_passes() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n";
    let tree = planted(&[]);
    fs::create_dir_all(tree.0.join(ADAPTER)).expect("the directory is made");
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let outside = BTreeSet::from(["crates/kestrike/src/lib.rs".to_owned()]);
    assert_eq!(
        adapter_refusals(&tree.0, &outside, plain),
        [
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );

    let tree = planted(&[("kestrike-end-to-end.rs", ""), ("page.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["kestrike-end-to-end.rs"]), plain),
        ["crates/kestrike/benches/end_to_end/page.rs: the list lacks the file"]
    );
}

/// A row below a directory beside the adapter's, whose name the adapter's name opens, is left alone, and a
/// row whose name the name of a standing file opens is refused as a file that does not stand. A helper
/// that takes a row for the directory's by the directory's name, with no `/` behind it, refuses the first
/// as a file that does not stand, and a helper that takes a row as standing where a standing file's path
/// opens it passes the second. The joined function gives the tree the same one line beside a manifest
/// that names the listed `mod.rs` as the root, where a join that takes out of the comparison's list a row
/// whose path a standing file's path opens gives none.
#[test]
fn a_row_below_a_sibling_directory_is_left_alone_and_a_row_that_a_standing_name_opens_is_refused() {
    let tree = planted(&[("mod.rs", ""), ("page.rs", "")]);
    rooted_at(&tree, "mod.rs");
    let listed = [
        "crates/kestrike/benches/end_to_end/mod.rs",
        "crates/kestrike/benches/end_to_end/page.rs",
        "crates/kestrike/benches/end_to_end/page.rs.old",
        "crates/kestrike/benches/end_to_end_extra/page.rs",
    ];
    assert_eq!(
        adapter_held(
            &tree.0,
            &walked(&tree.0),
            &listed.map(str::to_owned).into(),
            plain
        ),
        [
            "crates/kestrike/benches/end_to_end/page.rs.old: the list names the file, which does not stand"
        ]
    );
    assert_eq!(
        adapter_refusals(&tree.0, &listed.map(str::to_owned).into(), plain),
        [
            "crates/kestrike/benches/end_to_end/page.rs.old: the list names the file, which does not stand"
        ]
    );
}

/// A file that stands under the adapter's directory with no row is refused where its name opens with the
/// name of a file that has one: `page.rs.old` beside the listed `page.rs`. A helper that takes a standing
/// file as listed where a row's path opens its path passes the second file. The joined function gives the
/// tree the same one line beside a manifest that names the listed `page.rs` as the root, where a join that
/// takes out of the comparison's entries a file whose path a row's path opens gives none.
#[test]
fn a_standing_file_whose_name_a_row_s_name_opens_is_refused_as_a_file_that_the_list_lacks() {
    let tree = planted(&[("page.rs", ""), ("page.rs.old", "")]);
    rooted_at(&tree, "page.rs");
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["page.rs"]), plain),
        ["crates/kestrike/benches/end_to_end/page.rs.old: the list lacks the file"]
    );
    assert_eq!(
        adapter_refusals(&tree.0, &rows(&["page.rs"]), plain),
        ["crates/kestrike/benches/end_to_end/page.rs.old: the list lacks the file"]
    );
}

/// The floor asks for the root of the `bin` table that carries the program's name, also where that table
/// stands ahead of another one: the second table's file stands under the adapter's directory with a row,
/// and the named root neither stands nor has a row. A floor that takes any measuring file with a row passes
/// that tree, and so does a floor that takes the manifest's last `bin` table.
#[test]
fn the_floor_asks_for_the_named_root_where_another_bin_table_s_file_stands_with_a_row() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n\n\
                    [[bin]]\nname = \"kestrike-measure\"\npath = \"benches/end_to_end/measure.rs\"\n";
    let tree = planted(&[("measure.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    assert_eq!(
        adapter_present(&tree.0, &walked(&tree.0), &rows(&["measure.rs"])),
        [
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );
}

/// The floor reads the root in the manifest's spelling and asks for a regular file. It joins the table's
/// `path`, as written, to the cache crate's directory and looks that text up among the standing paths and
/// the rows. A `path` that opens with `./` names no standing path, and no row in the plain spelling: it is
/// refused as a root that neither stands nor has a row where the file stands with a row under its plain
/// path, and a floor that takes the dots out of the root for one of its two looks alone gives one of the
/// two lines. A row in
/// the same dotted spelling would be found, and no case plants one. The root as a link, with a row, is no
/// root either, where a floor that asks for any entry at the root's path passes the link.
#[test]
fn the_floor_reads_the_root_as_the_manifest_spells_it_and_asks_for_a_regular_file() {
    let manifest =
        |root: &str| format!("[[bin]]\nname = \"kestrike-end-to-end\"\npath = \"{root}\"\n");
    let tree = planted(&[("kestrike-end-to-end.rs", "")]);
    let spelled = manifest("./benches/end_to_end/kestrike-end-to-end.rs");
    written(&tree, "crates/kestrike/Cargo.toml", &spelled);
    assert_eq!(
        adapter_present(
            &tree.0,
            &walked(&tree.0),
            &rows(&["kestrike-end-to-end.rs"])
        ),
        [
            "crates/kestrike/./benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory",
            "crates/kestrike/./benches/end_to_end/kestrike-end-to-end.rs: the list lacks the root of kestrike-end-to-end",
        ]
    );

    let tree = planted(&[("measure.rs", "")]);
    let plain = manifest("benches/end_to_end/kestrike-end-to-end.rs");
    written(&tree, "crates/kestrike/Cargo.toml", &plain);
    linked(&tree, "kestrike-end-to-end.rs", "measure.rs");
    assert_eq!(
        adapter_present(
            &tree.0,
            &walked(&tree.0),
            &rows(&["measure.rs", "kestrike-end-to-end.rs"])
        ),
        [
            "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs: the root of kestrike-end-to-end is no regular file below the adapter's directory"
        ]
    );
}

/// The floor asks for the row of a root that stands as a regular file. The manifest names the root under a
/// test file's name, which the comparison leaves alone with no row: under a measuring file's name the
/// comparison refuses the same file as one that the list lacks. The comparison gives this tree no line,
/// and the floor's own function gives its one line on the missing row and no other. A floor that is
/// content once it has found a regular root passes the tree. The joined function
/// gives the same one line, where a join that hands the floor the standing files in the place of the list
/// finds the root among them and gives none.
#[test]
fn the_floor_asks_for_the_row_of_a_root_that_stands_as_a_regular_file() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/root_tests.rs\"\n";
    let tree = planted(&[("mod.rs", ""), ("root_tests.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let listed = rows(&["mod.rs"]);
    let standing = walked(&tree.0);
    assert_eq!(adapter_held(&tree.0, &standing, &listed, plain), [""; 0]);
    let lacked = "crates/kestrike/benches/end_to_end/root_tests.rs: the list lacks the root of kestrike-end-to-end";
    assert_eq!(adapter_present(&tree.0, &standing, &listed), [lacked]);
    assert_eq!(adapter_refusals(&tree.0, &listed, plain), [lacked]);
}

/// The floor's read of the manifest ends in a panic where no `bin` table carries the program's name with a
/// `path`: a read that takes another table's file there, or no file, gives the floor a root that the
/// manifest does not name. One table carries the name, and the panic gives the count 1, where a read that
/// counts the tables of the name that state a `path` gives 0. The case compares the panic's whole text, as
/// the three cases below do: a text that holds the expected one and more, a count of 10 for 1 among them,
/// is no pass.
#[test]
fn a_manifest_with_no_bin_table_of_the_program_s_name_and_a_path_ends_the_floor_s_read() {
    let manifest = "[[bin]]\nname = \"kestrike-measure\"\npath = \"benches/end_to_end/measure.rs\"\n\n\
                    [[bin]]\nname = \"kestrike-end-to-end\"\n";
    let tree = planted(&[("measure.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let (standing, listed) = (walked(&tree.0), rows(&["measure.rs"]));
    assert_eq!(
        panic_text(|| adapter_present(&tree.0, &standing, &listed)),
        "the manifest names the program's root in one bin table; tables of its name: 1"
    );
}

/// The floor's read of the manifest ends in the same panic, with the count 0, where no `bin` table carries
/// the program's name at all: the one table has another name, `kestrike-end-to-end-extra`, which the
/// program's name opens, and a `path`, and its file stands with a row. A read that takes a table where the
/// program's name opens the table's name gives the floor that file for the root and passes the tree. So
/// does a read that asks for a `path` where the named table stands, and takes another table's file where
/// no table carries the name. A read that counts every `bin` table gives 1.
#[test]
fn a_manifest_with_no_bin_table_of_the_program_s_name_at_all_ends_the_floor_s_read() {
    let manifest =
        "[[bin]]\nname = \"kestrike-end-to-end-extra\"\npath = \"benches/end_to_end/measure.rs\"\n";
    let tree = planted(&[("measure.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let (standing, listed) = (walked(&tree.0), rows(&["measure.rs"]));
    assert_eq!(
        panic_text(|| adapter_present(&tree.0, &standing, &listed)),
        "the manifest names the program's root in one bin table; tables of its name: 0"
    );
}

/// The floor's read of the manifest ends in its panic, which gives the count, where two `bin` tables carry
/// the program's name. The first is good: it names a root that stands with a row. The second carries the
/// name and no `path`. A read that takes the root from the first table of the name passes the tree, and so
/// does a read that counts the tables of the name that state a `path`.
#[test]
fn a_manifest_with_two_bin_tables_of_the_program_s_name_ends_the_floor_s_read() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n\n\
                    [[bin]]\nname = \"kestrike-end-to-end\"\n";
    let tree = planted(&[("kestrike-end-to-end.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let (standing, listed) = (walked(&tree.0), rows(&["kestrike-end-to-end.rs"]));
    assert_eq!(
        panic_text(|| adapter_present(&tree.0, &standing, &listed)),
        "the manifest names the program's root in one bin table; tables of its name: 2"
    );
}

/// The floor's read of the manifest ends in its panic, with the count 2, where two `bin` tables carry the
/// program's name and each states a `path` of its own. Both are good: each names a file that stands under
/// the adapter's directory with a row. A read that turns away a table of the name with no `path` and
/// otherwise takes the first table of the name passes the tree, and so does one that takes the last.
#[test]
fn a_manifest_with_two_bin_tables_of_the_program_s_name_and_two_good_paths_ends_the_floor_s_read() {
    let manifest = "[[bin]]\nname = \"kestrike-end-to-end\"\n\
                    path = \"benches/end_to_end/kestrike-end-to-end.rs\"\n\n\
                    [[bin]]\nname = \"kestrike-end-to-end\"\npath = \"benches/end_to_end/measure.rs\"\n";
    let tree = planted(&[("kestrike-end-to-end.rs", ""), ("measure.rs", "")]);
    written(&tree, "crates/kestrike/Cargo.toml", manifest);
    let listed = rows(&["kestrike-end-to-end.rs", "measure.rs"]);
    let standing = walked(&tree.0);
    assert_eq!(
        panic_text(|| adapter_present(&tree.0, &standing, &listed)),
        "the manifest names the program's root in one bin table; tables of its name: 2"
    );
}

/// Lines 2, 5 and 6 of the listed `mod.rs` hold the text `_tests` directly behind no gate line and are
/// refused: line 2 behind line 1, `#[cfg(all(test, unix))]`, which the rule on the three tool directories
/// takes; line 5 behind line 4, `#[allow(dead_code)]`, with a gate line one line further up, at line 3; and
/// line 6, a comment, behind line 5. A rule that reads `all(test, ..)` as the tool directories' rule does
/// passes line 2, a rule that looks further up than one line passes line 5, and a rule that reads code
/// alone passes line 6.
#[test]
fn a_module_of_a_test_file_under_cfg_all_test_is_refused_in_a_listed_file() {
    let text = "#[cfg(all(test, unix))]\nmod page_tests;\n#[cfg(test)]\n#[allow(dead_code)]\n\
                mod double_tests;\n// The cases of the page stand in page_tests.rs.\n";
    let files = [
        ("mod.rs", text),
        ("page_tests.rs", ""),
        ("double_tests.rs", ""),
    ];
    let tree = planted(&files);
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["mod.rs"]), plain),
        [
            "crates/kestrike/benches/end_to_end/mod.rs: line 2 holds the text _tests behind no line #[cfg(test)]",
            "crates/kestrike/benches/end_to_end/mod.rs: line 5 holds the text _tests behind no line #[cfg(test)]",
            "crates/kestrike/benches/end_to_end/mod.rs: line 6 holds the text _tests behind no line #[cfg(test)]",
        ]
    );
}

/// Line 2 of the listed `mod.rs` holds `fixture` directly behind a gate line and is refused, where a rule
/// that lets the gate open both texts passes it. Line 4 holds `_tests` behind line 3, `// #[cfg(test)]`,
/// and is refused, where a rule that looks for the text `#[cfg(test)]` anywhere in the line ahead passes
/// it. Line 6 holds `_tests` behind line 5, a gate line with blanks at both ends, and passes, where a rule
/// that compares the line with its blanks refuses it.
#[test]
fn the_gate_of_the_third_rule_is_the_whole_line_and_opens_the_text_tests_alone() {
    let text = "#[cfg(test)]\nconst PLAN: &str = include_str!(\"fixture/plan\");\n\
                // #[cfg(test)]\nmod page_tests;\n  #[cfg(test)]  \nmod double_tests;\n";
    let files = [
        ("mod.rs", text),
        ("fixture/plan", ""),
        ("page_tests.rs", ""),
        ("double_tests.rs", ""),
    ];
    let tree = planted(&files);
    assert_eq!(
        adapter_held(&tree.0, &walked(&tree.0), &rows(&["mod.rs"]), plain),
        [
            "crates/kestrike/benches/end_to_end/mod.rs: line 2 holds the text fixture",
            "crates/kestrike/benches/end_to_end/mod.rs: line 4 holds the text _tests behind no line #[cfg(test)]",
        ]
    );
}
