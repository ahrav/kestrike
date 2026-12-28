//! One case holds the three measuring tools of the device kind `io2-served` to the files that the kind's
//! workload file lists under `inputs`. The case reads the list through the workload reader, from the workload
//! file of the checkout it runs in, which [`WORKLOAD`] alone names, and it reads each file of the three tool
//! directories whose name does not end in `_tests.rs` through the crate's token reader. It reads the paths of
//! the list and compares no row's digest with its file. It opens no file outside the three directories: of the
//! tools crate's other sources it asks only whether a file stands at a path.
//!
//! [`scan`] states what a file passes. Three ways to a file outside the list pass it: a full path into another
//! crate outside a `use`, an item that a listed module re-exports from a file the list lacks, and a path that a
//! macro builds. The case holds the tools of the checkout to the list of the checkout and nothing more.
//!
//! The scan looks at each entry of a file's token table a fixed number of times. It reads a path up to
//! [`NAMES_MAX`] names and takes one path for a name that a `use` binds, so its work grows with the text and
//! not with the square of it.
//!
//! The case is compiled on Linux, where a file's name is matched by its bytes: on a file system that folds
//! case, a type's name would be found as the file of a module.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::measure::workload::Workload;
use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, LiteralKind};

/// The workload file of the kind whose tools the case holds, from the top of the checkout.
const WORKLOAD: &str = "verification/measurement/targets/workload-io2-served.json";

/// The tools crate's sources, from the top of the checkout.
const SOURCES: &str = "crates/kestrike-tools/src";

/// The three tool directories under `tools/` of [`SOURCES`], each with a path the case plants ahead of the
/// directory's root and the file of that path under [`SOURCES`], which the list lacks.
const TOOLS: [(&str, &str, &str); 3] = [
    ("measure_drive", "crate::args", "args.rs"),
    (
        "measure_pair",
        "crate::hit_gate::generator",
        "hit_gate/generator.rs",
    ),
    ("measure_raw_pair", "crate::git", "git.rs"),
];

/// The names a `use` opens with, beside a module the file itself declares.
const ROOTS: [&str; 5] = ["std", "core", "self", "super", "crate"];

/// The names no file holds: each loads a file by a path the scan does not read.
const LOADERS: [&str; 3] = ["include", "include_str", "include_bytes"];

/// The most names of a path the scan reads. A longer path is refused.
const NAMES_MAX: usize = 16;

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

/// One path of a `use` declaration: its names from the declaration's first, the entry of its last name and
/// the name the declaration binds to it, which a glob and `as _` leave out.
struct Leaf<'t> {
    at: usize,
    path: Vec<&'t str>,
    bound: Option<&'t str>,
}

struct Scan<'t> {
    text: &'t str,
    entries: &'t [Entry],
    listed: &'t BTreeSet<String>,
    top: &'t Path,
    /// The file of each path under `crate` the scan has resolved, by the path's names behind `crate`.
    files: BTreeMap<String, String>,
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

    /// The file of the longest module prefix of the path `crate::names`, from the top of the checkout: the
    /// file that stands at `SOURCES` under the most of the names, as a module's own file or as its `mod.rs`,
    /// and the crate's root where none stands. The scan asks for each path once.
    fn file_of(&mut self, names: &[&str]) -> String {
        let key = names.join("/");
        if let Some(file) = self.files.get(&key) {
            return file.clone();
        }
        let modules = (1..=names.len())
            .rev()
            .map(|count| names[..count].join("/"));
        let files = modules.flat_map(|module| {
            [
                format!("{SOURCES}/{module}.rs"),
                format!("{SOURCES}/{module}/mod.rs"),
            ]
        });
        let found = files.chain([format!("{SOURCES}/lib.rs")]);
        let file = found.into_iter().find(|file| self.top.join(file).is_file());
        let file = file.expect("the tools crate holds its root");
        self.files.insert(key, file.clone());
        file
    }

    /// Refuses a path, as written or with the path of the `use` that binds its first name in that name's
    /// place: one of more than [`NAMES_MAX`] names, one that holds `super` behind its first name, which
    /// leaves the directory whatever stands ahead, and one under `crate` whose file the list lacks.
    fn judge(&mut self, at: usize, path: &[&'t str]) {
        if path.len() > NAMES_MAX {
            return self.refuse(at, &format!("a path of more than {NAMES_MAX} names"));
        }
        let shown = path.join("::");
        if path.iter().skip(1).any(|name| *name == "super") {
            return self.refuse(at, &format!("{shown} holds super behind its first name"));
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

    /// Adds the path of `names` under `prefix` to `leaves`, with the entry `at` of its last name and the
    /// name it binds: `alias` where the path is renamed, and its last name otherwise. A closing `self`
    /// names the module ahead of it.
    fn leaf(
        leaves: &mut Vec<Leaf<'t>>,
        at: usize,
        prefix: &[&'t str],
        names: Option<Vec<&'t str>>,
        alias: Option<&'t str>,
    ) {
        let Some(names) = names.filter(|names| !names.is_empty()) else {
            return;
        };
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
    /// braces holds the names ahead of the braces, of which the reader keeps one more than [`NAMES_MAX`].
    /// A glob, a path that opens with `::` and an entry of no form of a `use` are refused.
    fn declaration(&mut self, at: usize, leaves: &mut Vec<Leaf<'t>>) -> usize {
        let group = self.entries[at].group();
        // The open braces, the innermost last, each with the names ahead of it.
        let mut open: Vec<(Option<usize>, Vec<&'t str>)> = vec![(group, Vec::new())];
        // The names of the path being read, and none behind a path's end.
        let mut names: Option<Vec<&'t str>> = Some(Vec::new());
        let (mut last, mut next) = (at, at + 1);
        while let Some(entry) = self.entries.get(next) {
            while let Some((_, prefix)) = open.pop_if(|(brace, _)| *brace != entry.group()) {
                Self::leaf(leaves, last, &prefix, names.take(), None);
            }
            let Some((_, prefix)) = open.last() else {
                return next;
            };
            let word = self.word(next);
            match entry.kind() {
                Kind::Group { .. } => {
                    let mut prefix = prefix.clone();
                    prefix.extend(names.take().unwrap_or_default());
                    prefix.truncate(NAMES_MAX + 1);
                    open.push((Some(next), prefix));
                    names = Some(Vec::new());
                }
                Kind::Ident { .. } if word == "as" => {
                    let alias = Some(self.behind(next)).filter(|alias| !alias.is_empty());
                    Self::leaf(leaves, last, prefix, names.take(), alias);
                    next += 1;
                }
                Kind::Ident { .. } => {
                    names.get_or_insert_default().push(word);
                    last = next;
                }
                Kind::Punct if word == ";" && entry.group() == group => {
                    Self::leaf(leaves, last, prefix, names.take(), None);
                    return next + 1;
                }
                Kind::Punct if word == "," => {
                    Self::leaf(leaves, last, prefix, names.take(), None);
                    names = Some(Vec::new());
                }
                Kind::Punct if word == "::" => {
                    if prefix.is_empty() && names.as_ref().is_some_and(Vec::is_empty) {
                        names = None;
                        self.refuse(next, "a use that opens with ::");
                    }
                }
                _ => {
                    names = None;
                    let glob = "a use of a glob, whose names the scan does not read";
                    let what = if word == "*" {
                        glob
                    } else {
                        "a use of no form the scan reads"
                    };
                    self.refuse(next, what);
                }
            }
            next += 1;
        }
        while let Some((_, prefix)) = open.pop() {
            Self::leaf(leaves, last, &prefix, names.take(), None);
        }
        next
    }
}

/// The refusals of the text of a file of a tool directory, in the order of their lines, where `root` says
/// that the file is the directory's root. A text passes where:
///
/// 1. each `use` opens with `std`, `core`, `self`, `super`, `crate` or a module the text declares, and under
///    `self` with such a module; a name that a `use` binds opens no `use`, and `use<..>`, the bound of a
///    return type, is no declaration;
/// 2. each path that opens with `crate`, in a `use` or elsewhere, names a listed file: the file of its
///    longest module prefix under [`SOURCES`] stands in `listed`. A path that opens with a name a `use` binds
///    under `crate` or `super` is read with that `use`'s path in the name's place, a name is bound by one
///    such path, and no `use` holds a glob, whose names the scan does not read;
/// 3. no path holds `super` behind its first name, and the root names no `super`;
/// 4. each `path` of an attribute names a file of the same directory whose name ends in `_tests.rs`;
/// 5. it holds none of [`LOADERS`] and no `extern crate`, which names a crate anew.
///
/// The crate of `pub(crate)` opens no path. A text the token reader refuses gives that refusal alone.
fn scan(text: &str, root: bool, listed: &BTreeSet<String>, top: &Path) -> Vec<String> {
    let tokens = match rust_tokens::read(text) {
        Ok(tokens) => tokens,
        Err(refusal) => return vec![format!("line {}: {}", refusal.line(), refusal.reason())],
    };
    let mut scan = Scan {
        text,
        entries: tokens.entries(),
        listed,
        top,
        files: BTreeMap::new(),
        lacked: BTreeSet::new(),
        refusals: Vec::new(),
    };
    let count = scan.entries.len();
    let (mut modules, mut leaves) = (BTreeSet::new(), Vec::new());
    // Whether an entry stands in a `use` declaration, whose names are read as that declaration's paths.
    let mut declared = vec![false; count];
    let mut at = 0;
    while at < count {
        let word = scan.word(at);
        if !scan.ident(at) {
            at += 1;
            continue;
        }
        if root && word == "super" {
            scan.refuse(at, "the directory's root names super");
        }
        if LOADERS.contains(&word) {
            scan.refuse(at, &format!("names {word}"));
        }
        if word == "extern" && scan.behind(at) == "crate" {
            scan.refuse(at, "an extern crate");
        }
        if word == "mod" && scan.ident(at + 1) && scan.joined(at, at + 1) {
            modules.insert(scan.word(at + 1));
        }
        if word == "use" && scan.behind(at) != "<" {
            let end = scan.declaration(at, &mut leaves);
            declared[at..end].fill(true);
            at = end;
        } else {
            at += 1;
        }
    }
    // The path each name is bound to by a `use` under `crate` or `super`.
    let mut bound: BTreeMap<&str, &[&str]> = BTreeMap::new();
    for leaf in &leaves {
        let first = leaf.path[0];
        if let Some(name) = leaf.path.iter().find(|name| LOADERS.contains(name)) {
            scan.refuse(leaf.at, &format!("names {name}"));
        }
        if root && leaf.path.contains(&"super") {
            scan.refuse(leaf.at, "the directory's root names super");
        }
        let own = leaf.path.iter().find(|name| **name != "self");
        if !ROOTS.contains(&first) && !modules.contains(first) {
            scan.refuse(leaf.at, &format!("a use that opens with {first}"));
        } else if let ("self", Some(name)) = (first, own.filter(|name| !modules.contains(*name))) {
            let what = format!("a use under self of {name}, which the text does not declare");
            scan.refuse(leaf.at, &what);
        } else {
            scan.judge(leaf.at, &leaf.path);
        }
        if let ("crate" | "super", Some(name)) = (first, leaf.bound) {
            let other = bound.insert(name, &leaf.path);
            if other.is_some_and(|other| other != leaf.path) {
                scan.refuse(
                    leaf.at,
                    &format!("a second path that a use binds {name} to"),
                );
            }
        }
    }
    for at in (0..count).filter(|at| !declared[*at]) {
        if !scan.ident(at) {
            continue;
        }
        let word = scan.word(at);
        if word == "path" && scan.behind(at) == "=" && scan.attribute(at) {
            let named = scan.named(at);
            let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.';
            if !named.ends_with("_tests.rs") || !named.bytes().all(plain) {
                let what =
                    format!("a path of {named:?}, no file of the directory that ends in _tests.rs");
                scan.refuse(at, &what);
            }
        }
        if scan.ahead(at) == "::" || scan.behind(at) != "::" {
            continue;
        }
        let (mut names, mut last) = (vec![word], at);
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

/// Each file of the three tool directories whose name does not end in `_tests.rs` passes [`scan`] against
/// the list of the checkout's workload file, and each such entry is a Rust file, so the scan reads every
/// production file of the three. For each directory the path of a file that stands in the tree and that the
/// list lacks, planted as a `use` ahead of the text of the directory's root, is refused at line 1 with the
/// path and the file in the refusal, and is the one refusal of that text.
#[test]
fn the_three_measuring_tools_name_std_their_own_directory_and_listed_files_alone() {
    let top = top();
    let listed = listed(&top);
    let mut refusals = Vec::new();
    for (tool, planted, file) in TOOLS {
        let directory = top.join(SOURCES).join("tools").join(tool);
        let names = files(&top, tool);
        assert!(names.iter().any(|name| name == "mod.rs"), "{tool}'s root");
        for name in &names {
            if !name.ends_with(".rs") {
                refusals.push(format!(
                    "{tool}/{name}: no Rust file, so the scan reads none of it"
                ));
                continue;
            }
            let text = fs::read_to_string(directory.join(name)).expect("the file reads");
            let refused = scan(&text, name == "mod.rs", &listed, &top);
            let named = refused
                .iter()
                .map(|refusal| format!("{tool}/{name}: {refusal}"));
            refusals.extend(named);
        }
        let file = format!("{SOURCES}/{file}");
        assert!(top.join(&file).is_file(), "{file} stands in the tree");
        assert!(!listed.contains(&file), "the list lacks {file}");
        let root = fs::read_to_string(directory.join("mod.rs")).expect("the root reads");
        let refused = scan(&format!("use {planted};\n{root}"), true, &listed, &top);
        let refusal = format!("line 1: {planted} names {file}, which the list lacks");
        assert_eq!(refused, [refusal], "{tool}");
    }
    assert!(
        refusals.is_empty(),
        "a file names a path outside the list of {WORKLOAD}:\n{}",
        refusals.join("\n")
    );
}

/// Each way out of the list is refused with its line, and each form the tools use is taken. The planted
/// paths name files of the tree: `args.rs` and `hit_gate/generator.rs`, which the list lacks, the latter
/// under a listed module, and files of the `measure` module, which it holds.
///
/// Three texts hold what a looser reading passes or a stricter one refuses. A `use` that opens with a name
/// another `use` binds to a function is refused, where a scan that took every bound name for a root passes
/// it. A path that leaves the directory through a name bound to the whole parent module is refused, where a
/// scan that looked for the text `super::super` passes it. The bound `use<'a>` of a return type is taken,
/// where a scan that read every `use` as a declaration refuses it.
///
/// The last two texts hold what the scan does not read: a full path into another crate outside a `use` and
/// a path that a macro builds from a name it is given.
#[test]
fn the_scan_refuses_each_way_out_of_the_list_and_takes_the_forms_the_tools_use() {
    let top = top();
    let listed = listed(&top);
    let refused = |text: &str, root: bool| scan(text, root, &listed, &top);
    let check =
        |text: &str, refusals: &[&str]| assert_eq!(refused(text, false), refusals, "{text}");
    let lacks = |line: usize, path: &str, file: &str| {
        format!("line {line}: {path} names {SOURCES}/{file}, which the list lacks")
    };
    check(
        "use regex::Regex;",
        &["line 1: a use that opens with regex"],
    );
    check("use ::std::io;", &["line 1: a use that opens with ::"]);
    let bound = "use std::convert::identity as regex;\nuse regex::escape;";
    check(bound, &["line 2: a use that opens with regex"]);
    check(
        "use self::regex::Regex;",
        &["line 1: a use under self of regex, which the text does not declare"],
    );
    check(
        "use crate::measure::*;",
        &["line 1: a use of a glob, whose names the scan does not read"],
    );

    check("use crate::args;", &[&lacks(1, "crate::args", "args.rs")]);
    let flags = lacks(1, "crate::args::flags", "args.rs");
    check("fn f() -> usize { crate::args::flags as usize }", &[&flags]);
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
    let renamed = [
        lacks(1, "crate", "lib.rs"),
        lacks(2, "crate::args::flags", "args.rs"),
    ];
    let whole = "use crate as tools;\nfn f() { tools::args::flags(); }";
    check(whole, &[&renamed[0], &renamed[1]]);
    let twice = "fn f() { use crate::measure::input as read; }\nfn g() { use crate::measure::tape as read; }";
    check(twice, &["line 2: a second path that a use binds read to"]);
    check("extern crate self as tools;", &["line 1: an extern crate"]);

    let above = "super::super::measure_tape::NAME holds super behind its first name";
    let parent =
        "use super as parent;\nfn f() -> &'static str { parent::super::measure_tape::NAME }";
    check(parent, &[&format!("line 2: {above}")]);
    let outward = "fn f() -> &'static str { super::super::measure_tape::NAME }";
    check(outward, &[&format!("line 1: {above}")]);
    // A root names no `super`, in a `use`, in a path or as the reach of an item, and a file beside it may.
    for text in [
        "use super::measure_tape::NAME;",
        "fn f() -> &'static str { super::measure_tape::NAME }",
        "pub(super) fn f() {}",
    ] {
        let named = "line 1: the directory's root names super";
        assert_eq!(refused(text, true), [named], "{text}");
        check(text, &[]);
    }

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
    check(
        "const ROOT: &str = include_str!(\"mod.rs\");",
        &["line 1: names include_str"],
    );
    check(
        "use std::include_bytes as bytes_of;",
        &["line 1: names include_bytes"],
    );

    let long = ["std"; NAMES_MAX + 1].join("::");
    let names = format!("line 1: a path of more than {NAMES_MAX} names");
    check(&format!("fn f() {{ {long}::f(); }}"), &[&names]);
    check(&format!("use {long};"), &[&names]);
    let lex = format!("line 1: {}", rust_tokens::Reason::Lex);
    check("fn f() { let _ = \"unclosed; }", &[&lex]);

    let longest = ["std"; NAMES_MAX].join("::");
    for text in [
        "fn f<'a>(x: &'a u8) -> impl Sized + use<'a> { x }",
        "use std::io::{self, Write};\nuse core::fmt;\nfn f() -> io::Result<()> { io::stdout().flush() }",
        "use crate::measure::workload::Workload;\nfn f(b: &[u8]) -> bool { Workload::read(b).is_ok() }",
        "use crate::measure::reader::{self, Value};\nfn f() -> Option<Value> { reader::parse(b\"1\").ok() }",
        "use crate::measure::{input as read, sha256 as _};\nfn f() { read::flags(&[], []); }",
        "mod command;\npub use command::run;\npub use self::command::USAGE;",
        "#[cfg(test)]\n#[path = \"plan_tests.rs\"]\npub(crate) mod tests;",
        "#[cfg_attr(test, path = \"raw_tests.rs\")]\nmod tests;",
        "use super::NAME;\npub(super) fn f() -> &'static str { NAME }\npub(crate) fn g() {}",
        "/// Names crate::args in a comment.\nconst TEXT: &str = \"use crate::python;\";",
        "fn f() -> &'static str { let path = \"../measure_tape.rs\"; path }",
        &format!("fn f() {{ {longest}(); }}"),
        "fn f() -> i32 { libc::EINTR }",
        "macro_rules! named { ($root:ident) => { $root::args::flags() } }",
    ] {
        check(text, &[]);
    }
}

/// A `use` with no `;` behind it is read once, to the end of the group it stands in, and the names behind
/// it are one path: 65,536 such words give the one refusal of a path above [`NAMES_MAX`] names, at the
/// path's last name, where a search from each of them to the text's end reads the text 65,536 times. With
/// the rows of the case above on that bound and on a name's one path, this is the scan's bound: no step of
/// it looks further than [`NAMES_MAX`] names or at a second path of a name.
#[test]
fn a_use_with_no_end_is_read_once() {
    let top = top();
    let text = "use std::io\n".repeat(1 << 16);
    let refusal = format!("line 65536: a path of more than {NAMES_MAX} names");
    assert_eq!(scan(&text, false, &listed(&top), &top), [refusal]);
}
