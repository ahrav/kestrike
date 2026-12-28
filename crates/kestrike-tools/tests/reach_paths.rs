//! The typed-outcome guard uses the reach tool's `source::parse` to read the `kestrike` crate's
//! source root and fails on each path it returns in `Source::ambiguous` and on each site that a
//! register row names and `Source::sites` lacks.
//!
//! The guard and the reach tool use the same parser to identify ambiguous paths: the tool's
//! `cfg.rs` and `source.rs` compile here as submodules.

use std::collections::BTreeSet;
use std::path::Path;

use kestrike_tools::json::{self, Value};

#[path = "../../../verification/reach/tool/src/cfg.rs"]
mod cfg;
#[allow(
    dead_code,
    reason = "the guards read the sites and the ambiguous paths alone of what `parse` returns"
)]
#[path = "../../../verification/reach/tool/src/source.rs"]
mod source;

/// `refused` returns each ambiguous path as `file:line: path`.
fn refused(read: &source::Read) -> Vec<String> {
    match source::parse(read) {
        Ok(parsed) => parsed.ambiguous,
        Err(error) => panic!("parse: {error}"),
    }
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

fn tree(words: &str) -> impl Fn(&str) -> Result<Option<String>, String> {
    move |rel: &str| {
        let file = TREE.iter().find(|(name, _)| *name == rel);
        Ok(file.map(|&(name, text)| {
            if name == "native/words.rs" {
                words.to_owned()
            } else {
                text.to_owned()
            }
        }))
    }
}

fn planted(words: &str) -> Vec<String> {
    refused(&tree(words))
}

fn crate_file(rel: &str) -> Result<Option<String>, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src");
    match std::fs::read_to_string(root.join(rel)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{rel}: {error}")),
    }
}

#[test]
fn the_tool_s_reader_refuses_no_path_of_the_kestrike_crate() {
    let found = refused(&crate_file);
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

fn text(value: Option<&Value>) -> &str {
    match value {
        Some(Value::String(text)) => text.to_str().expect("the register holds no surrogate"),
        other => panic!("{other:?} is no text of a register"),
    }
}

fn items(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("{other:?} is no list of a register"),
    }
}

fn absent(parsed: &source::Source, family: &str, register: &str) -> Vec<String> {
    let Ok(Value::Object(register)) = json::parse_unique(register) else {
        panic!("the register of {family} is no JSON object with unique members");
    };
    let listed = parsed.listed(family);
    let mut found = Vec::new();
    for row in items(register.get("rows")) {
        let Value::Object(row) = row else {
            panic!("{row:?} is no row of a register");
        };
        let (path, variant) = (text(row.get("enum")), text(row.get("variant")));
        let owner = listed.iter().find(|&&at| parsed.enums[at].path == path);
        let read: BTreeSet<[&str; 3]> = owner
            .into_iter()
            .flat_map(|&at| parsed.sites_of(at, variant))
            .map(|site| [&*site.file, &*site.function, site.form.name()])
            .collect();
        for site in items(row.get("sites")) {
            let site = items(Some(site));
            let site = [0, 1, 2].map(|at| text(site.get(at)));
            if !read.contains(&site) {
                found.push(format!("{path}::{variant} names {}", site.join(" ")));
            }
        }
    }
    found
}

#[test]
fn each_site_a_reach_register_names_stands_in_the_source() {
    let parsed = source::parse(&crate_file).unwrap_or_else(|error| panic!("parse: {error}"));
    let registers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/reach");
    let mut failed = String::new();
    for family in source::FAMILIES {
        let path = registers.join(format!("{family}.json"));
        let register = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let found = absent(&parsed, family, &register);
        if !found.is_empty() {
            failed.push_str(&format!(
                "verification/reach/{family}.json names sites that the source lacks; run `cargo run \
                 --locked --release --manifest-path verification/reach/tool/Cargo.toml -- sync {family}` \
                 and commit the register:\n{}\n",
                found.join("\n")
            ));
        }
    }
    assert!(failed.is_empty(), "{failed}");
}

#[test]
fn a_row_that_names_a_site_the_source_lacks_is_reported_and_one_that_lacks_a_site_is_not() {
    let words = WORDS.replace("== Refusal::Busy", "== crate::net::driver::Refusal::Busy");
    let parsed = source::parse(&tree(&words)).unwrap_or_else(|error| panic!("parse: {error}"));
    let named = |path: &str, sites: &str| {
        let row = format!(r#"{{"enum":"{path}","variant":"Busy","sites":[{sites}]}}"#);
        absent(&parsed, "net", &format!(r#"{{"rows":[{row}]}}"#))
    };
    let busy = "net::driver::operation::Refusal";
    let stands = r#"["native/words.rs","unstarted","compare"]"#;
    assert_eq!(named(busy, stands), Vec::<String>::new());
    assert_eq!(named(busy, ""), Vec::<String>::new());
    for (path, site) in [
        (busy, r#"["native/words.rs","started","compare"]"#),
        (busy, r#"["native/words.rs","unstarted","path"]"#),
        (busy, r#"["native/mod.rs","unstarted","compare"]"#),
        ("net::namespace::Refusal", stands),
    ] {
        let shown = site.replace("\",\"", " ").replace(['[', ']', '"'], "");
        let both = format!("{stands},{site}");
        let sites = if path == busy { &both } else { site };
        assert_eq!(
            named(path, sites),
            [format!("{path}::Busy names {shown}")],
            "{site}"
        );
    }
}
