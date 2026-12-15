//! The driver's own files name paths under `std`, `core`, `self` and `super` alone, and under
//! `super` the driver's own files alone. They hold no module, no clock of the standard library and
//! no read of the environment, so a program outside this crate compiles them by `#[path]` beside
//! each other and they read time through the client interface alone.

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
/// macro of its own, a file a macro loads, the environment, the standard library's clocks, and the
/// two hashed collections, which the product crate's lint refuses in the code it compiles.
#[rustfmt::skip]
const REFUSED: [&str; 14] = [
    "crate", "extern", "mod", "macro_rules", "include", "include_str", "include_bytes", "env",
    "option_env", "Instant", "SystemTime", "UNIX_EPOCH", "HashMap", "HashSet",
];

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/tools/measure_drive")
}

/// Refuses a text that names a path outside `std`, `core`, `self` and `super`. A `use` opens with
/// one of the four, `super` is followed by a driver's file, and every other path opens with one of
/// the four, a primitive type, a name the text's `use` declarations hold, or a name that begins
/// with an upper-case letter: a type, a trait or a variant, which reaches the text through its
/// `use` declarations, its own items or the prelude. A path that opens with `::` is refused.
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
    let before = |at: usize| at.checked_sub(1).map_or("", word);
    let stems: Vec<&str> = DRIVER.map(|name| name.trim_end_matches(".rs")).to_vec();
    let mut imported = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let ends = |next: &usize| word(*next) == ";" && entries[*next].group() == entry.group();
        if ident(at) && word(at) == "use" {
            let end = (at..entries.len()).find(ends).unwrap_or(entries.len());
            imported.extend((at + 1..end).filter(|next| ident(*next)).map(word));
        }
    }
    for (at, entry) in entries.iter().enumerate() {
        let refused = |what: &str| Err(format!("line {}: {what}", entry.line()));
        let name = word(at);
        if !ident(at) {
            let rooted = at > 0 && ident(at - 1) && !KEYWORDS.contains(&before(at));
            if name == "::" && !rooted {
                return refused("a path that opens with ::");
            }
            continue;
        }
        if REFUSED.contains(&name) {
            return refused(&format!("names {name}"));
        }
        if name == "use" && !ROOTS.contains(&word(at + 1)) {
            return refused("a use that opens outside std, core, self and super");
        }
        if name == "super" && word(at + 1) == "::" && !stems.contains(&word(at + 2)) {
            return refused("a path under super outside the driver's own files");
        }
        let opens = word(at + 1) == "::" && !matches!(before(at), "::" | ".");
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
    ] {
        assert!(rust_tokens::read(planted).is_ok(), "{planted} lexes");
        assert!(scan(planted).is_err(), "{planted}");
    }
    for taken in [
        "use std::collections::{BTreeMap, BTreeSet};\nfn f() -> BTreeMap<u64, u64> { BTreeMap::new() }",
        "use core::fmt;\nfn f(f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) }",
        "use std::io::{self, Write};\nfn f() -> io::Result<()> { io::stdout().flush() }",
        "use super::client::{Client, Decided};\nuse super::tape::Request;",
        "pub(super) fn f(x: u64) -> usize { usize::try_from(x).unwrap_or(usize::MAX) }",
        "fn f(words: &[&str]) -> Option<Vec<u64>> { words.iter().map(|word| word.parse().ok()).collect::<Option<Vec<u64>>>() }",
        "enum Phase { Load }\nfn f() -> Phase { Phase::Load }",
        "/// Names crate::json and std::env in a comment.\nconst TEXT: &str = \"libc::getpid and super::NAME\";",
    ] {
        assert_eq!(scan(taken), Ok(()), "{taken}");
    }
}
