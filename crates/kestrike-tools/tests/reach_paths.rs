//! The typed-outcome guard uses the reach tool's `source::parse` to read the `kestrike` crate's
//! source root and fails on each path it returns in `Source::ambiguous`.
//!
//! The guard and the reach tool use the same parser to identify ambiguous paths: the tool's
//! `cfg.rs` and `source.rs` compile here as submodules.

use std::path::Path;

#[path = "../../../verification/reach/tool/src/cfg.rs"]
mod cfg;
#[allow(
    dead_code,
    reason = "the guard reads `Source::ambiguous` alone of what `parse` returns"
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src");
    let found = refused(&|rel: &str| match std::fs::read_to_string(root.join(rel)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{rel}: {error}")),
    });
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
