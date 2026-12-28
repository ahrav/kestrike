//! The driver's own files name paths under `std`, `core`, `self` and `super` alone, and under
//! `super` the driver's own files alone. They hold no module, no clock of the standard library and
//! no read of the environment, so a program outside this crate compiles them by `#[path]` beside
//! each other and they read time through the client interface alone. A plan, a tape and a fill
//! hold private fields alone, so the driver's loops run on a plan and a tape their readers made
//! and on a fill whose request and content the run paired. Each case file of the directory
//! stands on one `mod` line of the tests' root, so no case file is left out of the test target.

use std::fs;
use std::path::PathBuf;

use crate::rust_tokens::{self, Entry, Kind};

const DRIVER: [&str; 8] = [
    "client.rs",
    "closed.rs",
    "content.rs",
    "driver.rs",
    "plan.rs",
    "samples.rs",
    "steady.rs",
    "tape.rs",
];

/// The tool around the driver, which may name the tools crate.
const TOOL: [&str; 3] = ["command.rs", "mod.rs", "stand_in.rs"];

/// The tests' root, which the tool's root declares and which declares each case file.
const ROOT: &str = "cases_tests.rs";

const ROOTS: [&str; 4] = ["std", "core", "self", "super"];

/// The primitive types, whose names open a path as `u64::from` does.
#[rustfmt::skip]
const PRIMITIVES: [&str; 17] = [
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64",
];

/// The words that stand ahead of a path and are no segment of one.
#[rustfmt::skip]
const KEYWORDS: [&str; 22] = [
    "as", "break", "const", "continue", "dyn", "else", "for", "if", "impl", "in", "let", "loop",
    "match", "move", "mut", "pub", "ref", "return", "static", "use", "where", "while",
];

/// The names no driver's file holds: the crate's root, another crate, a module of its own, a
/// macro of its own, a file a macro loads, the environment, the standard library's clocks, the
/// two hashed collections, which the product crate's lint refuses in the code it compiles, and
/// `cfg`, under which a `use` binds its names in one build and not in another.
#[rustfmt::skip]
const REFUSED: [&str; 15] = [
    "crate", "extern", "mod", "macro_rules", "include", "include_str", "include_bytes", "env",
    "option_env", "Instant", "SystemTime", "UNIX_EPOCH", "HashMap", "HashSet", "cfg",
];

/// The modules of `std` and `core` whose names a `use` of a driver's file may bind as the root
/// of a path. A name of those crates' roots outside this list may be a macro, whose import binds
/// no module.
const MODULES: [&str; 3] = ["fmt", "io", "mem"];

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/tools/measure_drive")
}

/// Refuses a text that names a path outside `std`, `core`, `self` and `super`. A `use` stands at
/// the file's top level and opens with one of the four, `super` is followed by a driver's file,
/// and every other path opens with one of the four, a primitive type, a name a `use` of the text
/// binds to a module, or a name that begins with an upper-case letter: a type, a trait or a
/// variant, which reaches the text through its `use` declarations, its own items or the prelude.
/// A `use` binds a module in three forms: `self` in braces binds the module ahead of them, a
/// name directly under `std` or `core` binds itself where it is one of [`MODULES`], and a name
/// directly under `super` is a driver's file; behind `as` the name there stands in that
/// module's place. An import of a function, a constant or a macro binds no module, so a path
/// under its name opens at a crate of that name: the scan credits no such name. A `use` stands
/// at the top level, so a name it binds is bound in the whole text. A path that opens with `::`
/// is refused: a `::` continues a path only behind a name of its own group.
fn scan(text: &str) -> Result<(), String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refusal| format!("line {}: {:?}", refusal.line(), refusal.reason()))?;
    let entries = tokens.entries();
    let ident = |at: usize| matches!(entries.get(at).map(Entry::kind), Some(Kind::Ident { .. }));
    let word = |at: usize| match entries.get(at).map(Entry::kind) {
        Some(Kind::Ident { .. } | Kind::Punct) => {
            text[entries[at].range()].trim_start_matches("r#")
        }
        _ => "",
    };
    // The word directly ahead of entry `at`, where it stands in that entry's own group, and no
    // word where it does not: the table holds no entry for a closing bracket, so the entry ahead
    // of a group's first is the group and the one ahead of a group's follower is the group's last.
    let ahead = |at: usize| {
        let joined = |before: &usize| entries[*before].group() == entries[at].group();
        at.checked_sub(1).filter(joined).map_or("", word)
    };
    let stems: Vec<&str> = DRIVER.map(|name| name.trim_end_matches(".rs")).to_vec();
    let binds = |at: usize| {
        let name = word(at);
        if name == "as" || matches!(word(at + 1), "::" | "as") {
            return None;
        }
        // The segment the import names, which stands ahead of `as` where the import renames it,
        // and the name that segment stands under: the one ahead of its `::` or of its braces.
        let segment = if ahead(at) == "as" { at - 2 } else { at };
        let group = entries[segment].group();
        let under = match ahead(segment) {
            "::" => segment.checked_sub(2),
            _ => group.and_then(|open| open.checked_sub(2)),
        };
        // The name the segment stands under, where that name opens the path.
        let root = under.filter(|root| ahead(*root) != "::").map(word);
        let module = match (word(segment), root) {
            ("self", _) => group.is_some(),
            (module, Some("std" | "core")) => MODULES.contains(&module),
            (_, Some("super")) => true,
            _ => false,
        };
        let bound = if name == "self" {
            under.map(word)
        } else {
            Some(name)
        };
        bound.filter(|_| module)
    };
    let mut imported = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let ends = |next: &usize| word(*next) == ";" && entries[*next].group() == entry.group();
        if ident(at) && word(at) == "use" && entry.group().is_none() {
            let end = (at..entries.len()).find(ends).unwrap_or(entries.len());
            let names = (at + 1..end).filter(|next| ident(*next));
            imported.extend(names.filter_map(binds));
        }
    }
    for (at, entry) in entries.iter().enumerate() {
        let refused = |what: &str| Err(format!("line {}: {what}", entry.line()));
        let name = word(at);
        if !ident(at) {
            let named = at > 0 && ident(at - 1) && entries[at - 1].group() == entry.group();
            if name == "::" && !(named && !KEYWORDS.contains(&ahead(at))) {
                return refused("a path that opens with ::");
            }
            continue;
        }
        if REFUSED.contains(&name) {
            return refused(&format!("names {name}"));
        }
        if name == "use" && entry.group().is_some() {
            return refused("a use inside a block");
        }
        if name == "use" && !ROOTS.contains(&word(at + 1)) {
            return refused("a use that opens outside std, core, self and super");
        }
        if name == "super" && word(at + 1) == "::" && !stems.contains(&word(at + 2)) {
            return refused("a path under super outside the driver's own files");
        }
        let joined = entries.get(at + 1).map(Entry::group) == Some(entry.group());
        // A `.` or a `::` ahead of the name continues a path only where it stands in the name's
        // own group.
        let opens = joined && word(at + 1) == "::" && !matches!(ahead(at), "::" | ".");
        let lower = name.starts_with(|first: char| !first.is_ascii_uppercase());
        let held = ROOTS.contains(&name) || PRIMITIVES.contains(&name) || imported.contains(&name);
        if opens && lower && !held {
            return refused(&format!("a path under {name}"));
        }
    }
    Ok(())
}

#[test]
fn the_driver_s_own_files_name_paths_under_std_core_self_and_super_alone() {
    let mut names: Vec<String> = fs::read_dir(directory())
        .expect("the tool's directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .map(|name| name.into_string().expect("a UTF-8 name"))
        .filter(|name| !name.ends_with("_tests.rs"))
        .collect();
    names.sort();
    let mut sealed: Vec<&str> = DRIVER.into_iter().chain(TOOL).collect();
    sealed.sort_unstable();
    assert_eq!(
        names, sealed,
        "each file is a driver's file or a file of the tool"
    );
    for name in DRIVER {
        let text = fs::read_to_string(directory().join(name)).expect("the file reads");
        assert_eq!(scan(&text), Ok(()), "{name}");
        let planted = format!("use crate::measure::input;\n{text}");
        let refusal = "line 1: a use that opens outside std, core, self and super";
        assert_eq!(scan(&planted), Err(refusal.to_owned()), "{name}");
        let planted = format!("{text}\nfn planted() -> u32 {{ libc::getpid() as u32 }}\n");
        let refusal = scan(&planted).expect_err("a path under another crate");
        assert!(
            refusal.ends_with(": a path under libc"),
            "{name}: {refusal}"
        );
    }
}

/// A case file that the tests' root does not declare is compiled into no test target, and its
/// cases pass by not running. Each `*_tests.rs` file of the directory but the root stands on
/// one line `mod <name>;` of the root, the root declares no module beside them, and no
/// attribute of the root takes a declared file out of a build.
#[test]
fn each_case_file_of_the_directory_stands_on_one_mod_line_of_the_tests_root() {
    let mut files: Vec<String> = fs::read_dir(directory())
        .expect("the tool's directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .map(|name| name.into_string().expect("a UTF-8 name"))
        .filter(|name| name.ends_with("_tests.rs") && name != ROOT)
        .collect();
    files.sort();
    let root = fs::read_to_string(directory().join(ROOT)).expect("the root reads");
    let lines = root.lines();
    let declared = lines.filter_map(|line| line.strip_prefix("mod ")?.strip_suffix(';'));
    let mut declared: Vec<String> = declared.map(|name| format!("{name}.rs")).collect();
    declared.sort();
    assert_eq!(declared, files, "the root's mod lines and the case files");
    let gated = root.lines().find(|line| line.trim_start().starts_with('#'));
    assert_eq!(gated, None, "the root holds no attribute");
}

#[test]
fn a_plan_a_tape_and_a_fill_hold_private_fields_alone() {
    for (name, opening) in [
        ("plan.rs", "pub struct Plan {\n"),
        ("tape.rs", "pub struct Tape {\n"),
        ("driver.rs", "pub(super) struct Fill<'t> {\n"),
    ] {
        let text = fs::read_to_string(directory().join(name)).expect("the file reads");
        let (_, behind) = text.split_once(opening).expect("the type is declared");
        let (fields, _) = behind.split_once("\n}").expect("the declaration ends");
        assert!(fields.contains(": "), "{name} declares fields");
        let visible = |line: &&str| line.trim_start().starts_with("pub");
        assert_eq!(fields.lines().find(visible), None, "{name}");
    }
}

/// A request's two sizes are private to `tape.rs`, so the two sizes the driver adds are those the
/// tape's reader took from the plan.
#[test]
fn a_request_holds_its_two_sizes_in_private_fields() {
    let text = fs::read_to_string(directory().join("tape.rs")).expect("the file reads");
    let opening = "pub(super) struct Request {\n";
    let (_, behind) = text.split_once(opening).expect("the type is declared");
    let (fields, _) = behind.split_once("\n}").expect("the declaration ends");
    let size = |line: &&str| line.contains("metadata: ") || line.contains("body: ");
    let sizes: Vec<&str> = fields.lines().filter(size).collect();
    assert_eq!(sizes.len(), 2, "tape.rs declares the two sizes");
    let visible = |line: &&&str| line.trim_start().starts_with("pub");
    assert_eq!(sizes.iter().find(visible), None, "tape.rs");
}

#[test]
fn the_scan_refuses_each_way_out_of_the_four_roots_and_takes_the_forms_the_driver_uses() {
    for planted in [
        "use kestrike_tools::measure::tape;",
        "use ::std::io;",
        "use {std::io, kestrike_tools::json};",
        "fn f() -> usize { crate::tools::NAMES.len() }",
        "fn f() -> u32 { ::std::process::id() }",
        "fn f() -> bool { 1 > ::std::process::id() }",
        "fn f() { let _ = serde_json::Value::Null; }",
        "use super::command::run;",
        "use super::stand_in::StandIn;",
        "use super::NAME;",
        "use super::{client, command};",
        "fn f() -> &'static str { super::super::measure_tape::NAME }",
        "extern crate libc;",
        "#[cfg(test)]\nmod tests;",
        "#[path = \"../measure_tape.rs\"]\nmod other;",
        "fn f() { let _ = std::time::Instant::now(); }",
        "use std::time::SystemTime;",
        "fn f() { let _ = std::env::var(\"HOME\"); }",
        "const HOME: &str = env!(\"HOME\");",
        "const ROOT: &str = include_str!(\"mod.rs\");",
        "macro_rules! root { () => { $crate::json::parse } }",
        "use std::collections::HashMap;",
        "fn f() -> std::collections::HashSet<u64> { Default::default() }",
        "fn f(a: u32, b: bool) -> u32 { if b { return a } ::std::process::id() }",
        "fn f(a: i32) -> bool { match a { 0 => { true } ::libc::EINTR => { false } _ => { false } } }",
        "fn f() { #[allow(unused)] ::std::process::id(); }",
        "fn f() { use std::io as regex; }\nfn g() { let _ = regex::Regex::new(\"a\"); }",
        "#[cfg(any())]\nuse std::io as regex;\nfn g() { let _ = regex::Regex::new(\"a\"); }",
        "use std::io::Write;\nfn f() { let _ = io::stdout(); }",
        "use std::io as other;\nfn f() { let _ = io::stdout(); }",
    ] {
        assert!(rust_tokens::read(planted).is_ok(), "{planted} lexes");
        assert!(scan(planted).is_err(), "{planted}");
    }
    // Each name the scan refuses by itself, in a form no other rule refuses.
    for (planted, named) in [
        ("extern \"C\" { fn getpid() -> i32; }", "extern"),
        (
            "macro_rules! twice { ($x:expr) => { $x + $x } }",
            "macro_rules",
        ),
        ("include!(\"plan.rs\");", "include"),
        (
            "const BYTES: &[u8] = include_bytes!(\"plan.rs\");",
            "include_bytes",
        ),
        (
            "const HOME: Option<&str> = option_env!(\"HOME\");",
            "option_env",
        ),
        (
            "fn f() { let _ = std::time::UNIX_EPOCH.elapsed(); }",
            "UNIX_EPOCH",
        ),
        ("#[cfg(unix)]\nfn f() {}", "cfg"),
    ] {
        let refusal = format!("line 1: names {named}");
        assert_eq!(scan(planted), Err(refusal), "{planted}");
    }
    for (planted, refusal) in [
        (
            "fn f() { use std::io as regex; }",
            "line 1: a use inside a block",
        ),
        (
            "use std::io::Write;\nfn f() { let _ = io::stdout(); }",
            "line 2: a path under io",
        ),
        (
            "fn f(a: u32, b: bool) -> u32 { if b { return a } ::std::process::id() }",
            "line 1: a path that opens with ::",
        ),
        (
            "fn f(b: bool) -> u32 { if b { return u32::MAX } ::std::process::id() }",
            "line 1: a path that opens with ::",
        ),
        (
            "fn f(b: bool) -> usize { if b { drop(stringify!(.)) } regex::escape(\"a\").len() }",
            "line 1: a path under regex",
        ),
        (
            "fn f() -> u32 { if true { drop(stringify!(std::)) } libc::getpid() as u32 }",
            "line 1: a path under libc",
        ),
        // A `use` inside a block binds no name: the path of line 1 is refused, ahead of the
        // nested `use` of line 2.
        (
            "fn f() { io::empty(); }\nfn g() { use std::io; }",
            "line 1: a path under io",
        ),
        // An import that binds no module credits no root: a function of `std`, a function of a
        // driver's file and a macro of `std`, each under the name of a crate the tools crate
        // holds, leave the path of line 2 open at that crate.
        (
            "use std::mem::swap as regex;\nfn f() -> String { regex::escape(\"a\") }",
            "line 2: a path under regex",
        ),
        (
            "use super::plan::digest_formed as libc;\nfn f() -> u32 { libc::getpid() as u32 }",
            "line 2: a path under libc",
        ),
        (
            "use std::println as regex;\nfn f() -> String { regex::escape(\"a\") }",
            "line 2: a path under regex",
        ),
        // And a function in braces, which stands under no root.
        (
            "use std::mem::{swap as regex};\nfn f() -> String { regex::escape(\"a\") }",
            "line 2: a path under regex",
        ),
    ] {
        assert_eq!(scan(planted), Err(refusal.to_owned()), "{planted}");
    }
    for taken in [
        "use std::collections::{BTreeMap, BTreeSet};\nfn f() -> BTreeMap<u64, u64> { BTreeMap::new() }",
        "use core::fmt;\nfn f(f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) }",
        "use std::io::{self, Write};\nfn f() -> io::Result<()> { io::stdout().flush() }",
        "use std::io as other;\nfn f() -> other::Result<()> { other::stdout().flush() }",
        "use super::client::{Client, Decided};\nuse super::tape::Request;",
        "pub(super) fn f(x: u64) -> usize { usize::try_from(x).unwrap_or(usize::MAX) }",
        "fn f(words: &[&str]) -> Option<Vec<u64>> { words.iter().map(|word| word.parse().ok()).collect::<Option<Vec<u64>>>() }",
        "enum Phase { Load }\nfn f() -> Phase { Phase::Load }",
        "/// Names crate::json and std::env in a comment.\nconst TEXT: &str = \"libc::getpid and super::NAME\";",
    ] {
        assert_eq!(scan(taken), Ok(()), "{taken}");
    }
}
