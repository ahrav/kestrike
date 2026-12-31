//! The closed-clients guard over the workspace's sources. It holds two
//! rules, each judged over a map of workspace files so that a test can
//! plant a manifest or a source in a copy of the map.
//!
//! The dependency rule reads `crates/kestrike/Cargo.toml` and collects
//! the keys of its normal and build dependencies from every dependency table
//! form, target-specific tables included. The keys equal the `kestrike`
//! row of [`DEPENDENCIES`]. Each of those keys that names a workspace crate
//! is read the same way against that crate's own row, so a dependency that
//! enters Kestrike's tree through `spdk-sys` also fails the rule.
//! The rule reads normal and build dependencies; Cargo builds with
//! dev-dependencies only for tests, examples and benchmarks.
//!
//! The form rule checks dependency declarations against [`OPTIONAL`]. It fails for
//! a listed key declared with `optional` unset, for any other key declared
//! with `optional = true`, and for a listed key that a feature other than
//! its listed one enables.
//!
//! The adapter rule reads the sources of every binary target of every
//! workspace member: each `src/main.rs`, each file under `src/bin/`, each
//! `path` a `[[bin]]` table names, and, recursively, each file that a
//! `mod NAME;` declaration resolves to from a root, which is a
//! `src/main.rs`, a `src/bin/NAME.rs`, a `src/bin/NAME/main.rs` or a
//! `[[bin]]` path. A file under `src/bin/` that no root reaches is read
//! for the listed names, and its own declarations are not followed. No
//! identifier in those files is a name in [`MUTATING_ADAPTERS`]. Each
//! listed name must be declared as a type by some source under a member's
//! `src`, so a misspelled entry fails the rule.
//!
//! The walk follows one form of a `path` attribute and records a finding
//! for every other. The form: an outer attribute whose whole content is
//! `path = "FILE"`, with FILE one string literal that is not raw, has no
//! prefix or suffix and holds no backslash and no control character; the one attribute that names
//! `path` among the attributes of a `mod NAME;` declaration with no
//! visibility; that declaration at the top level of its file, inside no
//! brace, parenthesis or bracket, so in no inline module, no function's
//! body and no macro's input. FILE is relative, holds no empty component
//! and holds each `..` at its head, ahead of every name. The walk takes
//! FILE against the directory of the declaring file, whatever that file's
//! name, with each `.` and `..` applied by the path's text. That names the
//! file the compiler reads: a `..` at FILE's head leaves a directory that
//! holds the declaring file, a name enters a directory that holds the
//! named file, and the guard's readers refuse a link at each directory
//! above a file they read. The walk reads the file FILE names as a binary
//! source and as a file that owns its directory, as the compiler reads it:
//! a `mod NAME;` inside it resolves beside it. The walk visits a file once
//! for each directory it owns, so a file that one declaration reaches by
//! its name and another by the attribute has its own declarations resolved
//! both ways.
//!
//! The walk's findings, past each of which it cannot name every file the
//! binary compiles: a `path` attribute in any other form or place, or with
//! a FILE of another shape; a followed attribute whose FILE leaves the
//! workspace's root or names no file the guard reads; a `mod` declaration
//! that resolves to no file, or to two; a declaration `mod r#mod;`, whose
//! flat file has its children under `mod/` where the walk reads a file
//! named `mod.rs` as one that owns its directory; an `include!` call, and
//! an import that gives `include` another name, under which its calls
//! are not seen; an
//! unterminated string literal; a first line that opens with `#!` and is
//! no inner attribute's `#![`, which the compiler drops and behind which
//! the tokens can open a comment over the file's code; and a macro's
//! definition and a macro's call in the place of an item at module scope,
//! either of which can declare a module that the tokens do not name, in a
//! source that a followed attribute names, wherever it stands, in each
//! source that the declarations of such a source reach below it, and in a
//! source under no `src` tree. A source under `src` that plain
//! declarations alone reach from a root is not held to that. Two findings stand
//! for a file that the walk reads: a followed attribute whose FILE names a
//! file under a member's `src/bin`, and a file reached under the `benches`
//! of a crate whose `benches` the closed-gates rule does not read. The
//! paragraphs on that rule below give the reason for each.
//!
//! One more finding stands for a file that the walk reads: a source under a
//! test's name that a binary compiles in a build without `test`. The
//! guards that judge the production sources by a name tell a test source
//! by its path alone, a `tests.rs`, a name that ends in `_tests.rs` or a
//! file under a directory whose name ends in `_tests`
//! (`oracle::guard_tests::test_source`), and pass it unread. A binary
//! compiles its root in every build, and each file that declarations reach
//! from the root none of which stands under a `cfg` that is false in every
//! build without `test`. Such a `cfg`, on a declaration or on an inline
//! module around it, holds for every file below the declaration. The walk
//! reads a `cfg` through the attempt guard's reader (`left_out` with
//! `excludes_without_test` of `sim::chaos_guard_tests`): `cfg(test)` and a
//! `cfg` of `test` together with the lab cfg are such gates, and
//! `cfg(any(test, feature = "measure"))` is none.
//!
//! A followed attribute can name a file outside the `src` trees.
//! [`workspace`] reads the manifests and the `src` trees alone, and the
//! closed-gates rule (`gates_closed_tests`) adds the files it reads beside
//! them itself. The adapter rule reads the Rust files under the `benches`
//! of each directory of `crates` through a reader of its own, [`benches`],
//! into a map of its own, [`walk_files`].
//!
//! The closed-gates rule takes the files this walk reaches over its own map
//! and drops the walk's findings. Its map holds the `benches` of its two
//! packages alone ([`BENCHED`]), so a file the adapter rule's walk reached
//! under another crate's `benches` would end that rule's walk with what the
//! file names unread, a source of the lab cfg among such. The adapter rule
//! therefore records a finding for each file it reaches there.
//!
//! The closed-gates rule also holds some names to the sources of one
//! binary alone, which it knows by their place under that binary's
//! directory of `src/bin`, and it takes this walk's reached files as one
//! set for every binary. A followed attribute that names a file under a
//! `src/bin` directory would let a second binary compile such a source
//! with no change of that set, so the walk records a finding for it.
//!
//! The device-kind guard, the detach guard, the reach readers' guard and the
//! status reader's guard judge the production sources by a name and read
//! each member's `src` tree through readers of their own. Each takes from
//! [`reached`] the files this walk reaches outside those trees and judges
//! them beside the trees. The syscall wrapper's guard and the report types'
//! guard judge by a name too and read the `src` tree of the package
//! `kestrike` alone. Each takes from [`reached_own`] the files of
//! [`reached`] and, beside them, each file under another member's `src`
//! that a binary of that package reaches: a source that the package's
//! binary compiles and that stands neither in the package's tree nor
//! outside every tree. A binary of another member adds no file to those
//! two: the reconciler's library names the report types by design.
//!
//! A change that adds an adapter whose calls change AWS state, such as an
//! EC2 client that creates, attaches or detaches volumes, adds the
//! adapter's type name to [`MUTATING_ADAPTERS`] in the same change; from
//! then on every binary source that names the type fails the rule. A change
//! that adds a dependency to Kestrike, or to a workspace crate among
//! its dependencies, fails the dependency rule until the same change adds
//! the key to that crate's row, so the row records each growth of the image
//! cache's dependency tree.
//!
//! [`MUTATING_ADAPTERS`] lists `VolumeActions`, the EC2 client of
//! `kestrike-aws` that creates, attaches and detaches volumes; no
//! workspace binary names it. The store table client `Table` of
//! `kestrike-aws` sends `PutItem` from `Table::write`. The reconciler
//! service constructs it in its library, `kestrike-reconciler`'s
//! `src/aws.rs`, which the service's `src/main.rs` reaches, so the adapter
//! rule does not judge that construction. These controls hold over the
//! service's writes:
//!
//! - Types: a `StandbyGate` closes the automated steps `record_standby`,
//!   `enroll_standby`, `reserve`, `release`, `designate`, `replacement`,
//!   `create_replacement`, `abandon` and `flip` of
//!   `failover::reconcile`, and an `OperatorRelease` closes the operator
//!   steps `release_hold` and `flip_for`. Their constructors
//!   `StandbyGate::qualified` and `OperatorRelease::diagnosed` compile only
//!   in this crate's test builds, and a `compile_fail` doctest on each type
//!   shows that another crate cannot construct either in a default build.
//!   `StandbyGate::lab`
//!   compiles under the lab cfg alone, which no manifest, Cargo
//!   configuration, workflow, unit file or build script sets; the
//!   closed-gates rule (`gates_closed_tests`) holds both, and the service's
//!   crate names that cfg nowhere.
//! - Call path: the ungated steps `Reconciler::create_shard`, `provision`,
//!   `record_attach`, `add_spare`, `retire` and `retire_spare`, and the
//!   store client writes callable independently of `HostGate`, including
//!   `Client::create` and `Client::bump`, are public. The service moves
//!   its `Client` into a `Reconciler` and the `Reconciler` into a
//!   `ZoneLoop`, which exposes neither, and its `src/run.rs` calls
//!   `ZoneLoop::tick` and `ZoneLoop::deadline` only; a tick makes the
//!   survey's reads (SURVEY-WRITES-NOTHING). Review of that call path holds
//!   this control; no type or test rule here judges it.
//! - Tests: `kestrike-reconciler`'s `tests/service.rs` logs each
//!   `PutItem` its fake table receives, and
//!   `a_fixed_run_writes_nothing_and_exits_0_after_the_tick_a_stop_signal_interrupts`
//!   counts 0 over three ticks; the directory-reread and store-regression
//!   runs count 0 as well.
//! - Configuration outside this repository: the deployed instance role
//!   grants `dynamodb:DescribeTable` and `dynamodb:GetItem` on the store
//!   table and `ec2:DescribeVolumes`, `ec2:DescribeVolumeStatus` and
//!   `ec2:DescribeInstanceStatus`, as `docs/agents/reconciler.md` lists
//!   them. The policy is deployed with the role; this repository holds no
//!   copy of it and no check of it.
//!
//! Both rules judge names in source text. A listed dependency keeps passing
//! when its version, features, source or `package` field changes, though
//! each of those can change the resolved tree. A binary passes when it
//! reaches an adapter without naming its type: through a library function
//! that constructs one, a type alias, a re-export under another name, or a
//! macro that assembles the identifier. Text in comments and string
//! literals names nothing.
//! A binary source that names another type by a listed name fails the
//! adapter rule.
//!
//! The guard reads the workspace that the root `Cargo.toml` declares with
//! `members = ["crates/*"]`. A root manifest with another member list, or
//! with a `[package]` table, fails both rules.
//!
//! A case that holds a copy of the workspace's sources of its own, a map
//! that [`workspace`] or [`walk_files`] read for it or a copy of such a map
//! that it plants in, holds [`ONE_TREE`] from its first statement to its
//! end. So do the cases of `gates_closed_tests`, of
//! `sequences_closed_tests` and of `sim::chaos_guard_tests` that hold such
//! a copy. The lock bounds how many of those copies stand at once in the
//! test process, whose peak resident memory the workspace lane holds to
//! `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`, to the copies of one case.
//! A new case that holds such a copy takes the lock.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::gates_closed_tests::LAB;
use crate::oracle::guard_tests::{
    UNTERMINATED, attribute_names_path, is_identifier, manifest_dependencies, sources, test_source,
    tokens, workspace_within,
};
use crate::sim::chaos_guard_tests::{excludes_without_test, left_out};

/// The keys of the normal and build dependencies that Kestrike and
/// each workspace crate among its dependencies declare, one row per crate.
/// Each row equals what that crate's `Cargo.toml` declares.
const DEPENDENCIES: &[(&str, &[&str])] = &[
    (
        "kestrike",
        &[
            "kept-threads",
            "libc",
            "memchr",
            "polyval",
            "serde",
            "serde_json",
            "sha2",
            "spdk-sys",
            "subtle",
        ],
    ),
    ("kept-threads", &["libc"]),
    ("spdk-sys", &[]),
];

/// The type names of the mutating AWS adapters that no workspace binary
/// constructs: clients whose calls change provider state. The adapter rule
/// fails every binary source that names one. `VolumeActions` sends
/// `CreateVolume`, `AttachVolume` and `DetachVolume`. The store table client
/// `Table` sends `PutItem` and stays off the list, because the reconciler
/// service constructs it; the module documentation records the controls
/// over that service's writes.
const MUTATING_ADAPTERS: &[&str] = &["VolumeActions"];

/// Each pair maps an optional dependency to its enabling feature.
const OPTIONAL: &[(&str, &str)] = &[("serde", "measure"), ("serde_json", "measure")];

/// The crate whose dependencies the dependency rule pins, and the package
/// whose `src` tree the syscall wrapper's guard and the report types' guard
/// read alone ([`reached_past_own`]).
const GUARDED: &str = "kestrike";

/// The packages under whose `benches` the adapter rule's walk may reach a
/// file: the `PACKAGES` of the closed-gates rule, whose map holds their
/// `benches` and no other crate's. The attempt guard of
/// `sim::chaos_guard_tests` holds the files it reaches to the same two.
pub(crate) const BENCHED: [&str; 2] = ["crates/kestrike", "crates/kestrike-aws"];

/// Workspace files keyed by their `/`-separated path relative to the
/// workspace root.
pub(crate) type Files = BTreeMap<String, String>;

/// Held from its first statement to its end by each case that holds a copy
/// of the workspace's sources of its own. libtest runs the cases on threads
/// of one process, so without the lock the copies of every such case in
/// flight stand in that process at once. No helper takes the lock: a case
/// that held it and called such a helper would wait on itself. A case that
/// panics poisons the lock, and the next case takes it all the same.
pub(crate) static ONE_TREE: Mutex<()> = Mutex::new(());

/// Reads the root `Cargo.toml`, each `crates/*/Cargo.toml`, and every `.rs`
/// file under each of those crates' `src/` directories.
///
/// # Panics
///
/// If a directory or file the guard reads cannot be read.
pub(crate) fn workspace() -> Files {
    files_within(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

fn files_within(root: &Path) -> Files {
    let mut files = Files::new();
    files.insert(
        "Cargo.toml".to_owned(),
        fs::read_to_string(root.join("Cargo.toml")).unwrap(),
    );
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let dir = entry.unwrap().path();
        let manifest = dir.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_str().unwrap();
        files.insert(
            format!("crates/{name}/Cargo.toml"),
            fs::read_to_string(manifest).unwrap(),
        );
    }
    files.extend(workspace_within(root));
    files
}

/// The Rust files under each `crates/NAME/benches` of `root`, keyed as
/// [`workspace`] keys a file. A followed `path` attribute can name a file
/// there, and `workspace` reads none of them.
///
/// The walk applies each `..` of a followed FILE by the path's text, which
/// names the compiler's file only where no directory on the way is a link.
/// This reader therefore refuses a link at `crates`, at each directory of
/// it, and at that directory's `src` and `benches`; [`sources`] refuses one
/// below a `src` or a `benches`.
///
/// # Panics
///
/// If `crates` is no directory; if `crates`, a directory of it, or that
/// directory's `src` or `benches` is a symbolic link or cannot be
/// examined; if a listing fails; as [`sources`] does under a `benches`
/// directory; and if a name under a `benches` directory is no UTF-8 text
/// or holds the replacement character ([`lossless`]): the walk would then
/// read another file than the one a followed FILE names.
fn benches(root: &Path) -> Vec<(String, String)> {
    // Whether `path` is a directory; an absent entry is none.
    let directory = |path: &Path| {
        let name = path.strip_prefix(root).unwrap().display();
        match fs::symlink_metadata(path) {
            Ok(seen) => {
                assert!(!seen.is_symlink(), "{name}: a symbolic link");
                seen.is_dir()
            }
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => panic!("{name}: {error}"),
        }
    };
    let mut found = Vec::new();
    let crates = root.join("crates");
    assert!(directory(&crates), "crates: no directory");
    for entry in fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        if !directory(&dir) {
            continue;
        }
        // A link at `src` ends the read here; `workspace` reads that tree.
        directory(&dir.join("src"));
        if directory(&dir.join("benches")) {
            sources(root, &dir.join("benches"), &mut found);
        }
    }
    for (key, _) in &found {
        lossless(key);
    }
    found
}

/// Holds `key`, a file's key, to a name that the shared walk reads without
/// loss.
///
/// # Panics
///
/// If `key` holds the replacement character. [`sources`] keys a file by a
/// lossy reading of its name, which writes that character for each byte
/// that is no UTF-8 text, so a name with such a byte and a name that holds
/// the character itself can share one key.
fn lossless(key: &str) {
    assert!(
        !key.contains(char::REPLACEMENT_CHARACTER),
        "{key}: a name that is no UTF-8 text, or that holds the replacement character"
    );
}

/// `files` with each file of `found` added under its key.
///
/// # Panics
///
/// If a key of `found` stands in `files` or twice in `found`: the later
/// file would take the earlier one's place, and the walk would read it
/// for both.
fn merged(mut files: Files, found: Vec<(String, String)>) -> Files {
    for (key, text) in found {
        let earlier = files.insert(key.clone(), text);
        assert!(
            earlier.is_none(),
            "{key}: two files of the walk share the key"
        );
    }
    files
}

/// The files the adapter rule's walk reads in the checkout: [`workspace`]
/// and [`benches`]. The attempt guard of `sim::chaos_guard_tests` reads the
/// same files for a path that leaves this crate's `src`.
///
/// `benches` runs first: it refuses a link at `crates`, at each directory
/// of it and at that directory's `src`, and `workspace` reads those `src`
/// trees. It is given the checkout by the components of the manifest's
/// path, since a `..` behind a linked directory names the parent of the
/// link's target and `benches` would then examine another tree than the one
/// that holds the link. The directories above the workspace's root are
/// taken as the manifest's path gives them. Each key of the map is held to
/// a name read without loss ([`lossless`]), the keys of the `src` trees
/// among them.
///
/// # Panics
///
/// As [`workspace`], [`benches`], [`merged`] and [`lossless`] do.
pub(crate) fn walk_files() -> Files {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("a crate stands two directories below its workspace's root");
    let found = benches(root);
    let files = merged(workspace(), found);
    files.keys().for_each(|key| lossless(key));
    files
}

/// Each string value of `key` on a `key = "value"` line inside a table
/// whose header line is `header`, in file order.
pub(crate) fn string_fields<'a>(manifest: &'a str, header: &str, key: &str) -> Vec<&'a str> {
    let mut inside = false;
    let mut found = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line.split('#').next().unwrap_or("").trim() == header;
        } else if inside
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
            && let Some((value, _)) = value
                .trim()
                .strip_prefix('"')
                .and_then(|v| v.split_once('"'))
        {
            found.push(value);
        }
    }
    found
}

/// The strings of the root manifest's `members` array, read from the line
/// that starts with `members` through the first line holding `]`.
fn workspace_members(manifest: &str) -> Vec<&str> {
    let mut lines = manifest
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("members"));
    let mut text = Vec::new();
    for line in lines.by_ref() {
        text.push(line);
        if line.contains(']') {
            break;
        }
    }
    text.iter()
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .collect()
}

fn bare(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-' || character == '_'
}

fn words(line: &str) -> Option<Vec<&str>> {
    let (mut found, mut rest) = (Vec::new(), line.trim_start());
    while let Some(first) = rest.chars().next().filter(|first| *first != '#') {
        let length = match first {
            '"' | '\'' => rest[1..].find(first)? + 2,
            _ if bare(first) => rest.find(|c| !bare(c)).unwrap_or(rest.len()),
            _ => first.len_utf8(),
        };
        found.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    Some(found)
}

fn unread(path: &str, manifest: &str, root: bool) -> Option<String> {
    let (mut table, mut open) = (None::<Vec<&str>>, false);
    for line in manifest.lines().map(str::trim) {
        let refused = |reason: &str| {
            Some(format!(
                "{path}: the guard does not read the line `{line}`: {reason}"
            ))
        };
        let Some(words) = words(line) else {
            return refused("a quoted text that does not close");
        };
        let whole = words.concat();
        if open {
            let listed = |word: &&str| word.starts_with('"') || [",", "]"].contains(word);
            if !words.iter().all(listed) {
                return refused("a line of an open list that holds more than its texts");
            }
            open = !words.contains(&"]");
        } else if whole.starts_with('[') {
            let names: Vec<&str> = (words.iter().copied())
                .filter(|word| !["[", ".", "]"].contains(word))
                .collect();
            let aimed = names.first() == Some(&"target");
            let named = |(at, name): (usize, &&str)| {
                name.starts_with(bare) || (aimed && at == 1 && name.starts_with('\''))
            };
            let text = names.join(".");
            let formed = [format!("[{text}]"), format!("[[{text}]]")].contains(&whole)
                && line.starts_with(&whole)
                && names.iter().enumerate().all(named);
            if !formed || names.is_empty() {
                return refused("its header is not bare names joined by dots");
            }
            if aimed && (names.len() < 3 || names[1].contains(']')) {
                return refused(
                    "a `target` header of fewer than three names, or with a `]` in its quoted name",
                );
            }
            table = Some(names);
        } else if words.contains(&"=") {
            let Some(table) = &table else {
                return refused("a key ahead of the first header");
            };
            let named = |pair: &[&str]| pair[0].starts_with('"') && ["=", "."].contains(&pair[1]);
            if words.iter().any(|word| word.starts_with('\'')) || words.windows(2).any(named) {
                return refused("a single-quoted text or a quoted name");
            }
            if table == &["workspace"] && words[0] == "dependencies" {
                return refused(
                    "a `dependencies` key under `[workspace]`, where the guard reads the header \
                     `[workspace.dependencies]` alone",
                );
            }
            let prefix = if root { "\"crates/" } else { "\"../" };
            let sibling = |word: &&str| {
                let name = word.strip_prefix(prefix);
                let name = name.and_then(|name| name.strip_suffix('"'));
                name.is_some_and(|name| !name.is_empty() && name.chars().all(bare))
            };
            let strays = |at: usize| {
                words[at] == "path"
                    && words.get(at + 1) == Some(&"=")
                    && !words.get(at + 2).is_some_and(sibling)
            };
            if table.iter().any(|name| name.ends_with("dependencies"))
                && (0..words.len()).any(strays)
            {
                return refused(if root {
                    "a dependency `path` other than `crates/NAME`, the form of a path in the root \
                     manifest"
                } else {
                    "a dependency `path` other than `../NAME`"
                });
            }
            let count = |bracket: &str| words.iter().filter(|word| **word == bracket).count();
            open = count("[") > count("]");
        } else if !words.is_empty() {
            return refused("neither a header nor a key with its value");
        }
    }
    None
}

/// Maps each workspace member's package name to its directory.
///
/// # Errors
///
/// A finding when the root manifest's members differ from `crates/*`, when
/// the root manifest holds a `[package]` table, when a member's
/// `[package]` table contains zero or multiple `name = "..."` lines, or when two members
/// hold one package name.
pub(crate) fn members(files: &Files) -> Result<BTreeMap<String, String>, String> {
    let root = &files["Cargo.toml"];
    let listed = workspace_members(root);
    if listed != ["crates/*"] {
        return Err(format!(
            "Cargo.toml: workspace members {listed:?}, where the guard reads [\"crates/*\"]"
        ));
    }
    let package = |line: &str| {
        let header = line.split('#').next().unwrap_or("").trim();
        let name = header
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'));
        name.and_then(|name| name.split('.').next())
            .map(|first| first.trim().trim_matches(['"', '\'']).trim())
            .is_some_and(|first| first == "package" || first == "project")
    };
    if root.lines().any(package) {
        return Err("Cargo.toml: a [package] table, whose targets the guard does not read".into());
    }
    if let Some(finding) = unread("Cargo.toml", root, true) {
        return Err(finding);
    }
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    for (path, text) in files {
        let Some(dir) = path.strip_suffix("/Cargo.toml") else {
            continue;
        };
        if dir
            .strip_prefix("crates/")
            .is_some_and(|name| !name.contains('/'))
        {
            if let Some(finding) = unread(path, text, false) {
                return Err(finding);
            }
            let names = string_fields(text, "[package]", "name");
            let [name] = names.as_slice() else {
                return Err(format!("{path}: {} package names", names.len()));
            };
            if let Some(first) = found.insert((*name).to_owned(), dir.to_owned()) {
                return Err(format!(
                    "{path}: the package name {name}, which {first}/Cargo.toml holds too"
                ));
            }
        }
    }
    Ok(found)
}

/// Each finding of the dependency rule over `files` against `pinned`. The
/// rule starts at [`GUARDED`] and follows each declared key that names a
/// workspace member. For each crate it reaches, a declared key outside the
/// crate's row, a row key the manifest does not declare, and a missing row
/// are findings, and so is a row for a crate the rule does not reach.
fn dependency_findings(files: &Files, pinned: &[(&str, &[&str])]) -> Vec<String> {
    let members = match members(files) {
        Ok(members) => members,
        Err(finding) => return vec![finding],
    };
    let mut findings = Vec::new();
    let mut reached = BTreeSet::new();
    let mut pending = vec![GUARDED.to_owned()];
    while let Some(krate) = pending.pop() {
        if !reached.insert(krate.clone()) {
            continue;
        }
        let Some(dir) = members.get(&krate) else {
            findings.push(format!("{krate} is no workspace member"));
            continue;
        };
        let manifest = format!("{dir}/Cargo.toml");
        let declared: BTreeSet<String> = manifest_dependencies(&files[&manifest])
            .into_iter()
            .filter(|(kind, _)| kind == "dependencies" || kind == "build-dependencies")
            .map(|(_, key)| key)
            .collect();
        match pinned.iter().find(|(name, _)| *name == krate) {
            None => findings.push(format!(
                "{manifest}: {krate} is a workspace crate among the dependencies of {GUARDED}, and DEPENDENCIES has no row for it"
            )),
            Some((_, row)) => {
                let row: BTreeSet<String> = row.iter().map(|key| (*key).to_owned()).collect();
                for key in declared.difference(&row) {
                    findings.push(format!(
                        "{manifest} declares {key}, which DEPENDENCIES does not pin for {krate}"
                    ));
                }
                for key in row.difference(&declared) {
                    findings.push(format!(
                        "DEPENDENCIES pins {key} for {krate}, which {manifest} does not declare"
                    ));
                }
            }
        }
        pending.extend(declared.into_iter().filter(|key| members.contains_key(key)));
    }
    for (krate, _) in pinned {
        if !reached.contains(*krate) {
            findings.push(format!(
                "DEPENDENCIES has a row for {krate}, which is outside the dependencies of {GUARDED}"
            ));
        }
    }
    findings
}

fn commented(line: &str) -> bool {
    let (mut quote, mut escaped) = (None, false);
    for character in line.chars() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if character == '"' || character == '\'' => quote = Some(character),
            None if character == '#' => return true,
            None => {}
        }
    }
    false
}

fn sets_optional(words: &[&str], own: bool) -> bool {
    let mut depth = 0_usize;
    for (at, word) in words.iter().enumerate() {
        let keyed = match (own, at, depth) {
            (true, 0, _) => true,
            (false, 2, 0) => words[1] == ".",
            (false, _, 1) => {
                words.get(1..3) == Some(&["=", "{"]) && ["{", ","].contains(&words[at - 1])
            }
            _ => false,
        };
        if keyed && words[at..].starts_with(&["optional", "=", "true"]) {
            return true;
        }
        match *word {
            "{" | "[" => depth += 1,
            "}" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

fn optional_forms(manifest: &str, refused: &mut Vec<String>) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    let mut table: Option<Option<String>> = None;
    let mut entries: Vec<(String, bool)> = Vec::new();
    let lines = manifest.lines().map(str::trim);
    for line in lines.filter(|line| !line.starts_with('#')) {
        if line.starts_with('[') {
            found.append(&mut entries);
            let names: Vec<&str> = (words(line).unwrap_or_default().into_iter())
                .filter(|word| !["[", ".", "]"].contains(word))
                .collect();
            let kept = |table: &&&str| {
                let table = table.replace('_', "-");
                table.ends_with("dependencies") && !table.ends_with("dev-dependencies")
            };
            let at = if names.first() == Some(&"target") {
                2
            } else {
                0
            };
            table = names.get(at).filter(kept).map(|_| {
                let key = names.get(at + 1)?.trim_matches('"').to_owned();
                entries.push((key.clone(), false));
                Some(key)
            });
            continue;
        }
        let (Some(owner), Some((key, _))) = (&table, line.split_once('=')) else {
            continue;
        };
        if commented(line) {
            refused.push(line.to_owned());
            continue;
        }
        let key = match owner {
            Some(key) => key.clone(),
            None => {
                let key = key.trim().trim_matches('"');
                key.split('.').next().unwrap_or(key).to_owned()
            }
        };
        let sets = sets_optional(&words(line).unwrap_or_default(), owner.is_some());
        match entries.iter_mut().find(|(named, _)| *named == key) {
            Some((_, optional)) => *optional |= sets,
            None => entries.push((key, sets)),
        }
    }
    found.append(&mut entries);
    found
}

fn feature_entries(manifest: &str, refused: &mut Vec<String>) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let (mut inside, mut open) = (false, None::<String>);
    let lines = manifest.lines().map(str::trim);
    for line in lines.filter(|line| !line.starts_with('#')) {
        if open.is_none() && line.starts_with('[') {
            inside = line.split('#').next().unwrap_or("").trim() == "[features]";
            continue;
        }
        if !inside {
            continue;
        }
        if commented(line) {
            refused.push(line.to_owned());
            continue;
        }
        let (name, listed) = match (&open, line.split_once('=')) {
            (Some(name), _) => (name.clone(), line),
            (None, Some((name, listed))) => (name.trim().trim_matches('"').to_owned(), listed),
            (None, None) => continue,
        };
        let entries = listed.split('"').skip(1).step_by(2).map(str::to_owned);
        found.entry(name.clone()).or_default().extend(entries);
        open = (!listed.contains(']')).then_some(name);
    }
    found
}

fn form_findings(files: &Files, optional: &[(&str, &str)]) -> Vec<String> {
    let members = match members(files) {
        Ok(members) => members,
        Err(finding) => return vec![finding],
    };
    let Some(dir) = members.get(GUARDED) else {
        return vec![format!("{GUARDED} is no workspace member")];
    };
    let manifest = format!("{dir}/Cargo.toml");
    let mut refused = Vec::new();
    let declared = optional_forms(&files[&manifest], &mut refused);
    let features = feature_entries(&files[&manifest], &mut refused);
    if !refused.is_empty() {
        let finding = |line: &String| {
            format!(
                "{manifest}: the line `{line}` holds a `#` behind its value, outside a quoted \
                 text, and the form rule reads no comment there"
            )
        };
        return refused.iter().map(finding).collect();
    }
    let mut findings = Vec::new();
    for (key, set) in &declared {
        let pinned = optional.iter().find(|(named, _)| named == key);
        match (pinned, set) {
            (Some((_, feature)), false) => findings.push(format!(
                "{manifest} declares {key} without `optional = true`, which OPTIONAL pins behind the feature {feature}"
            )),
            (None, true) => findings.push(format!(
                "{manifest} declares {key} with `optional = true`, which OPTIONAL does not pin"
            )),
            _ => {}
        }
    }
    for (key, feature) in optional {
        if !declared.iter().any(|(named, _)| named == key) {
            findings.push(format!(
                "OPTIONAL pins {key}, which {manifest} does not declare"
            ));
        }
        let direct = format!("dep:{key}");
        let listing = |enables: &dyn Fn(&String) -> bool| -> Vec<&str> {
            let listed = features
                .iter()
                .filter(|(_, listed)| listed.iter().any(enables));
            listed.map(|(name, _)| name.as_str()).collect()
        };
        let naming = listing(&|entry| *entry == direct);
        if naming != [*feature] {
            findings.push(format!(
                "{manifest}: the features {naming:?} list dep:{key}, which OPTIONAL pins to the feature {feature} alone"
            ));
        }
        let strong = |entry: &String| {
            entry == key || entry.split_once('/').is_some_and(|(of, _)| of == *key)
        };
        let other = listing(&strong);
        if !other.is_empty() {
            findings.push(format!(
                "{manifest}: the features {other:?} enable {key} by an entry other than dep:{key}"
            ));
        }
    }
    findings
}

/// One `mod NAME;` of a source: the names of the inline modules that enclose it, NAME, the
/// FILE of its followed `path` attribute where it has one, and whether a `cfg` that is false
/// in every build without `test` leaves it out.
type Declared<'s> = (Vec<&'s str>, &'s str, Option<&'s str>, bool);

/// The opening words of each finding for a `path` attribute that the walk
/// does not follow; the finding's close says which form or place it is.
const UNFOLLOWED: &str = "a `path` attribute the guard does not follow";

/// The finding for a source that [`dropped_line`] holds.
pub(crate) const DROPPED_LINE: &str =
    "a first line `#!` that opens no inner attribute, which the compiler drops";

/// The finding for a declaration of the raw name `mod`.
const RAW_MOD: &str = "`mod r#mod;`, whose file's children the guard does not resolve";

/// The finding for a macro in a source that stands outside every `src`
/// tree, that a followed attribute names or that the declarations of such a
/// source reach.
const MACRO: &str = "a macro's definition or a macro's call at module scope, which can declare a module the guard does not read";

/// The finding for a source that [`test_source`] names and that a binary
/// compiles in a build without `test`.
const TEST_NAMED: &str = "a source under a test's name that a binary compiles without `test`, which the guards that tell a test source by its name pass unread";

/// Whether `source` opens with a line that the compiler drops and the
/// guard's tokens keep: `#!` at the file's start, behind a byte order mark
/// where one stands, that is not the `#![` of an inner attribute. Behind
/// such a line the tokens can open a comment over code that the compiler
/// reads, so a walk of the tokens would pass that code unread. An inner
/// attribute written with a space or a comment behind `#!` is held as such
/// a line too: the compiler's rule turns on the next token, which the
/// guard's tokens, read past every comment, do not give. The closed-gates
/// rule holds the same head for the sources that name one of its subjects.
/// The attempt guard of `sim::chaos_guard_tests` asks this of each file it
/// walks.
pub(crate) fn dropped_line(source: &str) -> bool {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    source.starts_with("#!") && !source.starts_with("#![")
}

/// The position of the `mod` that the `path` attribute at `tokens[at]`
/// stands on, and the attribute's FILE, where the walk follows it.
/// `tokens[at]` is the `#` of the first attribute of its item that names
/// `path`, and `top` says that it stands inside no brace, parenthesis or
/// bracket.
///
/// # Errors
///
/// The close of the finding for an attribute in any form or place but the
/// one the walk follows, which the module documentation states.
fn followed<'s>(
    source: &'s str,
    tokens: &[&'s str],
    at: usize,
    top: bool,
) -> Result<(usize, &'s str), &'static str> {
    if tokens.get(at + 1) == Some(&"!") {
        return Err("an inner attribute");
    }
    // Each attribute of the item from `at` on: `#`, `[` and the tokens
    // through the `]` that closes it.
    let (mut item, mut paths) = (at, 0);
    while tokens.get(item) == Some(&"#") && tokens.get(item + 1) == Some(&"[") {
        paths += usize::from(attribute_names_path(&tokens[item + 1..]));
        let mut level = 0_usize;
        let close = tokens[item + 1..].iter().position(|&token| {
            match token {
                "[" => level += 1,
                "]" => level -= 1,
                _ => {}
            }
            level == 0
        });
        item += 2 + close.ok_or("an attribute that does not close")?;
    }
    match tokens.get(item..).unwrap_or_default() {
        ["mod", _, ";", ..] => {}
        ["mod", _, "{", ..] => return Err("on an inline module"),
        ["pub", ..] => return Err("on an item with a visibility"),
        _ => return Err("on an item that is no `mod NAME;` declaration"),
    }
    if paths != 1 {
        return Err("a second one on its declaration");
    }
    if !top {
        return Err("inside a brace, a parenthesis or a bracket");
    }
    if tokens.get(at + 1..at + 6) != Some(&["[", "path", "=", "\"\"", "]"][..]) {
        return Err("its content is not `path = \"FILE\"`");
    }
    // The source text between the `=` and the `]`: the literal as written.
    let offset = |token: &str| token.as_ptr().addr() - source.as_ptr().addr();
    let value = source[offset(tokens[at + 3]) + 1..offset(tokens[at + 5])].trim();
    let file = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|file| !file.contains(['\\', '"']))
        .ok_or("its value is no plain string literal without a backslash")?;
    // The compiler reads a line break written as CR LF inside the literal as
    // LF alone, so the literal's text would name another file than it reads.
    if file.contains(char::is_control) {
        return Err("its FILE holds a control character");
    }
    if file.starts_with('/') {
        return Err("its FILE is absolute");
    }
    if file.split('/').any(str::is_empty) {
        return Err("its FILE holds an empty component");
    }
    // A `..` behind a name leaves a directory that no reader has examined
    // for a link, so the path's text would not name the compiler's file.
    let mut behind = file
        .split('/')
        .skip_while(|part| matches!(*part, "." | ".."));
    if behind.any(|part| part == "..") {
        return Err("its FILE holds a `..` behind a name");
    }
    Ok((item, file))
}

/// Whether `source` declares `mod NAME;` for `name` with a `path` attribute
/// that the walk follows and whose FILE is `file`. The attempt guard of
/// `sim::chaos_guard_tests` asks this of a path that leaves its `src`, so
/// the followed form is stated here alone. A source that holds a `path`
/// attribute in any other form, a declaration `mod r#mod;`, an `include!`
/// call, an import that renames `include` or an unterminated string
/// literal declares none.
pub(crate) fn follows(source: &str, name: &str, file: &str) -> bool {
    let named = |(inline, declared, path, _): &Declared<'_>| {
        inline.is_empty() && *declared == name && *path == Some(file)
    };
    declared_modules(source, false).is_ok_and(|declared| declared.iter().any(named))
}

/// Each `mod NAME;` that `source` declares, as the names of the inline
/// modules enclosing the declaration, NAME, the FILE of its `path`
/// attribute where it has one in the form the walk follows, and whether a
/// build without `test` leaves the declaration out, in file order. A
/// declaration is left out where it stands in a range that the attempt
/// guard's reader gives for the predicates that are false in every build
/// without `test` (`left_out` with `excludes_without_test`): under such a
/// `cfg` of its own, or inside an inline module or another item that
/// stands under one. The count of the ranges that reader flags is not
/// read: such a range runs past its item's end only through the commas of
/// a list of fields, arguments or arms, and no declaration that the
/// compiler takes stands among those.
/// The source is read without a leading byte order mark, as the compiler
/// and [`dropped_line`] read it.
/// `outside` says that `source` is read by the rule for a source under no
/// `src` tree: it stands under none, a followed attribute names it, or the
/// declarations of a source read so reach it.
///
/// # Errors
///
/// A finding for a `path` attribute in any other form or place
/// ([`UNFOLLOWED`]), a declaration `mod r#mod;`, an `include!` call, an
/// import that renames `include` or an unterminated string literal,
/// each of which can bring in source text that the module walk does not
/// resolve; and, for a source that is `outside`, a finding for a macro's
/// definition and for a macro's call in the place of an item at module
/// scope ([`MACRO`]), either of which can declare a module that the tokens
/// do not name. The arm for the import reads the word `include` ahead of
/// `as` wherever it stands, so a value of that name cast with `as` fails
/// the walk as the rename does.
fn declared_modules(source: &str, outside: bool) -> Result<Vec<Declared<'_>>, String> {
    // The compiler strips a leading byte order mark; kept, it would stand as
    // a token ahead of the file's first item. `followed` takes its offsets
    // against the same text.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let tokens = tokens(source);
    let (gated, _) = left_out(source, &tokens, excludes_without_test);
    let mut found = Vec::new();
    let mut inline: Vec<(&str, usize)> = Vec::new();
    let mut depth = 0;
    // How many parentheses and brackets stand open.
    let mut open = 0_usize;
    // The `mod` that the last followed attribute stands on, and its FILE.
    // The attributes of that item are read once, from its first that names
    // `path`.
    let mut file: Option<(usize, &str)> = None;
    for (i, &token) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1).copied().unwrap_or("");
        let after = tokens.get(i + 2).copied().unwrap_or("");
        match token {
            UNTERMINATED => return Err(UNTERMINATED.to_owned()),
            "#" if file.is_none() && attribute_names_path(&tokens[i + 1..]) => {
                let top = depth == 0 && open == 0;
                file = Some(
                    followed(source, &tokens, i, top)
                        .map_err(|close| format!("{UNFOLLOWED}: {close}"))?,
                );
            }
            // An import can give the macro another name, and a call under that
            // name reads as any other macro's.
            "include" if matches!(next, "!" | "as") => {
                return Err(
                    "`include!`, or an import that renames it, which the guard does not follow"
                        .to_owned(),
                );
            }
            "!" if outside => {
                let name = i.checked_sub(1).map_or("", |at| tokens[at]);
                let word = is_identifier;
                // The token ahead of the macro's path. A call in the place of an
                // item follows the close of the item or attribute before it, or
                // opens its module.
                let mut ahead = tokens[..i].iter();
                let ahead = ahead.rfind(|&&token| token != "::" && !word(token));
                let item = ahead.is_none_or(|&token| matches!(token, ";" | "}" | "]" | "{"));
                let scope = inline.last().map_or(0, |&(_, at)| at + 1);
                let call = item && open == 0 && depth == scope && matches!(next, "(" | "[" | "{");
                if name == "macro_rules" || call && word(name) {
                    return Err(MACRO.to_owned());
                }
            }
            "mod" if after == ";" => {
                // The tokens drop the `r#` of a raw name, so NAME reads `mod` for
                // `mod r#mod;` alone. The compiler looks for the children of that
                // module's flat file under `mod/`, and the walk would take a file
                // named `mod.rs` as one that owns its directory.
                if next == "mod" {
                    return Err(RAW_MOD.to_owned());
                }
                let enclosing = inline.iter().map(|&(name, _)| name).collect();
                let file = file.take_if(|(at, _)| *at == i).map(|(_, file)| file);
                let left = gated.iter().any(|range| range.contains(&i));
                found.push((enclosing, next, file, left));
            }
            "mod" if after == "{" => inline.push((next, depth)),
            "{" => depth += 1,
            "}" => {
                depth = depth.saturating_sub(1);
                if inline.last().is_some_and(|&(_, at)| at == depth) {
                    inline.pop();
                }
            }
            "(" | "[" => open += 1,
            ")" | "]" => open = open.saturating_sub(1),
            _ => {}
        }
    }
    Ok(found)
}

/// The file that a followed `path` attribute's `file` names from the
/// source at `declaring`: `file` against that source's directory, each `.`
/// and `..` applied by the path's text; `None` for a `file` that leaves
/// the workspace's root. [`followed`] has held `file` to its shape.
fn attributed(declaring: &str, file: &str) -> Option<String> {
    let mut parts: Vec<&str> = declaring.split('/').collect();
    parts.pop();
    for part in file.split('/') {
        match part {
            "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The binary sources of `members` in `files`, with the findings for the
/// sources the walk cannot follow.
///
/// The roots of each member are its `src/main.rs`, each `src/bin/NAME.rs`,
/// each `src/bin/NAME/main.rs` and each `path` of a `[[bin]]` table. The walk
/// resolves each `mod NAME;` as Cargo does: in a root or a `mod.rs` file,
/// against the file's directory; in any other file `F.rs`, against the
/// directory `F`; in both cases below the enclosing inline modules, to
/// `NAME.rs` or `NAME/mod.rs`, and to both is a finding. A declaration
/// with a followed `path` attribute resolves to the file [`attributed`]
/// gives, which is walked as a root is: the compiler reads each such file
/// as one that owns its directory. Such a file, and each file that its
/// declarations reach below it, is read by the rule for a source under no
/// `src` tree, wherever it stands ([`MACRO`]): a macro there can declare a
/// module that no token names. A followed attribute whose FILE names a
/// file under a member's `src/bin` is a finding, and the file is walked:
/// the closed-gates rule tells one binary's own sources by that place. A
/// file is walked once for each directory
/// it owns, each rule it is read by and each way it is reached, under a
/// gate or under none. A root is compiled in every build of its binary,
/// and so is each file that declarations reach from it none of which a
/// `cfg` that is false in every build without `test` leaves out
/// ([`declared_modules`]); such a `cfg` holds for every file below its
/// declaration. A source so compiled whose path [`test_source`] names is a
/// finding ([`TEST_NAMED`]). Every file under a member's
/// `src/bin/` is a binary source, reached or not.
pub(crate) fn binary_sources(
    files: &Files,
    members: &BTreeMap<String, String>,
) -> (BTreeSet<String>, Vec<String>) {
    let mut findings = Vec::new();
    let mut reached = BTreeSet::new();
    let mut pending = Vec::new();
    for dir in members.values() {
        let main = format!("{dir}/src/main.rs");
        if files.contains_key(&main) {
            pending.push((main, true, false, false));
        }
        let bin = format!("{dir}/src/bin/");
        for path in files.keys().filter(|path| path.starts_with(&bin)) {
            reached.insert(path.clone());
            let rest = &path[bin.len()..];
            if !rest.contains('/')
                || rest
                    .split_once('/')
                    .is_some_and(|(_, file)| file == "main.rs")
            {
                pending.push((path.clone(), true, false, false));
            }
        }
        let manifest = format!("{dir}/Cargo.toml");
        for path in string_fields(&files[&manifest], "[[bin]]", "path") {
            let path = format!("{dir}/{}", path.trim_start_matches("./"));
            if files.contains_key(&path) {
                pending.push((path, true, false, false));
            } else {
                findings.push(format!(
                    "{manifest}: binary source {path}, which the guard does not read"
                ));
            }
        }
    }
    let mut walked = BTreeSet::new();
    // `gated` says that a declaration on the way to the file stands under a `cfg` that is false
    // in every build without `test`.
    while let Some((path, owns, stricter, gated)) = pending.pop() {
        reached.insert(path.clone());
        let base = if owns || path.ends_with("/mod.rs") {
            path.rsplit_once('/').map_or("", |(dir, _)| dir)
        } else {
            path.strip_suffix(".rs").unwrap_or(&path)
        };
        // A file that a followed attribute names, and each file below it, is
        // read as a source under no `src` tree is. The visited state holds the
        // rule a file is read by, so a file walked first below a plain
        // declaration is walked again where a followed attribute reaches it,
        // and the gate it was reached under, so a file walked first below a
        // gate is walked again where a declaration under none reaches it.
        let outside = stricter || path.split('/').nth(2) != Some("src");
        if !walked.insert((path.clone(), base.to_owned(), outside, gated)) {
            continue;
        }
        let mut finding = |finding: String| {
            let finding = format!("{path}: {finding}");
            if !findings.contains(&finding) {
                findings.push(finding);
            }
        };
        if !gated && test_source(&path) {
            finding(TEST_NAMED.to_owned());
        }
        let modules = match declared_modules(&files[&path], outside) {
            Ok(modules) => modules,
            Err(found) => {
                finding(found);
                continue;
            }
        };
        for (inline, name, file, left) in modules {
            let gated = gated || left;
            if let Some(file) = file {
                match attributed(&path, file) {
                    Some(target) if files.contains_key(&target) => {
                        let bin = |dir: &String| target.starts_with(&format!("{dir}/src/bin/"));
                        if members.values().any(bin) {
                            finding(format!(
                                "mod {name}: its `path` names {target}, a binary's own source under `src/bin`"
                            ));
                        }
                        pending.push((target, true, true, gated));
                    }
                    Some(target) => finding(format!(
                        "mod {name}: its `path` names {target}, which the guard does not read"
                    )),
                    None => finding(format!(
                        "mod {name}: its `path` leaves the workspace's root"
                    )),
                }
                continue;
            }
            let dir = inline
                .iter()
                .fold(base.to_owned(), |dir, module| format!("{dir}/{module}"));
            let named: Vec<String> = [format!("{dir}/{name}.rs"), format!("{dir}/{name}/mod.rs")]
                .into_iter()
                .filter(|file| files.contains_key(file))
                .collect();
            match named.len() {
                0 => finding(format!("mod {name} resolves to no file")),
                1 => {}
                _ => finding(format!("mod {name} resolves to two files")),
            }
            pending.extend(
                named
                    .into_iter()
                    .map(|found| (found, false, outside, gated)),
            );
        }
    }
    (reached, findings)
}

/// Each file that [`binary_sources`] reaches in `files` outside the `src`
/// trees, as its key and its text, in key order: a source that a binary
/// compiles and that a reader of the `src` trees alone passes. A reached
/// file under a member's `src` stands in those trees and is left out, so a
/// guard that reads the trees and these files reads it once. The walk's
/// findings are dropped: the adapter rule fails for each.
///
/// # Panics
///
/// If [`members`] refuses `files`.
pub(crate) fn reached_outside(files: &Files) -> Vec<(String, String)> {
    let members = members(files).unwrap_or_else(|finding| panic!("{finding}"));
    let (reached, _) = binary_sources(files, &members);
    let outside = |path: &String| path.split('/').nth(2) != Some("src");
    let keyed = |path: String| {
        let text = files[&path].clone();
        (path, text)
    };
    reached.into_iter().filter(outside).map(keyed).collect()
}

/// [`reached_outside`] over `files` and, beside its files, each file under
/// another member's `src` that a binary of the package [`GUARDED`] reaches,
/// as its key and its text, in key order: what a guard that reads that one
/// package's `src` tree alone reads beside the tree. A binary of the
/// package compiles such a file, and it stands neither in the package's
/// tree nor outside every tree. A reached file under the package's own
/// `src` stands in the tree such a guard reads and is left out, so the
/// guard reads it once. The roots of another member's binaries add no file
/// under a `src`: that member's library may name what such a guard holds
/// this package to. The walks' findings are dropped: the adapter rule fails
/// for each.
///
/// # Panics
///
/// If [`members`] refuses `files` or names no package [`GUARDED`].
pub(crate) fn reached_past_own(files: &Files) -> Vec<(String, String)> {
    let members = members(files).unwrap_or_else(|finding| panic!("{finding}"));
    let dir = members
        .get(GUARDED)
        .unwrap_or_else(|| panic!("{GUARDED} is no workspace member"));
    let package = BTreeMap::from([(GUARDED.to_owned(), dir.clone())]);
    let (compiled, _) = binary_sources(files, &package);
    let own = format!("{dir}/src/");
    let beside = |path: &String| path.split('/').nth(2) == Some("src") && !path.starts_with(&own);
    let mut taken: BTreeMap<String, String> = reached_outside(files).into_iter().collect();
    for path in compiled.into_iter().filter(beside) {
        let text = files[&path].clone();
        taken.insert(path, text);
    }
    taken.into_iter().collect()
}

/// What the walk hands the guards of the checkout: [`reached_outside`] and
/// [`reached_past_own`] over the files the adapter rule's walk reads there
/// ([`walk_files`]). The first call of a test process reads the files, once
/// for both, and every call returns that one read.
///
/// # Panics
///
/// As [`walk_files`], [`reached_outside`] and [`reached_past_own`] do.
fn checkout() -> &'static [Vec<(String, String)>; 2] {
    static FILES: OnceLock<[Vec<(String, String)>; 2]> = OnceLock::new();
    FILES.get_or_init(|| {
        let files = walk_files();
        [reached_outside(&files), reached_past_own(&files)]
    })
}

/// [`reached_outside`] over the files the adapter rule's walk reads in the
/// checkout ([`checkout`]).
///
/// # Panics
///
/// As [`checkout`] does.
pub(crate) fn reached() -> &'static [(String, String)] {
    &checkout()[0]
}

/// [`reached_past_own`] over the files the adapter rule's walk reads in the
/// checkout ([`checkout`]).
///
/// # Panics
///
/// As [`checkout`] does.
pub(crate) fn reached_own() -> &'static [(String, String)] {
    &checkout()[1]
}

/// Each finding of the adapter rule over `files` with `adapters` as the
/// listed names: a walk finding from [`binary_sources`], a file the walk
/// reaches under the `benches` of a crate outside [`BENCHED`], a binary
/// source whose first line the compiler drops ([`dropped_line`]), a binary
/// source that holds a listed name as an identifier, and a listed name that
/// no source under a member's `src` declares after `struct`, `enum`,
/// `trait`, `type` or `union`. The walk's map holds files outside the `src`
/// trees as well; a declaration there, in a file that no crate need
/// compile, would let a listed name stand for no adapter.
fn adapter_findings(files: &Files, adapters: &[&str]) -> Vec<String> {
    let members = match members(files) {
        Ok(members) => members,
        Err(finding) => return vec![finding],
    };
    let (reached, mut findings) = binary_sources(files, &members);
    for path in &reached {
        let benched = |package: &&str| path.starts_with(&format!("{package}/benches/"));
        if path.split('/').nth(2) == Some("benches") && !BENCHED.iter().any(benched) {
            findings.push(format!(
                "{path}: a binary source under a `benches` that the closed-gates rule does not read"
            ));
        }
        let tokens = tokens(&files[path]);
        if dropped_line(&files[path]) {
            findings.push(format!("{path}: {DROPPED_LINE}"));
        }
        for name in adapters {
            if tokens.contains(name) {
                findings.push(format!("{path} names the mutating adapter {name}"));
            }
        }
    }
    for name in adapters {
        let declared = files
            .iter()
            .filter(|(path, source)| {
                path.ends_with(".rs")
                    && path.split('/').nth(2) == Some("src")
                    && source.contains(name)
            })
            .any(|(_, source)| {
                tokens(source).windows(2).any(|pair| {
                    matches!(pair[0], "struct" | "enum" | "trait" | "type" | "union")
                        && pair[1] == *name
                })
            });
        if !declared {
            findings.push(format!(
                "MUTATING_ADAPTERS lists {name}, which no workspace source declares as a type"
            ));
        }
    }
    findings
}

/// `files` with `path`'s text replaced through `edit`, which must change it.
pub(crate) fn edited(mut files: Files, path: &str, edit: impl FnOnce(&str) -> String) -> Files {
    let text = files.get_mut(path).expect("a workspace file");
    let changed = edit(text);
    assert_ne!(&changed, text, "the plant edits {path}");
    *text = changed;
    files
}

/// `files` with each `(path, text)` of `plants` added or replaced.
fn planted(mut files: Files, plants: &[(&str, &str)]) -> Files {
    for (path, text) in plants {
        files.insert((*path).to_owned(), (*text).to_owned());
    }
    files
}

#[test]
fn the_guards_read_ends_at_a_package_with_a_manifest_until_it_holds_a_src_directory() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "guard-manifest", 0o700);
    fs::write(root.join("Cargo.toml"), "[workspace]").unwrap();
    fs::create_dir_all(root.join("crates/pack")).unwrap();
    fs::write(root.join("crates/pack/Cargo.toml"), "[package]").unwrap();
    let read = std::panic::catch_unwind(|| files_within(&root));
    let message = read.expect_err("a package with a manifest alone");
    let message = message.downcast_ref::<String>().unwrap();
    assert_eq!(message, "crates/pack: a manifest and no src directory");
    fs::create_dir(root.join("crates/pack/src")).unwrap();
    fs::write(root.join("crates/pack/src/lib.rs"), "fn b(){}").unwrap();
    let held = [
        ("Cargo.toml", "[workspace]"),
        ("crates/pack/Cargo.toml", "[package]"),
        ("crates/pack/src/lib.rs", "fn b(){}"),
    ];
    let held: Files = (held.iter())
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect();
    assert_eq!(files_within(&root), held);
    fs::remove_dir_all(&root).unwrap();
}

/// The key of the file that the binary root of [`reaching`] takes from
/// outside the `src` trees.
pub(crate) const REACHED: &str = "crates/kestrike/benches/planted/entry.rs";

/// A tree of one package whose binary root, under its `src/bin`, takes
/// [`REACHED`] from its `benches` by the followed form, with `text` as that
/// file's source. Each guard that reads [`reached_outside`] judges this
/// tree with its own name in `text`.
pub(crate) fn reaching(text: &str) -> Files {
    let root = "#[path = \"../../benches/planted/entry.rs\"]\nmod entry;\nfn main() {}";
    let package = "[package]\nname = \"kestrike\"\n";
    planted(
        Files::new(),
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            ("crates/kestrike/Cargo.toml", package),
            ("crates/kestrike/src/bin/planted.rs", root),
            (REACHED, text),
        ],
    )
}

/// The key of the file that the entry of [`reaching_shared`] takes from
/// another package's `src`.
pub(crate) const SHARED: &str = "crates/kestrike-tools/src/planted_shared.rs";

/// [`reaching`]'s tree with two hops: the file its binary root takes from
/// the package's `benches` takes [`SHARED`] in turn by the followed form,
/// with `text` as that file's source. A guard that reads the package's own
/// `src` tree alone judges this tree with its own name in `text`.
pub(crate) fn reaching_shared(text: &str) -> Files {
    let entry = "#[path = \"../../../kestrike-tools/src/planted_shared.rs\"]\nmod shared;";
    planted(reaching(entry), &[(SHARED, text)])
}

/// Kestrike's manifest, and `spdk-sys`'s, declare exactly the
/// normal and build dependencies their rows of [`DEPENDENCIES`] pin.
#[test]
fn kestrike_declares_only_its_pinned_dependencies() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = workspace();
    let findings = dependency_findings(&files, DEPENDENCIES);
    assert!(findings.is_empty(), "{findings:#?}");
    let findings = form_findings(&files, OPTIONAL);
    assert!(findings.is_empty(), "{findings:#?}");
}

/// No binary source of the workspace names a listed mutating adapter. The
/// walk reaches each member's `src/main.rs` and at least one module file
/// that a binary declares, so the rule reads more than the roots. It
/// reaches sources under a test's name as well, so the rule on such a
/// source judged some of the checkout's and found each under a gate.
#[test]
fn no_binary_names_a_mutating_adapter() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = walk_files();
    let findings = adapter_findings(&files, MUTATING_ADAPTERS);
    assert!(findings.is_empty(), "{findings:#?}");
    let (reached, _) = binary_sources(&files, &members(&files).unwrap());
    assert!(
        reached.iter().any(|path| test_source(path)),
        "the walk reaches no source under a test's name: {reached:#?}"
    );
    let mains: Vec<&String> = files
        .keys()
        .filter(|path| path.ends_with("/src/main.rs"))
        .collect();
    assert!(!mains.is_empty(), "the workspace holds no src/main.rs");
    for main in mains {
        assert!(reached.contains(main), "the walk misses {main}");
    }
    assert!(
        reached
            .iter()
            .any(|path| !path.ends_with("/src/main.rs") && !path.contains("/src/bin/")),
        "the walk follows no module: {reached:#?}"
    );
}

/// A dependency added to Kestrike's manifest fails the dependency
/// rule by its key, in each table form a normal or build dependency takes,
/// and so does one added to `spdk-sys` or one removed from Kestrike.
/// A dev-dependency added beside them passes.
#[test]
fn a_dependency_added_to_the_manifest_fails_the_dependency_rule() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike/Cargo.toml";
    let files = workspace();
    assert_eq!(dependency_findings(&files, DEPENDENCIES), [""; 0]);
    let in_table = edited(files.clone(), MANIFEST, |text| {
        text.replacen(
            "subtle = \"2.6.1\"\n",
            "subtle = \"2.6.1\"\nhmac = \"=0.13.0\"\n",
            1,
        )
    });
    assert_eq!(
        dependency_findings(&in_table, DEPENDENCIES),
        [format!(
            "{MANIFEST} declares hmac, which DEPENDENCIES does not pin for kestrike"
        )]
    );
    for (table, key) in [
        ("[dependencies]\nureq = \"3.5.2\"\n", "ureq"),
        ("[dependencies.tokio]\nversion = \"1\"\n", "tokio"),
        ("[build-dependencies]\ncc = \"1\"\n", "cc"),
        (
            "[target.'cfg(unix)'.build-dependencies]\nbindgen.workspace = true\n",
            "bindgen",
        ),
    ] {
        let added = edited(files.clone(), MANIFEST, |text| format!("{text}\n{table}"));
        assert_eq!(
            dependency_findings(&added, DEPENDENCIES),
            [format!(
                "{MANIFEST} declares {key}, which DEPENDENCIES does not pin for kestrike"
            )],
            "{table}"
        );
    }
    let member = edited(files.clone(), MANIFEST, |text| {
        format!("{text}\n[dependencies]\nkestrike-aws = {{ path = \"../kestrike-aws\" }}\n")
    });
    assert_eq!(
        dependency_findings(&member, DEPENDENCIES),
        [
            format!("{MANIFEST} declares kestrike-aws, which DEPENDENCIES does not pin for kestrike"),
            "crates/kestrike-aws/Cargo.toml: kestrike-aws is a workspace crate among the dependencies of kestrike, and DEPENDENCIES has no row for it".to_owned(),
        ]
    );
    let unrowed: Vec<(&str, &[&str])> = DEPENDENCIES
        .iter()
        .copied()
        .filter(|(krate, _)| *krate != "kept-threads")
        .collect();
    assert_eq!(
        dependency_findings(&files, &unrowed),
        [
            "crates/kept-threads/Cargo.toml: kept-threads is a workspace crate among the dependencies of kestrike, and DEPENDENCIES has no row for it"
        ]
    );
    let through_spdk = edited(files.clone(), "crates/spdk-sys/Cargo.toml", |text| {
        format!("{text}\n[dependencies]\nlibc = \"0.2.189\"\n")
    });
    assert_eq!(
        dependency_findings(&through_spdk, DEPENDENCIES),
        ["crates/spdk-sys/Cargo.toml declares libc, which DEPENDENCIES does not pin for spdk-sys"]
    );
    let removed = edited(files.clone(), MANIFEST, |text| {
        text.replacen("subtle = \"2.6.1\"\n", "", 1)
    });
    assert_eq!(
        dependency_findings(&removed, DEPENDENCIES),
        [format!(
            "DEPENDENCIES pins subtle for kestrike, which {MANIFEST} does not declare"
        )]
    );
    let dev_only = edited(files, MANIFEST, |text| {
        format!("{text}\n[dev-dependencies]\nproptest = \"1\"\n")
    });
    assert_eq!(dependency_findings(&dev_only, DEPENDENCIES), [""; 0]);
}

#[test]
fn a_pinned_optional_dependency_in_another_form_fails_the_form_rule() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike/Cargo.toml";
    const SERDE: &str = "serde = { version = \"1.0\", features = [\"derive\"], optional = true }\n";
    const JSON: &str = "serde_json = { version = \"1.0\", optional = true }\n";
    const MEASURE: &str = "measure = [\"dep:serde\", \"dep:serde_json\"]\n";
    let files = workspace();
    assert_eq!(form_findings(&files, OPTIONAL), [""; 0]);
    let behind = |key: &str| {
        format!(
            "{MANIFEST} declares {key} without `optional = true`, which OPTIONAL pins behind the feature measure"
        )
    };
    let enabled = |features: &str, key: &str| {
        format!(
            "{MANIFEST}: the features {features} list dep:{key}, which OPTIONAL pins to the feature measure alone"
        )
    };
    let other = |features: &str, key: &str| {
        format!("{MANIFEST}: the features {features} enable {key} by an entry other than dep:{key}")
    };
    let rows: [(&str, &str, Vec<String>); 12] = [
        (
            SERDE,
            "serde = { version = \"1.0\", features = [\"derive\"] }\n",
            vec![behind("serde")],
        ),
        (JSON, "serde_json = \"1.0\"\n", vec![behind("serde_json")]),
        (
            JSON,
            "serde_json = { version = \"1.0\", optional = false }\n",
            vec![behind("serde_json")],
        ),
        (
            MEASURE,
            "measure = [\"dep:serde\", \"dep:serde_json\"]\nwide = [\"dep:serde\"]\n",
            vec![enabled("[\"measure\", \"wide\"]", "serde")],
        ),
        (
            MEASURE,
            "measure = [\"dep:serde\"]\n",
            vec![enabled("[]", "serde_json")],
        ),
        (
            MEASURE,
            "measure = [\n    \"dep:serde\",\n    \"dep:serde_json\",\n]\nderived = [\"serde/derive\"]\n",
            vec![other("[\"derived\"]", "serde")],
        ),
        (
            MEASURE,
            "measure = [\"serde\", \"serde_json\"]\n",
            vec![
                enabled("[]", "serde"),
                other("[\"measure\"]", "serde"),
                enabled("[]", "serde_json"),
                other("[\"measure\"]", "serde_json"),
            ],
        ),
        (
            MEASURE,
            "measure = [\"dep:serde\", \"dep:serde_json\"]\nweak = [\"serde?/derive\"]\n",
            Vec::new(),
        ),
        (
            "subtle = \"2.6.1\"\n",
            "subtle = { version = \"2.6.1\", optional = true }\n",
            vec![format!(
                "{MANIFEST} declares subtle with `optional = true`, which OPTIONAL does not pin"
            )],
        ),
        (
            "subtle = \"2.6.1\"\n",
            "subtle = \"2.6.1\"\nserde = \"1.0\"\n",
            vec![behind("serde")],
        ),
        (
            SERDE,
            "serde.version = \"1.0\"\nserde.optional = true\n",
            Vec::new(),
        ),
        (
            MEASURE,
            "measure = [\"dep:serde\", \"dep:serde_json\"]\n\n\
             [target.'cfg(not(target_os = \"dependencies.example\"))'.dependencies]\n\
             serde = \"1.0\"\n",
            vec![behind("serde")],
        ),
    ];
    for (from, to, expected) in rows {
        let plant = edited(files.clone(), MANIFEST, |text| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replacen(from, to, 1)
        });
        assert_eq!(form_findings(&plant, OPTIONAL), expected, "{to}");
        assert_eq!(dependency_findings(&plant, DEPENDENCIES), [""; 0], "{to}");
    }
    let tabled = edited(files.clone(), MANIFEST, |text| {
        let text = text.replacen(JSON, "", 1);
        format!("{text}\n[dependencies.serde_json]\nversion = \"1.0\"\noptional = true\n")
    });
    assert_eq!(form_findings(&tabled, OPTIONAL), [""; 0]);
    let unpinned: Vec<(&str, &str)> = OPTIONAL.iter().copied().skip(1).collect();
    assert_eq!(
        form_findings(&files, &unpinned),
        [format!(
            "{MANIFEST} declares serde with `optional = true`, which OPTIONAL does not pin"
        )]
    );
    let absent = [
        ("serde", "measure"),
        ("serde_json", "measure"),
        ("toml", "measure"),
    ];
    assert_eq!(
        form_findings(&files, &absent),
        [
            format!("OPTIONAL pins toml, which {MANIFEST} does not declare"),
            enabled("[]", "toml"),
        ]
    );
}

/// With a list of one made-up adapter name, a binary source that names it
/// fails the adapter rule: a crate's `src/main.rs`, a file under `src/bin/`,
/// a module of a module that `src/main.rs` declares, a module declared
/// inside an inline module, and a `mod.rs` module. The same name in a
/// library source, or in a comment or string literal of a binary, passes,
/// and every plant passes under an empty list.
#[test]
fn a_binary_that_names_a_listed_adapter_fails_the_adapter_rule() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const PLANTED: &str = "PlantedVolumeWriter";
    const MAIN: &str = "crates/kestrike-aws/src/main.rs";
    const BIN: &str = "crates/kestrike-aws/src/bin/actuate.rs";
    const SERVE: &str = "crates/kestrike-aws/src/serve.rs";
    const STEP: &str = "crates/kestrike-aws/src/serve/step.rs";
    const SERVE_MOD: &str = "crates/kestrike-aws/src/serve/mod.rs";
    const ACT: &str = "crates/kestrike-aws/src/tick/act.rs";
    let declaration = format!("pub struct {PLANTED};");
    let declared = planted(
        walk_files(),
        &[("crates/kestrike-aws/src/planted.rs", &declaration)],
    );
    assert_eq!(adapter_findings(&declared, &[PLANTED]), [""; 0]);
    let names = format!("fn main() {{ let _ = kestrike_aws::{PLANTED}; }}");
    let uses = format!("use kestrike_aws::{PLANTED};");
    let cases: [(&[(&str, &str)], &str); 5] = [
        (&[(MAIN, &names)], MAIN),
        (&[(BIN, &names)], BIN),
        (
            &[
                (MAIN, "mod serve;\nfn main() {}"),
                (SERVE, "mod step;"),
                (STEP, &uses),
            ],
            STEP,
        ),
        (
            &[
                (MAIN, "mod tick {\n    pub mod act;\n}\nfn main() {}"),
                (ACT, &uses),
            ],
            ACT,
        ),
        (
            &[(MAIN, "mod serve;\nfn main() {}"), (SERVE_MOD, &uses)],
            SERVE_MOD,
        ),
    ];
    for (plants, named) in cases {
        let tree = planted(declared.clone(), plants);
        assert_eq!(
            adapter_findings(&tree, &[PLANTED]),
            [format!("{named} names the mutating adapter {PLANTED}")],
            "{plants:?}"
        );
        assert_eq!(adapter_findings(&tree, &[]), [""; 0], "{plants:?}");
    }
    let quiet_text = format!("// {PLANTED}\nfn main() {{ let _ = \"{PLANTED}\"; }}");
    let quiet = planted(declared, &[(MAIN, &quiet_text)]);
    assert_eq!(adapter_findings(&quiet, &[PLANTED]), [""; 0]);
    let undeclared = [format!(
        "MUTATING_ADAPTERS lists {PLANTED}, which no workspace source declares as a type"
    )];
    assert_eq!(adapter_findings(&walk_files(), &[PLANTED]), undeclared);
    // A declaration under a `benches`, which the walk's map holds and no
    // crate need compile, declares no adapter: a rule that took it would
    // keep a listed name that names nothing.
    let benched = planted(
        walk_files(),
        &[("crates/kestrike-aws/benches/planted.rs", &declaration)],
    );
    assert_eq!(adapter_findings(&benched, &[PLANTED]), undeclared);
}

/// A file that a binary source reaches by a followed `path` attribute
/// alone is a binary source, and so is each file it reaches in turn. The
/// plants take the shape of a program whose root names a module under its
/// crate's `benches`, which names a file of another crate's `src`: a listed
/// name is found in each, and in an ordinary module of the first at the
/// place the compiler reads it, beside that file and not under a directory
/// of its name. The same edges with no listed name pass. A file that one
/// declaration reaches by its name and another by the attribute has its
/// module resolved against both directories, and a file reached by its
/// name alone has its attribute's FILE taken against the directory that
/// holds it, not the one it owns.
///
/// Each of these wrong walks misses a plant: one that stops at the
/// attribute, one that reads no file outside a `src` tree, one that
/// resolves a followed file's module as it does for a file reached by its
/// name, one that walks a file once whatever directory it owns, and one
/// that takes FILE against the directory the declaring file owns.
#[test]
fn a_file_reached_by_a_path_attribute_alone_is_read_as_a_binary_source() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const PLANTED: &str = "PlantedVolumeWriter";
    const MAIN: &str = "crates/kestrike-aws/src/main.rs";
    const ENTRY: &str = "crates/kestrike-aws/benches/planted/entry.rs";
    const INNER: &str = "crates/kestrike-aws/benches/planted/inner.rs";
    const DRIVER: &str = "crates/kestrike/src/planted_driver.rs";
    const SHARED: &str = "crates/kestrike-aws/src/shared.rs";
    let declaration = format!("pub struct {PLANTED};");
    let uses = format!("use kestrike_aws::{PLANTED};");
    let main = "#[path = \"../benches/planted/entry.rs\"]\nmod entry;\nfn main() {}";
    let entry = "#[allow(dead_code)]\n#[path = \"../../../kestrike/src/planted_driver.rs\"]\n\
                 #[cfg(unix)]\nmod driver;\nmod inner;";
    let declared = planted(
        walk_files(),
        &[
            ("crates/kestrike-aws/src/planted.rs", &declaration),
            (MAIN, main),
            (ENTRY, entry),
            (DRIVER, ""),
            (INNER, ""),
        ],
    );
    assert_eq!(adapter_findings(&declared, &[PLANTED]), [""; 0]);
    let (reached, _) = binary_sources(&declared, &members(&declared).unwrap());
    for file in [ENTRY, DRIVER, INNER] {
        assert!(reached.contains(file), "the walk misses {file}");
    }
    for named in [ENTRY, DRIVER, INNER] {
        let text = format!("{}\n{uses}", declared[named]);
        let tree = planted(declared.clone(), &[(named, &text)]);
        assert_eq!(
            adapter_findings(&tree, &[PLANTED]),
            [format!("{named} names the mutating adapter {PLANTED}")],
            "{named}"
        );
    }
    let elsewhere = "crates/kestrike-aws/benches/planted/entry/inner.rs";
    let mut moved = planted(declared.clone(), &[(elsewhere, &uses)]);
    moved.remove(INNER);
    assert_eq!(
        adapter_findings(&moved, &[PLANTED]),
        [format!("{ENTRY}: mod inner resolves to no file")]
    );
    // A followed file whose first line the compiler drops is a finding, and
    // the listed name behind that line is not seen: the tokens read the
    // line as the opening of a comment over the file.
    let hidden = format!("#!/*\n{uses}");
    let dropped = planted(declared.clone(), &[(ENTRY, &hidden)]);
    assert_eq!(
        adapter_findings(&dropped, &[PLANTED]),
        [format!("{ENTRY}: {DROPPED_LINE}")]
    );
    let twice = "mod shared;\n#[path = \"shared.rs\"]\nmod again;\nfn main() {}";
    let below = "crates/kestrike-aws/src/shared/leaf.rs";
    let beside = "crates/kestrike-aws/src/leaf.rs";
    let both = planted(
        declared.clone(),
        &[
            (MAIN, twice),
            (SHARED, "mod leaf;"),
            (below, &uses),
            (beside, &uses),
        ],
    );
    assert_eq!(
        adapter_findings(&both, &[PLANTED]),
        [beside, below].map(|leaf| format!("{leaf} names the mutating adapter {PLANTED}"))
    );
    let by_name = planted(
        declared,
        &[
            (MAIN, "mod shared;\nfn main() {}"),
            (SHARED, "#[path = \"leaf.rs\"]\nmod leaf;"),
            (below, ""),
            (beside, &uses),
        ],
    );
    assert_eq!(
        adapter_findings(&by_name, &[PLANTED]),
        [format!("{beside} names the mutating adapter {PLANTED}")]
    );
    // A `[[bin]]` table can name its root under the crate's `benches`, and
    // the walk reads that file as a root. A walk that kept such a path as a
    // source the guard does not read, or that took its roots from the `src`
    // trees alone, reads no name there.
    let root = "crates/kestrike-aws/benches/planted/root.rs";
    let table = "\n[[bin]]\nname = \"planted\"\npath = \"benches/planted/root.rs\"\n";
    let rooted = edited(
        planted(
            walk_files(),
            &[
                ("crates/kestrike-aws/src/planted.rs", &declaration),
                (root, &uses),
            ],
        ),
        "crates/kestrike-aws/Cargo.toml",
        |text| format!("{text}{table}"),
    );
    assert_eq!(
        adapter_findings(&rooted, &[PLANTED]),
        [format!("{root} names the mutating adapter {PLANTED}")]
    );

    // The closed-gates rule's map holds the `benches` of its two packages alone, and that
    // rule drops the walk's findings. A chain through another crate's `benches` would end
    // there for it, with the file's own declarations unread, so the adapter rule fails the
    // tree. A rule that followed such a chain in silence passes this tree.
    let tool = "#[path = \"../../benches/planted/entry.rs\"]\nmod entry;\nfn main() {}";
    let entry = "#[path = \"../../../kestrike/src/planted_driver.rs\"]\nmod driver;";
    let third = "crates/kestrike-tools/benches/planted/entry.rs";
    let outside = planted(
        walk_files(),
        &[
            ("crates/kestrike-tools/src/bin/planted.rs", tool),
            (third, entry),
            (DRIVER, ""),
        ],
    );
    assert_eq!(
        adapter_findings(&outside, &[]),
        [format!(
            "{third}: a binary source under a `benches` that the closed-gates rule does not read"
        )]
    );
    // The text of the closed-gates rule's own list, written from this guard's
    // list, so that a change of either list alone fails here.
    let packages = format!("const PACKAGES: [&str; {}] = {BENCHED:?};", BENCHED.len());
    assert!(
        include_str!("gates_closed_tests.rs").contains(&packages),
        "BENCHED names the packages whose benches the closed-gates rule reads: {packages}"
    );
}

/// The files a guard of the production sources reads beside the `src` trees
/// are the ones the walk reaches under none of them: the file a binary root
/// takes from a `benches` by a followed attribute, and a root that a
/// `[[bin]]` table names there with the file it takes. The file that one takes
/// in turn from another package's `src` stands in the trees such a guard
/// reads, and a file of the `benches` that no root reaches is compiled by
/// no binary. A reader that kept every reached file would hand such a guard
/// the `src` file twice, one that kept the whole `benches` would have it
/// judge a file that is no production source, and one that kept the `src`
/// trees alone would pass the file the root takes.
#[test]
fn the_files_reached_outside_src_are_the_walks_files_under_no_src_tree() {
    let unreached = "crates/kestrike/benches/planted/unreached.rs";
    let tree = planted(reaching_shared(""), &[(unreached, "")]);
    let entry = tree[REACHED].clone();
    let (walked, _) = binary_sources(&tree, &members(&tree).unwrap());
    for file in [REACHED, SHARED] {
        assert!(walked.contains(file), "premise: the walk reaches {file}");
    }
    assert_eq!(reached_outside(&tree), [(REACHED.to_owned(), entry)]);
    // A root that a `[[bin]]` table names under the package's `benches` is a reached file
    // itself, beside the file it takes by the followed form. A reader whose roots stand under
    // the `src` trees alone hands a guard of the production sources neither.
    let root = "crates/kestrike/benches/planted/root.rs";
    let takes = "#[path = \"entry.rs\"]\nmod entry;\nfn main() {}";
    let table = "[package]\nname = \"kestrike\"\n\n[[bin]]\nname = \"planted\"\npath = \"benches/planted/root.rs\"\n";
    let tabled = planted(
        Files::new(),
        &[
            ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
            ("crates/kestrike/Cargo.toml", table),
            (root, takes),
            (REACHED, ""),
        ],
    );
    assert_eq!(
        reached_outside(&tabled),
        [
            (REACHED.to_owned(), String::new()),
            (root.to_owned(), takes.to_owned())
        ]
    );
}

/// The files a guard of the one package's `src` tree reads beside that tree
/// are the walk's files under no `src` tree and the ones a binary of the
/// package reaches under another member's `src`. The root of the package's
/// binary, under the package's own `src`, stands in the tree such a guard
/// reads. A second member's binary takes a file from a third's `src` and
/// declares a module of its own, and neither is handed over: a guard of
/// this package holds no other member's sources to its rule. A reader that
/// kept the files under no `src` tree alone would pass the file that the
/// package's binary compiles from another package's tree, one that kept
/// every file the package's binaries reach would hand such a guard its own
/// tree's file twice, and one that walked from every member's roots would
/// hand it the other members' sources.
#[test]
fn the_files_reached_past_the_package_s_own_src_are_those_its_binaries_take_from_another_src() {
    const OTHER: &str = "crates/kestrike-tools/src/planted_other.rs";
    const SERVE: &str = "crates/kestrike-aws/src/serve.rs";
    let takes = "#[path = \"../../kestrike-tools/src/planted_other.rs\"]\nmod other;\nmod serve;\nfn main() {}";
    let tree = planted(
        reaching_shared(""),
        &[
            (
                "crates/kestrike-aws/Cargo.toml",
                "[package]\nname = \"kestrike-aws\"\n",
            ),
            ("crates/kestrike-aws/src/main.rs", takes),
            (SERVE, ""),
            (OTHER, ""),
        ],
    );
    let entry = tree[REACHED].clone();
    let (walked, _) = binary_sources(&tree, &members(&tree).unwrap());
    for file in [REACHED, SHARED, OTHER, SERVE] {
        assert!(walked.contains(file), "premise: the walk reaches {file}");
    }
    assert_eq!(
        reached_past_own(&tree),
        [
            (SHARED.to_owned(), String::new()),
            (REACHED.to_owned(), entry)
        ]
    );
}

/// A source under a test's name that a binary compiles in a build without
/// `test` fails the adapter rule by its path: the guards that judge the
/// production sources by a name pass a file of such a name unread. The
/// plants are [`reaching`]'s tree with `entry_tests.rs` in the place of
/// `entry.rs`. The file fails the rule where no `cfg` stands on its
/// declaration, where the `cfg` there holds in some build without `test`,
/// and where it is itself a binary's root. It passes under `cfg(test)` and
/// under a `cfg` of `test` together with the lab cfg, whose name the case
/// takes from the closed-gates rule, the one source of this guard's that
/// may hold it, and so does a file of such a name
/// below a gated file, where its own declaration bears no `cfg`: a gate
/// holds for every file below it. A file that one declaration reaches
/// under a gate and another under none fails, whichever the walk takes
/// first.
///
/// Each of these wrong rules passes a plant, or fails a tree that the
/// build compiles under `test` alone: one that passed each source of such
/// a name, one that failed each, one that took every `cfg` that names
/// `test` for a gate, one that asked for the gate on a file's own
/// declaration, and one whose visited state held a file without the gate
/// it was reached under.
#[test]
fn a_test_named_source_that_a_binary_compiles_without_test_fails_the_adapter_rule() {
    const ROOT: &str = "crates/kestrike/src/bin/planted.rs";
    const NAMED: &str = "crates/kestrike/benches/planted/entry_tests.rs";
    const LEAF: &str = "crates/kestrike/benches/planted/leaf_tests.rs";
    let takes = "#[path = \"../../benches/planted/entry_tests.rs\"]\nmod entry_tests;\n";
    let judged = |root: String| {
        let mut tree = planted(reaching(""), &[(ROOT, &root), (NAMED, "")]);
        tree.remove(REACHED);
        adapter_findings(&tree, &[])
    };
    let finding = |path: &str| vec![format!("{path}: {TEST_NAMED}")];
    assert_eq!(judged(format!("{takes}fn main() {{}}")), finding(NAMED));
    for gate in ["test".to_owned(), format!("all(test, {LAB})")] {
        let root = format!("#[cfg({gate})]\n{takes}fn main() {{}}");
        assert_eq!(judged(root), [""; 0], "{gate}");
    }
    for open in ["not(test)", "any(test, feature = \"measure\")", "unix"] {
        let root = format!("#[cfg({open})]\n{takes}fn main() {{}}");
        assert_eq!(judged(root), finding(NAMED), "{open}");
    }
    // One declaration reaches the file under a gate and a second under none, in either order: the
    // walk takes its pending files last first, so one of the two trees has it meet the gated
    // declaration first.
    let live = "#[path = \"../../benches/planted/entry_tests.rs\"]\nmod live;\n";
    for both in [
        format!("#[cfg(test)]\n{takes}{live}"),
        format!("{live}#[cfg(test)]\n{takes}"),
    ] {
        let root = format!("{both}fn main() {{}}");
        assert_eq!(judged(root), finding(NAMED), "{both}");
    }
    // The gate of the file that declares it: `entry.rs` declares `leaf_tests` with no `cfg`.
    let entry = "#[path = \"../../benches/planted/entry.rs\"]\nmod entry;\n";
    let below = |gate: &str| {
        let root = format!("{gate}{entry}fn main() {{}}");
        let tree = planted(reaching("mod leaf_tests;"), &[(ROOT, &root), (LEAF, "")]);
        adapter_findings(&tree, &[])
    };
    assert_eq!(below("#[cfg(test)]\n"), [""; 0]);
    assert_eq!(below(""), finding(LEAF));
    let rooted = "crates/kestrike/src/bin/planted_tests.rs";
    let tree = planted(reaching(""), &[(rooted, "fn main() {}")]);
    assert_eq!(adapter_findings(&tree, &[]), finding(rooted));
}

#[test]
fn a_binary_that_names_the_volume_writer_fails_the_listed_adapters() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MAIN: &str = "crates/kestrike-aws/src/main.rs";
    let tree = planted(
        walk_files(),
        &[(
            MAIN,
            "fn main() { let _ = kestrike_aws::ec2::VolumeActions::new; }",
        )],
    );
    assert_eq!(
        adapter_findings(&tree, MUTATING_ADAPTERS),
        [format!("{MAIN} names the mutating adapter VolumeActions")]
    );
}

/// A row of the trees in which a followed attribute reaches a macro: the
/// files planted, and each source at which the macro's finding stands.
type Reached<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str]);

/// A binary source whose compiled text the walk cannot resolve fails the
/// adapter rule under an empty list, each with its own finding: a `mod`
/// declaration with no file or with two; a followed `path` attribute whose
/// FILE names no file the guard reads, leaves the workspace or names a
/// file under a `src/bin`; a second
/// followed attribute of one source, read as the first is; a `path`
/// attribute in each form and place the walk does not follow, and with a
/// FILE of each shape it does not, a line break inside it among them, though the file it names stands in the
/// map; a declaration `mod r#mod;`; an `include!` call; an import that renames `include`, in a
/// root under `src` and in a followed file; an unterminated string literal; a first line
/// `#!` that opens no inner attribute; a macro's definition and a macro's
/// call in the place of an item at module scope, in a file under no `src`, in a
/// file under `src` that a followed attribute names and in a file below one; and a
/// `[[bin]]` path outside the files the guard reads. A root manifest with
/// another member list fails both rules.
#[test]
fn a_binary_source_the_walk_cannot_resolve_fails_the_adapter_rule() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MAIN: &str = "crates/kestrike-aws/src/main.rs";
    const ROW: &str = "../../kestrike/src/planted_row.rs";
    const ENTRY: &str = "crates/kestrike-aws/benches/tool/entry.rs";
    let files = planted(walk_files(), &[("crates/kestrike/src/planted_row.rs", "")]);
    let unfollowed = |close: &str| format!("a `path` attribute the guard does not follow: {close}");
    let item = "on an item that is no `mod NAME;` declaration";
    let nested = "inside a brace, a parenthesis or a bracket";
    let shape = "its content is not `path = \"FILE\"`";
    let value = "its value is no plain string literal without a backslash";
    for (text, finding) in [
        (
            "mod absent;\nfn main() {}".to_owned(),
            "mod absent resolves to no file".to_owned(),
        ),
        (
            "#[path = \"absent.rs\"]\nmod row;\nfn main() {}".to_owned(),
            "mod row: its `path` names crates/kestrike-aws/src/absent.rs, which the guard does not read"
                .to_owned(),
        ),
        (
            format!("#[path = \"{ROW}\"]\nmod row;\n#[path = \"absent.rs\"]\nmod next;"),
            "mod next: its `path` names crates/kestrike-aws/src/absent.rs, which the guard does not read"
                .to_owned(),
        ),
        (
            "#[path = \"../../../../kestrike/src/planted_row.rs\"]\nmod row;".to_owned(),
            "mod row: its `path` leaves the workspace's root".to_owned(),
        ),
        // The closed-gates rule tells the owner binary's sources by their place and takes
        // one reached set for every binary: a walk that followed this edge in silence
        // would let a second binary compile the owner's root with no change of that set.
        (
            "#[path = \"bin/kestrike-owner/main.rs\"]\nmod owner;\nfn main() {}".to_owned(),
            "mod owner: its `path` names crates/kestrike-aws/src/bin/kestrike-owner/main.rs, a binary's own source under `src/bin`"
                .to_owned(),
        ),
        (
            "#[path = \"/kestrike/src/planted_row.rs\"]\nmod row;".to_owned(),
            unfollowed("its FILE is absolute"),
        ),
        (
            "#[path = \"../../kestrike/src//planted_row.rs\"]\nmod row;".to_owned(),
            unfollowed("its FILE holds an empty component"),
        ),
        (
            "#[path = \"../src/../../kestrike/src/planted_row.rs\"]\nmod row;".to_owned(),
            unfollowed("its FILE holds a `..` behind a name"),
        ),
        (
            format!("#![path = \"{ROW}\"]\nmod row;"),
            unfollowed("an inner attribute"),
        ),
        (
            format!("#[path = \"{ROW}\"]\nmod row {{}}"),
            unfollowed("on an inline module"),
        ),
        (
            format!("#[path = \"{ROW}\"]\npub mod row;"),
            unfollowed("on an item with a visibility"),
        ),
        (
            format!("#[path = \"{ROW}\"]\npub(crate) mod row;"),
            unfollowed("on an item with a visibility"),
        ),
        (
            format!("#[path = \"{ROW}\"]\nfn main() {{}}"),
            unfollowed(item),
        ),
        (
            format!("#[path = \"{ROW}\"]\nuse std::fmt;"),
            unfollowed(item),
        ),
        (
            format!("#[path = \"a.rs\"]\n#[path = \"{ROW}\"]\nmod row;"),
            unfollowed("a second one on its declaration"),
        ),
        (
            format!("#[cfg_attr(unix, path = \"a.rs\")]\n#[path = \"{ROW}\"]\nmod row;"),
            unfollowed("a second one on its declaration"),
        ),
        (
            format!("mod inner {{\n    #[path = \"{ROW}\"]\n    mod row;\n}}"),
            unfollowed(nested),
        ),
        (
            format!("fn main() {{\n    #[path = \"{ROW}\"]\n    mod row;\n}}"),
            unfollowed(nested),
        ),
        (
            format!("declare!(#[path = \"{ROW}\"] mod row;);"),
            unfollowed(nested),
        ),
        (
            format!("declare![#[path = \"{ROW}\"] mod row;];"),
            unfollowed(nested),
        ),
        (
            format!("#[cfg_attr(unix, path = \"{ROW}\")]\nmod row;"),
            unfollowed(shape),
        ),
        (
            format!("#[path = concat!(\"{ROW}\")]\nmod row;"),
            unfollowed(shape),
        ),
        (
            format!("#[path = b\"{ROW}\"]\nmod row;"),
            unfollowed(shape),
        ),
        (
            format!("#[path = r\"{ROW}\"]\nmod row;"),
            unfollowed(value),
        ),
        (
            format!("#[path = r#\"{ROW}\"#]\nmod row;"),
            unfollowed(value),
        ),
        (
            "#[path = \"../../kestrike/src\\x2Fplanted_row.rs\"]\nmod row;".to_owned(),
            unfollowed(value),
        ),
        (
            "#[path = \"..\\\\..\\\\kestrike\\\\src\\\\planted_row.rs\"]\nmod row;".to_owned(),
            unfollowed(value),
        ),
        (
            "include!(\"actuate.rs\");".to_owned(),
            "`include!`, or an import that renames it, which the guard does not follow".to_owned(),
        ),
        (
            "fn main() { let _ = \"open; }".to_owned(),
            UNTERMINATED.to_owned(),
        ),
        // The compiler drops the first line and reads the declaration; the tokens read the
        // line as the opening of a comment that runs to the file's end.
        (
            "#!/*\nmod absent;\nfn main() {}".to_owned(),
            DROPPED_LINE.to_owned(),
        ),
        // The same line behind a byte order mark, which the compiler strips.
        (
            "\u{feff}#!/*\nmod absent;\nfn main() {}".to_owned(),
            DROPPED_LINE.to_owned(),
        ),
    ] {
        let tree = planted(files.clone(), &[(MAIN, &text)]);
        assert_eq!(
            adapter_findings(&tree, &[]),
            [format!("{MAIN}: {finding}")],
            "{text}"
        );
    }
    let plain = format!("#[path = \"{ROW}\"]\nmod row;\nfn main() {{}}");
    let followed = planted(files.clone(), &[(MAIN, &plain)]);
    assert_eq!(adapter_findings(&followed, &[]), [""; 0]);
    // A FILE with a line break written as CR LF is a finding though the map
    // holds a file of that name: the compiler reads the literal with LF
    // alone, so a walk that followed it would read another file than the
    // build.
    let broken = "crates/kestrike/src/planted\r\nrow.rs";
    let breaks = "#[path = \"../../kestrike/src/planted\r\nrow.rs\"]\nmod row;";
    let line_break = planted(files.clone(), &[(MAIN, breaks), (broken, "")]);
    assert_eq!(
        adapter_findings(&line_break, &[]),
        [format!(
            "{MAIN}: {}",
            unfollowed("its FILE holds a control character")
        )]
    );
    // `mod r#mod;` loads a flat `mod.rs`, whose children the compiler reads
    // under `mod/`. A walk that took that file as one that owns its
    // directory would read the file beside it and pass the one the build
    // compiles.
    let raw = planted(
        files.clone(),
        &[
            (MAIN, "mod r#mod;\nfn main() {}"),
            ("crates/kestrike-aws/src/mod.rs", "mod leaf;"),
            ("crates/kestrike-aws/src/leaf.rs", ""),
            ("crates/kestrike-aws/src/mod/leaf.rs", ""),
        ],
    );
    assert_eq!(adapter_findings(&raw, &[]), [format!("{MAIN}: {RAW_MOD}")]);
    // A macro of a followed file can declare a module that no token names: a
    // definition whose call writes the `mod`, at module scope or inside a
    // function, a call inside an inline module, and a call of a macro that
    // the file imports. The file each brings in names the listed adapter. A walk
    // that took the followed file's visible declarations as all of them
    // passes each tree; one that found a definition alone, a call alone or a
    // call inside no brace alone passes one of them; one that found a call
    // with a parenthesis alone, or behind a `;` and a `{` alone, passes a
    // call with a bracket at the file's start, one with a brace behind an
    // attribute or one behind an inline module's closing brace; one that
    // kept a closed inline module as the scope of what stands behind it
    // passes that last call too; one that took a byte order mark, which the
    // compiler strips, for a token ahead of a call at the file's start
    // passes that call; one that told a name by a letter, a digit or an
    // underscore passes a call of a macro whose name opens with a character
    // that can start a name and is none of them; and one that refused
    // each `!` refuses the last file, whose calls stand in an initializer
    // and in a function's body.
    let enters = "#[path = \"../benches/tool/entry.rs\"]\nmod entry;\nfn main() {}";
    let hidden = (
        "crates/kestrike-aws/benches/tool/hidden.rs",
        "use kestrike_aws::VolumeActions;",
    );
    let defined = "macro_rules! m { ($n:ident) => { mod $n; } }";
    for (entry, found) in [
        (format!("{defined}\nm!(hidden);"), true),
        ("use kestrike_aws::declare;\ndeclare!(hidden);".to_owned(), true),
        (format!("{defined}\nfn f() {{ m!(hidden); }}"), true),
        ("mod inner {\n    kestrike_aws::declare!(hidden);\n}".to_owned(), true),
        ("kestrike_aws::declare![hidden];".to_owned(), true),
        ("\u{feff}kestrike_aws::declare!(hidden);".to_owned(), true),
        ("kestrike_aws::\u{2118}!(hidden);".to_owned(), true),
        ("#[cfg(unix)]\nkestrike_aws::declare! { hidden }".to_owned(), true),
        ("mod inner {}\nkestrike_aws::declare!(hidden);".to_owned(), true),
        (
            "#![allow(dead_code)]\nstatic WORDS: &str = concat!(\"a\", \"b\");\nfn f() { assert!(!WORDS.is_empty()); }"
                .to_owned(),
            false,
        ),
    ] {
        let tree = planted(files.clone(), &[(MAIN, enters), (ENTRY, &entry), hidden]);
        let finding = format!("{ENTRY}: {MACRO}");
        assert_eq!(
            adapter_findings(&tree, MUTATING_ADAPTERS),
            if found { vec![finding] } else { Vec::new() },
            "{entry}"
        );
    }
    // An import that gives `include` another name is a finding of the source
    // that holds it, under `src` as outside it: a call under the new name
    // reads as any macro's, and in a function's body or an initializer the
    // walk reads no macro's call. The included file names the listed adapter
    // and no declaration names that file, so the one finding is the import's.
    // A walk that read the rename in a source under no `src` alone, or in a
    // `use` of one path alone, passes the first tree, whose root under `src`
    // renames the macro inside a group; one that told the import by the new
    // name's spelling passes the second, whose new name is a standard
    // macro's. In the third the call under the new name stands in an item's
    // place, and the rename ahead of it is the finding.
    let sized = (
        "crates/kestrike-aws/benches/tool/hidden.rs",
        "core::mem::size_of::<kestrike_aws::VolumeActions>()",
    );
    let grouped = format!("use std::{{env, include as inc}};\n{enters}");
    let called = "fn f() -> usize { super::inc!(\"hidden.rs\") }\nstatic SIZE: usize = super::inc!(\"hidden.rs\");";
    let familiar = "use std::include as println;\nstatic SIZE: usize = println!(\"hidden.rs\");";
    let in_place = "use std::include as inc;\ninc!(\"hidden.rs\");";
    let renamed = "`include!`, or an import that renames it, which the guard does not follow";
    let rows = [
        (grouped.as_str(), called, sized, MAIN),
        (enters, familiar, sized, ENTRY),
        (enters, in_place, hidden, ENTRY),
    ];
    let found = rows.map(|(main, entry, included, _)| {
        let tree = planted(files.clone(), &[(MAIN, main), (ENTRY, entry), included]);
        adapter_findings(&tree, MUTATING_ADAPTERS)
    });
    assert_eq!(found, rows.map(|(.., at)| vec![format!("{at}: {renamed}")]));
    // A directory named `src` below a `benches` is no `src` tree of a member.
    // A walk that took a source with a `src` anywhere on its way as one
    // under such a tree passes the macro of a followed file there.
    let deep = "crates/kestrike-aws/benches/src/entry.rs";
    let enters_deep = "#[path = \"../benches/src/entry.rs\"]\nmod entry;\nfn main() {}";
    let calls = format!("{defined}\nfn f() {{ m!(hidden); }}");
    let below_benches = planted(files.clone(), &[(MAIN, enters_deep), (deep, &calls)]);
    assert_eq!(
        adapter_findings(&below_benches, &[]),
        [format!("{deep}: {MACRO}")]
    );
    // A file that a followed attribute names is read by that rule wherever it
    // stands, and so is each file that its declarations reach. A root under
    // `src` takes `shared.rs` beside it by the attribute; the macro there, or
    // in the module `deep` that `shared.rs` declares by its name, writes a
    // `mod` whose file names the listed adapter, and that file is not read.
    // A walk that told the rule by the file's place passes both trees, and
    // one that held the followed file alone to it passes the second. Reached
    // by a plain `mod shared;` alone, `shared.rs` keeps the reading of a
    // source under `src` and records no finding. In the last two trees one
    // root reaches `shared/mod.rs` by its name and the other by a followed
    // attribute, and the file owns the same directory either way. Whichever
    // root the walk takes first, the file is walked by the stricter rule: a
    // walk whose visited state held the file and its directory alone, and so
    // kept the first visit's rule, passes the tree in which the plain
    // declaration comes first.
    let shared = "crates/kestrike-aws/src/shared.rs";
    let lower = "crates/kestrike-aws/src/deep.rs";
    let owner = "crates/kestrike-aws/src/shared/mod.rs";
    let tool = "crates/kestrike-aws/src/tool.rs";
    let table = "\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n";
    let takes = "#[path = \"shared.rs\"]\nmod shared;\nfn main() {}";
    let by_path = "#[path = \"shared/mod.rs\"]\nmod shared;\nfn main() {}";
    let by_name = "mod shared;\nfn main() {}";
    let idle = "fn main() {}";
    let declares = format!("{defined}\nm!(hidden);");
    let unread = [
        "crates/kestrike-aws/src/hidden.rs",
        "crates/kestrike-aws/src/shared/hidden.rs",
        "crates/kestrike-aws/src/deep/hidden.rs",
    ]
    .map(|file| (file, "use kestrike_aws::VolumeActions;"));
    let held: [Reached<'_>; 5] = [
        (
            &[(MAIN, takes), (tool, idle), (shared, &declares)],
            &[shared],
        ),
        (
            &[
                (MAIN, takes),
                (tool, idle),
                (shared, "mod deep;"),
                (lower, &declares),
            ],
            &[lower],
        ),
        (&[(MAIN, by_name), (tool, idle), (shared, &declares)], &[]),
        (
            &[(MAIN, by_name), (tool, by_path), (owner, &declares)],
            &[owner],
        ),
        (
            &[(MAIN, by_path), (tool, by_name), (owner, &declares)],
            &[owner],
        ),
    ];
    let stricter = held.map(|(plants, _)| {
        let tree = planted(files.clone(), &[plants, &unread[..]].concat());
        let tree = edited(tree, "crates/kestrike-aws/Cargo.toml", |text| {
            format!("{text}{table}")
        });
        adapter_findings(&tree, MUTATING_ADAPTERS)
    });
    let at = |source: &&str| format!("{source}: {MACRO}");
    assert_eq!(
        stricter,
        held.map(|(_, sources)| sources.iter().map(at).collect::<Vec<_>>())
    );
    let ambiguous = planted(
        files.clone(),
        &[
            (MAIN, "mod serve;\nfn main() {}"),
            ("crates/kestrike-aws/src/serve.rs", ""),
            ("crates/kestrike-aws/src/serve/mod.rs", ""),
        ],
    );
    assert_eq!(
        adapter_findings(&ambiguous, &[]),
        [format!("{MAIN}: mod serve resolves to two files")]
    );
    let (reached, _) = binary_sources(&ambiguous, &members(&ambiguous).unwrap());
    for file in ["serve.rs", "serve/mod.rs"] {
        assert!(reached.contains(&format!("crates/kestrike-aws/src/{file}")));
    }
    let outside = edited(files.clone(), "crates/kestrike-aws/Cargo.toml", |text| {
        format!("{text}\n[[bin]]\nname = \"actuate\"\npath = \"tools/actuate.rs\"\n")
    });
    assert_eq!(
        adapter_findings(&outside, &[]),
        [
            "crates/kestrike-aws/Cargo.toml: binary source crates/kestrike-aws/tools/actuate.rs, which the guard does not read"
        ]
    );
    let widened = edited(files, "Cargo.toml", |text| {
        text.replacen("\"crates/*\"", "\"crates/*\", \"tools/*\"", 1)
    });
    let finding = r#"Cargo.toml: workspace members ["crates/*", "tools/*"], where the guard reads ["crates/*"]"#;
    assert_eq!(adapter_findings(&widened, &[]), [finding]);
    assert_eq!(dependency_findings(&widened, DEPENDENCIES), [finding]);
}

/// The reader of the `benches` trees hands over each Rust file below one,
/// keyed from the root, and ends at a link, at a file that is no text and
/// at a name that is no UTF-8 text:
/// a linked file below a `benches`, a `benches` or a `src` that is a link,
/// and a member's directory that is one. A reader that followed a link
/// would hand the walk a map in which a followed FILE, its `..` applied by
/// the path's text, names another file than the compiler reads; one that
/// passed such a file by would leave the walk a finding in its place and
/// no word of the cause.
#[test]
fn the_benches_reader_ends_at_a_link_and_at_a_file_that_is_no_text() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "closed-clients-benches", 0o700);
    let member = root.join("crates/member");
    let kept = member.join("benches/deep/kept.rs");
    fs::create_dir_all(member.join("benches/deep")).unwrap();
    fs::create_dir(member.join("src")).unwrap();
    fs::write(&kept, "fn kept() {}").unwrap();
    fs::write(member.join("benches/notes.txt"), "no source").unwrap();
    fs::write(member.join("src/lib.rs"), "fn unread() {}").unwrap();
    fs::write(root.join("crates/NOTES"), "no member").unwrap();
    assert_eq!(
        benches(&root),
        [(
            "crates/member/benches/deep/kept.rs".to_owned(),
            "fn kept() {}".to_owned()
        )]
    );
    let refusal = || {
        let panic = std::panic::catch_unwind(|| benches(&root)).unwrap_err();
        panic.downcast_ref::<String>().unwrap().clone()
    };
    let linked = member.join("benches/linked.rs");
    symlink(&kept, &linked).unwrap();
    assert!(refusal().ends_with("crates/member/benches/linked.rs: a symbolic link"));
    fs::remove_file(linked).unwrap();
    let binary = member.join("benches/binary.rs");
    fs::write(&binary, [0xff, 0xfe]).unwrap();
    assert!(refusal().contains("valid UTF-8"));
    fs::remove_file(binary).unwrap();
    // Two names can share the key that a lossy reading gives this one.
    let lossy = std::ffi::OsStr::from_bytes(b"lossy\xff.rs");
    let unnamed = member.join("benches").join(lossy);
    fs::write(&unnamed, "fn lossy() {}").unwrap();
    assert!(
        refusal().ends_with("crates/member/benches/lossy\u{fffd}.rs: a name that is no UTF-8 text, or that holds the replacement character")
    );
    fs::remove_file(unnamed).unwrap();
    let held = member.join("held");
    fs::rename(member.join("benches"), &held).unwrap();
    fs::remove_dir_all(member.join("src")).unwrap();
    for name in ["benches", "src"] {
        let link = member.join(name);
        symlink(&held, &link).unwrap();
        assert!(refusal().ends_with(&format!("crates/member/{name}: a symbolic link")));
        fs::remove_file(link).unwrap();
    }
    symlink(&member, root.join("crates/alias")).unwrap();
    assert!(refusal().ends_with("crates/alias: a symbolic link"));
    fs::remove_dir_all(&root).unwrap();
    // A key met twice ends the merge of the two readers' files: a merge that
    // kept the later file would hand the walk one text for two files.
    let twice = || {
        let one = ("crates/member/benches/kept.rs".to_owned(), String::new());
        merged(Files::from([one.clone()]), vec![one])
    };
    let shared = std::panic::catch_unwind(twice).unwrap_err();
    assert_eq!(
        shared.downcast_ref::<String>().unwrap(),
        "crates/member/benches/kept.rs: two files of the walk share the key"
    );
}

/// The dependency rule's reader keeps the kind of each table form, so the
/// rule can keep normal and build dependencies and drop dev-dependencies.
#[test]
fn manifest_dependencies_name_the_kind_of_each_table() {
    let manifest = r#"
[package]
name = "not-a-dependency"

[dependencies]
plain = "1"
# commented = "1"

[target.'cfg(all(target_os = "linux", target_pointer_width = "64"))'.dependencies]
linux-only = "1"

[dev-dependencies]
dev-only = "1"

[build_dependencies]
underscored = "1"

[target.'cfg(unix)'.build-dependencies.table-form]
version = "1"

[[bin]]
path = "src/main.rs"
"#;
    let found = manifest_dependencies(manifest);
    let kinds: Vec<(&str, &str)> = found
        .iter()
        .map(|(kind, key)| (kind.as_str(), key.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("dependencies", "plain"),
            ("dependencies", "linux-only"),
            ("dev-dependencies", "dev-only"),
            ("build-dependencies", "underscored"),
            ("build-dependencies", "table-form"),
        ]
    );
}

#[test]
fn two_members_that_hold_one_package_name_fail_the_census_by_both_manifests() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = workspace();
    let own = files["crates/kestrike/Cargo.toml"].clone();
    let twin = planted(files, &[("crates/twin/Cargo.toml", own.as_str())]);
    let finding = "crates/twin/Cargo.toml: the package name kestrike, which \
                   crates/kestrike/Cargo.toml holds too";
    assert_eq!(members(&twin), Err(finding.to_owned()));
    assert_eq!(dependency_findings(&twin, DEPENDENCIES), [finding]);
    assert_eq!(form_findings(&twin, OPTIONAL), [finding]);
}

#[test]
fn a_comment_behind_a_value_fails_the_form_rule_by_its_line() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike/Cargo.toml";
    const SERDE: &str = "serde = { version = \"1.0\", features = [\"derive\"], optional = true }\n";
    let files = workspace();
    let finding = |line: &str| {
        format!(
            "{MANIFEST}: the line `{line}` holds a `#` behind its value, outside a quoted text, \
             and the form rule reads no comment there"
        )
    };
    let rows = [
        (SERDE, "serde = \"1\" # optional = true"),
        (
            "\n[features]\n",
            "\n[features]\nplanted = [] # \"dep:serde\"",
        ),
    ];
    for (from, to) in rows {
        let plant = edited(files.clone(), MANIFEST, |text| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replacen(from, &format!("{to}\n"), 1)
        });
        assert_eq!(
            form_findings(&plant, OPTIONAL),
            [finding(to.lines().last().expect("the plant holds a line"))],
            "{to}"
        );
    }
    let quoted = edited(files, MANIFEST, |text| {
        text.replacen(SERDE, &format!("{SERDE}subtle-twin = \"1 # one\"\n"), 1)
    });
    assert_eq!(form_findings(&quoted, OPTIONAL), [""; 0]);
}

#[test]
fn a_root_package_table_fails_the_census_in_each_spelling_of_its_header() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = workspace();
    let finding = "Cargo.toml: a [package] table, whose targets the guard does not read";
    for header in [
        "[package]",
        "[package] # the root's own",
        "[ package ]",
        "[\"package\"]",
        "['package']",
        "[project]",
        "[package.metadata]",
    ] {
        let plant = edited(files.clone(), "Cargo.toml", |text| {
            format!("{text}\n{header}\nname = \"root\"\n")
        });
        assert_eq!(members(&plant), Err(finding.to_owned()), "{header}");
    }
    for header in [
        "# [package]",
        "[workspace.package] # [package]",
        "[packages]",
    ] {
        let plant = edited(files.clone(), "Cargo.toml", |text| {
            format!("{text}\n{header}\n")
        });
        assert!(members(&plant).is_ok(), "{header}");
    }
}

#[test]
fn a_line_the_readers_take_otherwise_than_cargo_fails_both_rules_by_the_line() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike/Cargo.toml";
    const MEASURE: &str = "measure = [\"dep:serde\", \"dep:serde_json\"]\n";
    const SERDE: &str = "serde = { version = \"1.0\", features = [\"derive\"], optional = true }\n";
    const SUBTLE: &str = "subtle = \"2.6.1\"\n";
    const HEADER: &str = "its header is not bare names joined by dots";
    const TARGET: &str =
        "a `target` header of fewer than three names, or with a `]` in its quoted name";
    const QUOTED: &str = "a single-quoted text or a quoted name";
    let files = workspace();
    let plant = |from: &str, to: &str| {
        edited(files.clone(), MANIFEST, |text| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replacen(from, to, 1)
        })
    };
    let behind = |lines: &str| format!("{MEASURE}\n{lines}");
    let unread = [
        (
            MEASURE,
            behind("default = ['dep:serde']\n"),
            "default = ['dep:serde']",
            QUOTED,
        ),
        (
            MEASURE,
            behind("[target.'cfg(unix)'.\"dependencies\"]\nureq = \"3\"\nserde = \"1\"\n"),
            "[target.'cfg(unix)'.\"dependencies\"]",
            HEADER,
        ),
        (
            MEASURE,
            behind("[build-dependencies ]\ncc = \"1\"\n"),
            "[build-dependencies ]",
            HEADER,
        ),
        (
            MEASURE,
            behind("[target.'cfg(unix)']\ndependencies = { ureq = \"3\" }\n"),
            "[target.'cfg(unix)']",
            TARGET,
        ),
        (
            MEASURE,
            behind("[target.'cfg(not(feature = \"]\"))'.dependencies]\nureq = \"3\"\n"),
            "[target.'cfg(not(feature = \"]\"))'.dependencies]",
            TARGET,
        ),
        (
            SUBTLE,
            "subtle = { version = \"2.6.1\", \"optional\" = true }\n".to_owned(),
            "subtle = { version = \"2.6.1\", \"optional\" = true }",
            QUOTED,
        ),
    ];
    let required = [
        "serde = { version = \"1.0\", features = [\"derive\"], note = \"optional = true\" }\n",
        "serde = { version = \"1.0\", features = [\"derive\"], not-optional = true }\n",
    ];
    let mut found = Vec::new();
    let mut expected = Vec::new();
    for (from, to, line, reason) in unread {
        let plant = plant(from, &to);
        found.push(dependency_findings(&plant, DEPENDENCIES));
        found.push(form_findings(&plant, OPTIONAL));
        let finding = format!("{MANIFEST}: the guard does not read the line `{line}`: {reason}");
        expected.extend([vec![finding.clone()], vec![finding]]);
    }
    for to in required {
        found.push(form_findings(&plant(SERDE, to), OPTIONAL));
        expected.push(vec![format!(
            "{MANIFEST} declares serde without `optional = true`, which OPTIONAL pins behind the feature measure"
        )]);
    }
    assert_eq!(found, expected);
}
#[test]
fn a_package_the_census_does_not_read_fails_it_by_the_line_that_declares_it() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = workspace();
    let keyed = edited(files.clone(), "Cargo.toml", |text| {
        format!("project = {{ name = \"root\", version = \"0.1.0\", edition = \"2021\" }}\n{text}")
    });
    let pathed = edited(files, "crates/kestrike-tools/Cargo.toml", |text| {
        const LIBC: &str = "libc = \"0.2.190\"\n";
        assert_eq!(text.matches(LIBC).count(), 1);
        text.replacen(
            LIBC,
            &format!("{LIBC}x = {{ path = \"../../extra/x\" }}\n"),
            1,
        )
    });
    let found = [members(&keyed).err(), members(&pathed).err()];
    let expected = [
        "Cargo.toml: the guard does not read the line \
         `project = { name = \"root\", version = \"0.1.0\", edition = \"2021\" }`: \
         a key ahead of the first header",
        "crates/kestrike-tools/Cargo.toml: the guard does not read the line \
         `x = { path = \"../../extra/x\" }`: a dependency `path` other than `../NAME`",
    ];
    assert_eq!(found, expected.map(|finding| Some(finding.to_owned())));
}
#[test]
fn the_root_manifest_s_dependency_paths_are_held_to_the_members_the_census_reads() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const ROOTED: &str = "a dependency `path` other than `crates/NAME`, the form of a path in the \
                          root manifest";
    const KEYED: &str = "a `dependencies` key under `[workspace]`, where the guard reads the \
                         header `[workspace.dependencies]` alone";
    let files = workspace();
    let shared = |line: &str| {
        edited(files.clone(), "Cargo.toml", |text| {
            format!("{text}\n[workspace.dependencies]\n{line}\n")
        })
    };
    let keyed = |line: &str| {
        edited(files.clone(), "Cargo.toml", |text| {
            assert_eq!(text.matches("[workspace]\n").count(), 1);
            text.replacen("[workspace]\n", &format!("[workspace]\n{line}\n"), 1)
        })
    };
    let census = members(&files).expect("the census reads the workspace");
    let refused = |line: &str, reason: &str| {
        Err(format!(
            "Cargo.toml: the guard does not read the line `{line}`: {reason}"
        ))
    };
    let rows = [
        (
            shared("kept-threads = { path = \"crates/kept-threads\" }"),
            Ok(census),
        ),
        (
            shared("x = { path = \"extra/x\" }"),
            refused("x = { path = \"extra/x\" }", ROOTED),
        ),
        (
            shared("x = { path = \"../x\" }"),
            refused("x = { path = \"../x\" }", ROOTED),
        ),
        (
            keyed("dependencies.x = { path = \"extra/x\" }"),
            refused("dependencies.x = { path = \"extra/x\" }", KEYED),
        ),
        (
            keyed("dependencies = { x = { path = \"extra/x\" } }"),
            refused("dependencies = { x = { path = \"extra/x\" } }", KEYED),
        ),
    ];
    let (found, expected): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|(plant, expected)| (members(&plant), expected))
        .unzip();
    assert_eq!(found, expected);
}
