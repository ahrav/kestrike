use std::fs;

use super::*;
use crate::phase::tests::fresh;

const ROW: &str = r#"{"id": "sample-geometry", "judge": "verification/judges/workspace-judge sample-geometry --package kestrike", "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b", "expect": "c"}}"#;

fn canonical(scratch: &crate::phase::tests::Scratch) -> std::path::PathBuf {
    scratch.path().canonicalize().expect("a scratch directory")
}

fn written(text: &str) -> (crate::phase::tests::Scratch, std::path::PathBuf) {
    let scratch = fresh();
    let path = canonical(&scratch).join("ledger.json");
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
    let path = canonical(&scratch).join("project.yaml");
    let pinned = "system: kestrike\ntools:\n  - cargo 1.99.0 # the stable pin\n  - rustc 1.99.0\n  - loom 0.7.2\nfrozen_paths:\n  - verification/judges/\n";
    fs::write(&path, pinned).expect("a project");
    let found = pins(&path, &["cargo", "rustc"]).expect("the pins");
    let wanted: Vec<(&str, &str)> = found
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(wanted, [("cargo", "1.99.0"), ("rustc", "1.99.0")]);
    let cases = [
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n  - cargo 1.99.0\n",
            "a repeated tools item",
        ),
        ("tools:\n  - cargo 1.99.0\n", "pins no version of rustc"),
        (
            "tools:\n  - cargo 1.99.0 extra\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  + cargo 1.99.0\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools:\n  - loom 0.7.2\n",
            "holds 2 tools lists",
        ),
        ("system: kestrike\n", "holds 0 tools lists"),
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
    let fifo = canonical(&scratch).join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).expect("a path");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let detail = read(&fifo).expect_err("a FIFO is refused").detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
    assert!(read(scratch.path()).is_err());
}

#[test]
fn a_ledger_of_another_schema_is_refused() {
    let one = ledger(&[ROW]);
    for schema in [
        r#""schema": 2"#,
        r#""schema": "1""#,
        r#""schema": 1.0"#,
        r#""schema": null"#,
    ] {
        refused(
            &one.replace(r#""schema": 1"#, schema),
            "sample-geometry",
            "schema 1",
        );
    }
    refused(
        &one.replace(r#""schema": 1, "#, ""),
        "sample-geometry",
        "schema 1",
    );
}

#[test]
fn a_contract_file_reached_through_a_link_is_refused() {
    let (scratch, real) = written(&ledger(&[ROW]));
    row(&real, "sample-geometry").expect("a regular ledger is read");
    let linked = canonical(&scratch).join("linked.json");
    std::os::unix::fs::symlink(&real, &linked).expect("a link");
    let detail = row(&linked, "sample-geometry")
        .expect_err("a linked ledger")
        .detail;
    assert!(detail.contains("symbolic link"), "{detail}");
    let dir = canonical(&scratch).join("dir");
    fs::create_dir(&dir).expect("a directory");
    fs::write(dir.join("project.yaml"), "tools:\n  - cargo 1.99.0\n").expect("a project");
    let through = canonical(&scratch).join("through");
    std::os::unix::fs::symlink(&dir, &through).expect("a directory link");
    pins(&dir.join("project.yaml"), &["cargo"]).expect("a regular project is read");
    let detail = pins(&through.join("project.yaml"), &["cargo"])
        .expect_err("a project through a link")
        .detail;
    assert!(detail.contains("symbolic link"), "{detail}");
}

#[test]
fn a_read_holds_its_limit_and_text_its_encoding() {
    let scratch = fresh();
    let path = canonical(&scratch).join("large");
    let file = fs::File::create(&path).expect("a file");
    file.set_len(READ_LIMIT)
        .expect("a sparse file at the limit");
    assert_eq!(
        read(&path).expect("a file at the limit").len() as u64,
        READ_LIMIT
    );
    file.set_len(READ_LIMIT + 1)
        .expect("a sparse file over the limit");
    let detail = read(&path).expect_err("a file over the limit").detail;
    assert!(detail.contains("holds more than"), "{detail}");
    fs::write(&path, b"tools:\n  - cargo \xff\n").expect("bytes");
    let detail = text(&path).expect_err("bytes that are not UTF-8").detail;
    assert!(detail.ends_with("is not UTF-8"), "{detail}");
    let detail = pins(&path, &["cargo"])
        .expect_err("a project that is not UTF-8")
        .detail;
    assert!(detail.ends_with("is not UTF-8"), "{detail}");
}

#[test]
fn a_tools_list_reads_comments_keys_and_items_strictly() {
    let scratch = fresh();
    let path = canonical(&scratch).join("project.yaml");
    let read = |text: &str| {
        fs::write(&path, text).expect("a project");
        pins(&path, &["cargo", "rustc"])
    };
    let found =
        read("tools: # pins\n  # a note\n  - cargo 1.99.0#local\n  - rustc 1.99.0\t# the pin\n")
            .expect("the pins");
    assert_eq!(found["cargo"], "1.99.0#local");
    assert_eq!(found["rustc"], "1.99.0");
    let found =
        read("tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools_note: x\ntoolset:\n  - a b\n");
    assert_eq!(found.expect("another key")["cargo"], "1.99.0");
    let both = "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n";
    let cases = [
        (format!("{both}tools: []\n"), "block form"),
        (format!("{both}tools: [cargo 1.98.0]\n"), "block form"),
        (format!("{both}\"tools\":\n  - loom 0.7.2\n"), "block form"),
        (format!("{both}tools :\n"), "block form"),
        (
            "tools:\n  - cargo 1.99.0\n\t- rustc 1.99.0\n".to_owned(),
            "indentation",
        ),
        (
            "tools:\n  - cargo 1.99.0\n    - rustc 1.99.0\n".to_owned(),
            "indentation",
        ),
        (
            format!(
                "tools:\n  - cargo 1.99.0 {}\n  - rustc 1.99.0\n",
                "word ".repeat(4096)
            ),
            "is not `- <name> <version>`",
        ),
    ];
    for (project, reason) in cases {
        let detail = read(&project).expect_err("a refused project").detail;
        assert!(detail.contains(reason), "{project:?}: {detail}");
    }
}
