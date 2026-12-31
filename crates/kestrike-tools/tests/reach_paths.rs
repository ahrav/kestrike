//! The typed-outcome guard reads the `kestrike` crate's source root through the reach tool's
//! `source::parse`. It fails on each path in `Source::ambiguous` and on each variant whose row in
//! `verification/reach/` holds other sites than `Source::rows` gives.
//!
//! The guard and the reach tool share one parser: the tool's `cfg.rs` and `source.rs` compile here
//! as submodules.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Value};

#[path = "../../../verification/reach/tool/src/cfg.rs"]
mod cfg;
#[allow(
    dead_code,
    reason = "the guard reads the ambiguous paths and the rows of what `parse` returns"
)]
#[path = "../../../verification/reach/tool/src/source.rs"]
mod source;

fn parsed(read: &source::Read) -> source::Source {
    source::parse(read).unwrap_or_else(|error| panic!("parse: {error}"))
}

/// `refused` returns each ambiguous path as `file:line: path`.
fn refused(read: &source::Read) -> Vec<String> {
    parsed(read).ambiguous
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kestrike() -> source::Source {
    let root = checkout().join("crates/kestrike/src");
    parsed(&|rel: &str| match std::fs::read_to_string(root.join(rel)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{rel}: {error}")),
    })
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(members) => members.get(key),
        _ => None,
    }
    .unwrap_or_else(|| panic!("no member {key}"))
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("a register is UTF-8").to_owned(),
        other => panic!("no text: {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("no array: {other:?}"),
    }
}

fn held(register: &str) -> BTreeMap<String, Vec<source::Triple>> {
    let register = json::parse_unique(register).unwrap_or_else(|error| panic!("{error}"));
    let mut held = BTreeMap::new();
    for row in items(member(&register, "rows")) {
        let name = ["enum", "variant"].map(|key| text(member(row, key)));
        let sites = items(member(row, "sites")).iter();
        let sites = sites.map(|site| match items(site) {
            [file, function, form] => (text(file), text(function), text(form)),
            other => panic!("no site: {other:?}"),
        });
        let twice = held.insert(name.join("::"), sites.collect()).is_some();
        assert!(!twice, "a second row of {}", name.join("::"));
    }
    held
}

fn stale(source: &source::Source, family: &str, register: &str) -> Vec<String> {
    let mut held = held(register);
    let mut found = Vec::new();
    for (path, variant, sites) in source.rows(family) {
        let name = format!("{path}::{variant}");
        match held.remove(&name) {
            None => found.push(format!("{name}: no row\n")),
            Some(row) => {
                let lines = source::moved(&row, &source::triples(&sites));
                found.extend(lines.map(|lines| format!("{name}\n{lines}")));
            }
        }
    }
    let left = held.into_keys();
    found.extend(left.map(|name| format!("{name}: a row of no variant\n")));
    found
}

const WORDS: &str = "\
use super::Refusal;

fn unstarted(cause: &Refusal) -> bool {
    *cause == Refusal::Busy
}
";

/// Both `net::driver::operation::Refusal` and `net::namespace::Refusal` define `Busy`.
/// `native::words` imports the former through its parent's re-export.
const TREE: [(&str, &str); 7] = [
    ("mod.rs", "pub mod native;\npub mod net;\n"),
    ("net/mod.rs", "pub mod driver;\npub mod namespace;\n"),
    (
        "net/driver/mod.rs",
        "mod operation;\npub use operation::Refusal;\n",
    ),
    (
        "net/driver/operation.rs",
        "pub enum Refusal {\n    Busy,\n}\n",
    ),
    ("net/namespace.rs", "pub enum Refusal {\n    Busy,\n}\n"),
    (
        "native/mod.rs",
        "mod words;\npub use crate::net::driver::Refusal;\n",
    ),
    ("native/words.rs", WORDS),
];

fn planted(words: &str) -> Vec<String> {
    refused(&|rel: &str| {
        let file = TREE.iter().find(|(name, _)| *name == rel);
        Ok(file.map(|&(name, text)| {
            if name == "native/words.rs" {
                words.to_owned()
            } else {
                text.to_owned()
            }
        }))
    })
}

#[test]
fn the_tool_s_reader_refuses_no_path_of_the_kestrike_crate() {
    let found = kestrike().ambiguous;
    assert!(
        found.is_empty(),
        "these paths name a variant of two or more enums; write each from the crate root, as \
         `crate::net::driver::Refusal::Busy`; see docs/agents/simulation.md:\n{}",
        found.join("\n")
    );
}

/// When both listed `Refusal` enums define `Busy`, the parser flags `Refusal::Busy` imported
/// through `super::Refusal`. Naming the enum's module in the path or in the `use` item resolves it.
#[test]
fn a_path_through_a_re_export_to_one_of_two_enums_of_a_name_fails() {
    assert_eq!(planted(WORDS), ["native/words.rs:4: Refusal::Busy"]);
    let qualified = WORDS.replace("== Refusal::Busy", "== crate::net::driver::Refusal::Busy");
    assert_ne!(qualified, WORDS);
    assert_eq!(planted(&qualified), Vec::<String>::new());
    let imported = WORDS.replace("use super::Refusal;", "use crate::net::driver::Refusal;");
    assert_ne!(imported, WORDS);
    assert_eq!(planted(&imported), Vec::<String>::new());
}

#[test]
fn each_register_holds_the_sites_that_the_tool_s_reader_finds_in_the_source() {
    let source = kestrike();
    let mut found = String::new();
    for family in source::FAMILIES {
        let path = checkout().join(format!("verification/reach/{family}.json"));
        let register = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        found.extend(stale(&source, family, &register));
    }
    assert!(
        found.is_empty(),
        "these rows differ from the source; run `sync` for each family, read the reason row of \
         each `unreached` row it moves and commit the registers; see \
         docs/agents/simulation.md:\n{found}"
    );
}

const DISK: &str = "\
pub enum DiskError {
    Full,
    Gone,
}

fn full() -> DiskError {
    DiskError::Full
}

fn gone(x: Option<u8>) -> Result<u8, DiskError> {
    x.ok_or(DiskError::Gone)
}
";

const FULL: &str = r#"{"enum":"storage::disk::DiskError","variant":"Full","sites":[["storage/disk.rs","full","path"]]}"#;

const GONE: &str = r#"{"enum":"storage::disk::DiskError","variant":"Gone","sites":[["storage/disk.rs","gone","eager"]]}"#;

fn stale_over(disk: &str, rows: &[&str]) -> Vec<String> {
    let source = parsed(&|rel: &str| {
        Ok(match rel {
            "mod.rs" => Some("pub mod storage;\n".to_owned()),
            "storage/mod.rs" => Some("pub mod disk;\n".to_owned()),
            "storage/disk.rs" => Some(disk.to_owned()),
            _ => None,
        })
    });
    let register = format!("{{\"rows\":[{}]}}", rows.join(","));
    stale(&source, "storage", &register)
}

#[test]
fn a_register_that_differs_from_the_source_in_one_row_is_reported_by_the_row_and_the_site() {
    let none = Vec::<String>::new();
    assert_eq!(stale_over(DISK, &[FULL, GONE]), none);

    let twice = DISK.replace(
        "    DiskError::Full\n",
        "    let _ = DiskError::Full;\n    DiskError::Full\n",
    );
    assert_eq!(
        stale_over(&twice, &[FULL, GONE]),
        ["storage::disk::DiskError::Full\n  + storage/disk.rs full path\n"]
    );

    let renamed = DISK.replace("fn full()", "fn filled()");
    assert_eq!(
        stale_over(&renamed, &[FULL, GONE]),
        [
            "storage::disk::DiskError::Full\n  - storage/disk.rs full path\n  + storage/disk.rs filled path\n"
        ]
    );

    let gone = DISK.replace("    DiskError::Full\n", "    loop {}\n");
    assert_eq!(
        stale_over(&gone, &[FULL, GONE]),
        ["storage::disk::DiskError::Full\n  - storage/disk.rs full path\n"]
    );

    assert_eq!(
        stale_over(DISK, &[FULL]),
        ["storage::disk::DiskError::Gone: no row\n"]
    );

    let torn = GONE.replace("Gone", "Torn");
    assert_eq!(
        stale_over(DISK, &[FULL, GONE, &torn]),
        ["storage::disk::DiskError::Torn: a row of no variant\n"]
    );

    let both = format!("{DISK}fn last() -> DiskError {{\n    DiskError::Full\n}}\n");
    let turned = FULL.replace(
        r#"[["storage/disk.rs","full","path"]]"#,
        r#"[["storage/disk.rs","last","path"],["storage/disk.rs","full","path"]]"#,
    );
    assert_eq!(
        stale_over(&both, &[&turned, GONE]),
        ["storage::disk::DiskError::Full\n  the same sites in another order\n"]
    );
}
