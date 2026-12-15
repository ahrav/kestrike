use std::fs;

use super::*;
use crate::phase::tests::fresh;

const ROW: &str = r#"{"id": "sample-geometry", "judge": "verification/judges/workspace-judge sample-geometry --package kestrike", "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b", "expect": "c"}}"#;

fn written(text: &str) -> (crate::scratch::Scratch, std::path::PathBuf) {
    let scratch = fresh();
    let path = scratch.path().join("ledger.json");
    fs::write(&path, text).expect("a ledger");
    (scratch, path)
}

fn ledger(rows: &[&str]) -> String {
    format!(
        r#"{{"schema": 1, "system": "kestrike", "rows": [{}], "excluded": []}}"#,
        rows.join(", ")
    )
}

fn refused(text: &str, id: &str, reason: &str) {
    let (_scratch, path) = written(text);
    let detail = row(&path, id).expect_err("a refused ledger").detail;
    assert!(detail.contains(reason), "{detail}");
}

#[test]
fn a_row_is_read_by_its_id_with_its_judge_words_and_mutant() {
    let other = ROW.replace("sample-geometry", "other-row");
    let (_scratch, path) = written(&ledger(&[ROW, &other]));
    let found = row(&path, "sample-geometry").expect("the row");
    assert_eq!(
        found.judge[1..],
        ["sample-geometry", "--package", "kestrike"]
    );
    let mutant = found.mutant.expect("the mutant");
    assert_eq!(
        (
            mutant.path.as_str(),
            mutant.old.as_str(),
            mutant.new.as_str()
        ),
        ("crates/kestrike/src/lib.rs", "a", "b")
    );
}

#[test]
fn a_missing_repeated_or_unnamed_row_is_refused() {
    refused(&ledger(&[ROW]), "no-such-row", "no row no-such-row");
    refused(
        &ledger(&[ROW, ROW]),
        "sample-geometry",
        "2 rows sample-geometry",
    );
    refused(
        &ledger(&[ROW, r#"{"id": 7}"#]),
        "sample-geometry",
        "no string id",
    );
    refused(
        &ledger(&[r#"{"id": "sample-geometry"}"#]),
        "sample-geometry",
        "no string judge",
    );
    let bare = ROW.replace(r#""old": "a", "#, "");
    refused(&ledger(&[&bare]), "sample-geometry", "has no string old");
}

#[test]
fn json_with_a_repeated_key_or_trailing_text_is_refused() {
    let repeated = ledger(&[ROW]).replacen('{', &format!(r#"{{"rows": [{ROW}], "#), 1);
    refused(&repeated, "sample-geometry", "the key rows occurs twice");
    let nested = ledger(&[&ROW.replacen('{', r#"{"id": "sample-geometry", "#, 1)]);
    refused(&nested, "sample-geometry", "the key id occurs twice");
    refused(
        &format!("{}{{}}", ledger(&[ROW])),
        "sample-geometry",
        "trailing characters",
    );
    refused(&ledger(&[ROW])[..40], "sample-geometry", "EOF");
}

#[test]
fn the_tools_list_pins_each_wanted_tool_once() {
    let scratch = fresh();
    let path = scratch.path().join("project.yaml");
    let pinned = "system: kestrike\ntools:\n  - cargo 1.99.0 # the stable pin\n  -  rustc\t1.99.0\n  - loom 0.7.2\t# a tab before the comment\n  - tla2tools 2.0 2026-10-06\n  - hashed 1.0#a # a hash inside the version\n  - attached 2.0 2026-10-06#x\n  - suffixed 2.0 2026-10-06#local # a suffix beside a trailing comment\nfrozen_paths:\n  - verification/judges/\n";
    fs::write(&path, pinned).expect("a project");
    let wanted = [
        "attached",
        "cargo",
        "hashed",
        "loom",
        "rustc",
        "suffixed",
        "tla2tools",
    ];
    let found = pins(&path, &wanted).expect("the pins");
    let wanted: Vec<(&str, &str)> = found
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        wanted,
        [
            ("attached", "2.0 2026-10-06#x"),
            ("cargo", "1.99.0"),
            ("hashed", "1.0#a"),
            ("loom", "0.7.2"),
            ("rustc", "1.99.0"),
            ("suffixed", "2.0 2026-10-06#local"),
            ("tla2tools", "2.0 2026-10-06")
        ]
    );
    assert_ne!(found["suffixed"], found["tla2tools"]);
    let spaced = "a tools item's version holds other space than one between its words";
    let cases = [
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n  - cargo 1.99.0\n",
            "a repeated tools item",
        ),
        ("tools:\n  - cargo 1.99.0\n", "pins no version of rustc"),
        (
            "tools:\n  - cargo\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - cargo 1.99.0  extra\n  - rustc 1.99.0\n",
            spaced,
        ),
        (
            "tools:\n  - cargo 1.99.0\textra\n  - rustc 1.99.0\n",
            spaced,
        ),
        (
            "tools:\n  -\u{a0}cargo 1.99.0\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - cargo 1.99.0\u{a0}#x\n  - rustc 1.99.0\n",
            spaced,
        ),
        ("tools:#x\n  - cargo 1.99.0\n", "holds 0 tools lists"),
        (
            "tools:\n  - cargo 1.99.0 # a\n  - rustc 2.0  2026\n",
            spaced,
        ),
        (
            "tools:\n  -\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  + cargo 1.99.0\n  - rustc 1.99.0\n",
            "a malformed tools item",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools:\n  - loom 0.7.2\n",
            "holds 2 tools lists",
        ),
        ("system: kestrike\n", "holds 0 tools lists"),
        (
            "tools:\n  - cargo 1.99.0 # c\r  - cargo 1.98.0\n  - rustc 1.99.0\n",
            "holds a carriage return outside a CRLF line end",
        ),
    ];
    for (project, reason) in cases {
        fs::write(&path, project).expect("a project");
        let detail = pins(&path, &["cargo", "rustc"])
            .expect_err("a refused project")
            .detail;
        assert!(detail.contains(reason), "{project:?}: {detail}");
    }
}

#[test]
fn a_read_refuses_what_is_no_regular_file() {
    let scratch = fresh();
    let fifo = scratch.path().join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).expect("a path");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let detail = read(&fifo).expect_err("a FIFO is refused").detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
    assert!(read(scratch.path()).is_err());
}
