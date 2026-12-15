use std::fs;

use super::*;
use crate::phase::tests::fresh;
use crate::tests::allocated;

const ROW: &str = r#"{"id": "sample-geometry", "judge": "verification/judges/workspace-judge sample-geometry --package kestrike", "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b", "expect": "c"}}"#;

fn canonical(scratch: &crate::phase::tests::Scratch) -> std::path::PathBuf {
    scratch.path().canonicalize().expect("a scratch directory")
}

fn root(scratch: &crate::phase::tests::Scratch) -> Root {
    Root::open(&canonical(scratch)).expect("the scratch root")
}

fn written(text: &str) -> crate::phase::tests::Scratch {
    let scratch = fresh();
    fs::write(canonical(&scratch).join("ledger.json"), text).expect("a ledger");
    scratch
}

fn ledger(rows: &[&str]) -> String {
    format!(
        r#"{{"schema": 1, "system": "kestrike", "rows": [{}], "excluded": []}}"#,
        rows.join(", ")
    )
}

fn refused(text: &str, id: &str, reason: &str) {
    let scratch = written(text);
    let detail = row(&root(&scratch), "ledger.json", id)
        .expect_err("a refused ledger")
        .detail;
    assert!(detail.contains(reason), "{detail}");
}

#[test]
fn a_row_is_read_by_its_id_with_its_judge_words_and_mutant() {
    let other = ROW.replace("sample-geometry", "other-row");
    let scratch = written(&ledger(&[ROW, &other]));
    let found = row(&root(&scratch), "ledger.json", "sample-geometry").expect("the row");
    let words: Vec<&str> = found.judge().collect();
    assert_eq!(words[1..], ["sample-geometry", "--package", "kestrike"]);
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

fn project(text: &str, wanted: &[&str]) -> Judged<BTreeMap<String, String>> {
    let scratch = fresh();
    fs::write(canonical(&scratch).join("project.yaml"), text).expect("a project");
    pins(&root(&scratch), "project.yaml", wanted)
}

#[test]
fn the_tools_list_pins_each_wanted_tool_once() {
    let pinned = "system: kestrike\ntools:\n  - cargo 1.99.0 # the stable pin\n  - rustc 1.99.0\n  - loom 0.7.2\nfrozen_paths:\n  - verification/judges/\n";
    let found = project(pinned, &["cargo", "rustc"]).expect("the pins");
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
            ":4: a second tools list, so the file holds 2 tools lists",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools:\n    - loom 0.7.2\n",
            ":4: a second tools list, so the file holds 2 tools lists",
        ),
        ("system: kestrike\n", "holds no tools list"),
    ];
    for (text, reason) in cases {
        let detail = project(text, &["cargo", "rustc"])
            .expect_err("a refused project")
            .detail;
        assert!(detail.contains(reason), "{text:?}: {detail}");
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
    let detail = row(&root(&scratch), "fifo", "sample-geometry")
        .expect_err("a FIFO ledger is refused")
        .detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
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
fn a_contract_file_is_read_beneath_its_root_alone() {
    let outside = written(&ledger(&[ROW]));
    let scratch = written(&ledger(&[ROW]));
    let base = canonical(&scratch);
    let tree = root(&scratch);
    row(&tree, "ledger.json", "sample-geometry").expect("a regular ledger is read");
    std::os::unix::fs::symlink("ledger.json", base.join("near.json")).expect("a link");
    row(&tree, "near.json", "sample-geometry").expect("a link beneath the root is read");
    let far = canonical(&outside).join("ledger.json");
    std::os::unix::fs::symlink(&far, base.join("far.json")).expect("a link");
    let away = format!("../{}/ledger.json", canonical(&outside).display());
    let dir = base.join("dir");
    fs::create_dir(&dir).expect("a directory");
    std::os::unix::fs::symlink(canonical(&outside), base.join("through")).expect("a link");
    for relative in [
        "far.json",
        away.as_str(),
        "through/ledger.json",
        "dir/../../x",
    ] {
        let detail = row(&tree, relative, "sample-geometry")
            .expect_err("a ledger outside the root")
            .detail;
        assert!(
            detail.contains("resolves outside the root"),
            "{relative}: {detail}"
        );
    }
    fs::write(
        canonical(&outside).join("project.yaml"),
        "tools:\n  - cargo 1.99.0\n",
    )
    .expect("a project");
    let detail = pins(&tree, "through/project.yaml", &["cargo"])
        .expect_err("a project outside the root")
        .detail;
    assert!(detail.contains("resolves outside the root"), "{detail}");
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
    let detail = pins(&root(&scratch), "large", &["cargo"])
        .expect_err("a project that is not UTF-8")
        .detail;
    assert!(detail.ends_with("is not UTF-8"), "{detail}");
}

#[test]
fn a_tools_list_reads_comments_keys_and_items_strictly() {
    let read = |text: &str| project(text, &["cargo", "rustc"]);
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
        (format!("tools: []\n{both}"), "block form"),
        (
            format!("\"tools\":\n  - loom 0.7.2\n{both}"),
            "no plain key",
        ),
        (format!("{both}tools: [cargo 1.98.0]\n"), "block form"),
        (
            format!("{both}\"tools\":\n  - loom 0.7.2\n"),
            "no plain key",
        ),
        (
            format!("{both}'''tools''':\n  - loom 0.7.2\n"),
            "no plain key",
        ),
        (format!("{both}tools :\n"), "no plain key"),
        (
            format!("{both}? tools\n: [loom 0.7.2]\n"),
            "no `<key>:` entry",
        ),
        (format!("{both}- loom 0.7.2\n"), "no `<key>:` entry"),
        (
            "tools:\n  - cargo 1.99.0\n\t- rustc 1.99.0\n".to_owned(),
            "another character than a space",
        ),
        (
            "tools:\n\u{a0}\u{a0}- cargo 1.99.0\n\u{a0}\u{a0}- rustc 1.99.0\n".to_owned(),
            "another character than a space",
        ),
        (
            "tools:\n  - cargo 1.99.0\n    - rustc 1.99.0\n".to_owned(),
            "indentation",
        ),
        (
            "tools:\n  - cargo\u{a0}1.99.0\n  - rustc 1.99.0\n".to_owned(),
            "is not `- <name> <version>`",
        ),
        (
            format!(
                "tools:\n  - cargo 1.99.0 {}\n  - rustc 1.99.0\n",
                "word ".repeat(4096)
            ),
            "is not `- <name> <version>`",
        ),
    ];
    for (text, reason) in cases {
        let detail = read(&text).expect_err("a refused project").detail;
        assert!(detail.contains(reason), "{text:?}: {detail}");
    }
}

const WORDS: usize = 1 << 20;

#[test]
fn a_long_tools_item_or_judge_string_is_read_without_an_entry_for_each_word() {
    let words = "w ".repeat(WORDS);
    let item = format!("tools:\n  - cargo 1.99.0 {words}\n  - rustc 1.99.0\n");
    let (read, bytes) = allocated(|| project(&item, &["cargo"]));
    assert!(read.is_err());
    assert!(
        bytes < 8 * item.len(),
        "{bytes} bytes for {} bytes",
        item.len()
    );
    let judge = ROW.replace("--package kestrike", &words);
    let scratch = written(&ledger(&[&judge]));
    let tree = root(&scratch);
    let (found, bytes) = allocated(|| row(&tree, "ledger.json", "sample-geometry"));
    assert_eq!(found.expect("the row").judge().count(), WORDS + 2);
    assert!(
        bytes < 8 * judge.len(),
        "{bytes} bytes for {} bytes",
        judge.len()
    );
}
