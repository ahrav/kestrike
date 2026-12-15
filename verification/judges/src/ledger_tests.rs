use std::fs;

use super::*;
use crate::Outcome;
use crate::tests::allocated;
use crate::tests::{Scratch, fresh};

const ROW: &str = r#"{"id": "sample-geometry", "judge": "verification/judges/workspace-judge sample-geometry --package kestrike", "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b", "expect": "c"}}"#;

fn canonical(scratch: &Scratch) -> std::path::PathBuf {
    scratch.path().canonicalize().expect("a scratch directory")
}

fn root(scratch: &Scratch) -> Root {
    Root::open(&canonical(scratch)).expect("the scratch root")
}

fn written(text: &str) -> Scratch {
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
    let verdict = row(&root(&scratch), "ledger.json", id).expect_err("a refused ledger");
    assert_eq!(verdict.outcome, Outcome::ToolFailure, "{}", verdict.detail);
    assert!(verdict.detail.contains(reason), "{}", verdict.detail);
}

#[test]
fn a_row_is_read_by_its_id_with_its_judge_words_and_mutant() {
    let other = ROW
        .replace("sample-geometry", "other-row")
        .replace("workspace-judge", "loom-judge")
        .replace(r#""old": "a", "new": "b""#, r#""old": "x", "new": "y""#);
    let scratch = written(&ledger(&[ROW, &other]));
    let found = row(&root(&scratch), "ledger.json", "other-row").expect("the row");
    let words: Vec<&str> = found.judge().collect();
    assert_eq!(
        words,
        [
            "verification/judges/loom-judge",
            "other-row",
            "--package",
            "kestrike"
        ]
    );
    assert_eq!(
        found.mutant,
        Some(Mutant {
            path: "crates/kestrike/src/lib.rs".to_owned(),
            old: "x".to_owned(),
            new: "y".to_owned(),
        })
    );
    let first = row(&root(&scratch), "ledger.json", "sample-geometry").expect("the row");
    assert_eq!(
        first.judge().next(),
        Some("verification/judges/workspace-judge")
    );
    assert_eq!(first.mutant.expect("the mutant").old, "a");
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
            "tools:\n  - cargo: 1.99.0\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  + cargo 1.99.0\n  - rustc 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools:\n  - loom 0.7.2\n",
            ":4: a second tools list, so the file holds more than one",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\ntools:\n    - loom 0.7.2\n",
            ":4: a second tools list, so the file holds more than one",
        ),
        ("system: kestrike\n", "holds no tools list"),
    ];
    for (text, reason) in cases {
        let verdict = project(text, &["cargo", "rustc"]).expect_err("a refused project");
        assert_eq!(verdict.outcome, Outcome::ToolFailure, "{text:?}");
        let detail = verdict.detail;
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
    let sibling = canonical(&outside);
    let sibling = sibling
        .file_name()
        .expect("a name")
        .to_str()
        .expect("UTF-8");
    let away = format!("../{sibling}/ledger.json");
    std::os::unix::fs::symlink(format!("../{sibling}/ledger.json"), base.join("climb.json"))
        .expect("a link");
    let dir = base.join("dir");
    fs::create_dir(&dir).expect("a directory");
    std::os::unix::fs::symlink(canonical(&outside), base.join("through")).expect("a link");
    for relative in [
        "far.json",
        "climb.json",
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
    std::os::unix::fs::symlink(
        format!("../{sibling}/project.yaml"),
        base.join("climb.yaml"),
    )
    .expect("a link");
    for relative in ["through/project.yaml", "climb.yaml"] {
        let detail = pins(&tree, relative, &["cargo"])
            .expect_err("a project outside the root")
            .detail;
        assert!(
            detail.contains("resolves outside the root"),
            "{relative}: {detail}"
        );
    }
    assert!(base.join(&away).is_file());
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
    let (over, bytes) = allocated(|| read(&path));
    let detail = over.expect_err("a file over the limit").detail;
    assert!(detail.contains("holds more than"), "{detail}");
    assert!(bytes < 1 << 20, "{bytes} bytes for a file over the limit");
    file.set_len(READ_LIMIT)
        .expect("a sparse file at the limit");
    let (at, bytes) = allocated(|| read(&path));
    assert_eq!(at.expect("a file at the limit").len() as u64, READ_LIMIT);
    assert!(
        (bytes as u64) < READ_LIMIT + (1 << 20),
        "{bytes} bytes for a file at the limit"
    );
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
            "other than a space or a tab",
        ),
        (
            "tools:\n  - \"cargo 1.99.0\"\n  - rustc 1.99.0\n".to_owned(),
            "is not `- <name> <version>`",
        ),
    ];
    for (text, reason) in cases {
        let verdict = read(&text).expect_err("a refused project");
        assert_eq!(verdict.outcome, Outcome::ToolFailure, "{text:?}");
        let detail = verdict.detail;
        assert!(detail.contains(reason), "{text:?}: {detail}");
    }
}

const WORDS: usize = 1 << 20;

#[test]
fn a_long_tools_item_or_judge_string_is_read_without_an_entry_for_each_word() {
    let words = "w ".repeat(WORDS);
    let item = format!("tools:\n  - cargo 1.99.0 {words}\n  - rustc 1.99.0\n");
    let (read, bytes) = allocated(|| project(&item, &["cargo"]));
    let pins = read.expect("the pins");
    assert_eq!(pins["cargo"], format!("1.99.0 {}", words.trim_end()));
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

#[test]
fn a_tools_list_keeps_each_character_of_its_lines() {
    let read = |text: &str| project(text, &["cargo", "rustc"]);
    let both = "  - cargo 1.99.0\n  - rustc 1.99.0\n";
    let cases = [
        (format!("tools:\u{a0}\n{both}"), "block form"),
        (
            "tools:\n  - cargo 1.99.0\u{a0}\n  - rustc 1.99.0\n".to_owned(),
            "other than a space or a tab",
        ),
        (
            "tools:\n  - cargo 1.99.0\u{3000}\n  - rustc 1.99.0\n".to_owned(),
            "other than a space or a tab",
        ),
        (
            format!("tools:\n{both}notes: x # a\rtools:\n  - loom 0.7.2\n"),
            ":4: a line break other than a line feed",
        ),
        (
            format!("tools:\r\r\n{both}"),
            ":1: a line break other than a line feed",
        ),
        (
            format!("tools:\n{both}notes: x\u{2028}tools:\n"),
            "a line break other than a line feed",
        ),
        (
            format!("tools:\u{c}\n{both}"),
            "a line break other than a line feed",
        ),
        (
            format!("tools:\n{both}\u{85}\n"),
            "a line break other than a line feed",
        ),
        (
            format!("tools:\n{both}notes: x\u{1c}tools:\n"),
            "a line break other than a line feed",
        ),
        (
            format!("tools:\n{both}notes: x\u{1d}\n"),
            "a line break other than a line feed",
        ),
        (
            format!("tools:\n{both}notes: x\u{1e}\n"),
            "a line break other than a line feed",
        ),
        (
            "tools:\n  - cargo 1.99.0\n\u{a0}\n  - rustc 1.99.0\n".to_owned(),
            "another character than a space",
        ),
        (
            "tools:\n  - cargo\u{c}1.99.0\n  - rustc 1.99.0\n".to_owned(),
            "a line break other than a line feed",
        ),
        (
            "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n  - loom 0.7.2\n  - loom 0.7.2\n"
                .to_owned(),
            "holds a repeated tools item loom",
        ),
    ];
    for (text, reason) in cases {
        let verdict = read(&text).expect_err("a refused project");
        assert_eq!(verdict.outcome, Outcome::ToolFailure, "{text:?}");
        let detail = verdict.detail;
        assert!(detail.contains(reason), "{text:?}: {detail}");
    }
}

#[test]
fn a_tool_wanted_twice_takes_its_one_pin() {
    let found = project(
        "tools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n",
        &["cargo", "rustc", "cargo"],
    )
    .expect("the pins");
    assert_eq!(found.len(), 2);
    assert_eq!(found["cargo"], "1.99.0");
}

#[test]
fn many_short_tools_items_are_read_without_an_entry_of_their_own_each() {
    let mut items = String::from("tools:\n  - cargo 1.99.0\n");
    for number in 0..(1 << 17) {
        items.push_str(&format!("  - t{number:x} v\n"));
    }
    let (found, bytes) = allocated(|| project(&items, &["cargo"]));
    assert_eq!(found.expect("the pins")["cargo"], "1.99.0");
    assert!(
        bytes < 8 * items.len(),
        "{bytes} bytes for {} bytes",
        items.len()
    );
}

#[test]
fn a_document_over_its_limit_is_refused_before_its_decode() {
    let scratch = fresh();
    let dir = canonical(&scratch);
    let padded = |extra: u64| {
        let text = ledger(&[ROW]);
        let pad = DOCUMENT_LIMIT as usize + extra as usize - text.len();
        format!("{}{text}", " ".repeat(pad))
    };
    fs::write(dir.join("at.json"), padded(0)).expect("a document at the limit");
    fs::write(dir.join("over.json"), padded(1)).expect("a document over the limit");
    assert!(json(&dir.join("at.json")).is_ok());
    let tree = root(&scratch);
    assert!(row(&tree, "at.json", "sample-geometry").is_ok());
    for detail in [
        json(&dir.join("over.json"))
            .expect_err("a document over")
            .detail,
        row(&tree, "over.json", "sample-geometry")
            .expect_err("a ledger over")
            .detail,
        pins(&tree, "over.json", &["cargo"])
            .expect_err("a project over")
            .detail,
    ] {
        assert!(
            detail.ends_with(&format!("holds more than {DOCUMENT_LIMIT} bytes")),
            "{detail}"
        );
    }
    const { assert!(DOCUMENT_LIMIT < READ_LIMIT) };
    assert!(read(&dir.join("over.json")).is_ok());
}

#[test]
fn a_ledger_of_another_shape_of_rows_or_mutant_is_refused() {
    let plain = ROW.replace(
        r#", "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b", "expect": "c"}"#,
        "",
    );
    let scratch = written(&ledger(&[&plain]));
    let found = row(&root(&scratch), "ledger.json", "sample-geometry").expect("a row");
    assert!(found.mutant.is_none());
    refused(
        r#"{"schema": 1, "system": "kestrike", "excluded": []}"#,
        "sample-geometry",
        "holds no rows list",
    );
    refused(
        r#"{"schema": 1, "rows": {"id": "sample-geometry"}}"#,
        "sample-geometry",
        "holds no rows list",
    );
    refused(
        &ledger(&["7"]),
        "sample-geometry",
        "a row of the ledger is no object",
    );
    for mutant in ["null", r#""crates/x.rs""#, r#"["a", "b"]"#] {
        let odd = format!(r#"{}, "mutant": {mutant}}}"#, plain.trim_end_matches('}'));
        refused(&ledger(&[&odd]), "sample-geometry", "mutant is no object");
    }
    let scratch = written(&ledger(&[ROW]));
    let absolute = canonical(&scratch).join("ledger.json");
    let detail = row(
        &root(&scratch),
        absolute.to_str().expect("a UTF-8 path"),
        "sample-geometry",
    )
    .expect_err("an absolute contract name")
    .detail;
    assert!(detail.contains("resolves outside the root"), "{detail}");
}

#[test]
fn a_document_of_more_values_than_the_limit_is_refused() {
    let scratch = fresh();
    let dir = canonical(&scratch);
    let list = |items: usize| format!("[{}0]", "0,".repeat(items - 1));
    fs::write(dir.join("at.json"), list(VALUE_LIMIT - 1)).expect("a document at the limit");
    fs::write(dir.join("over.json"), list(VALUE_LIMIT)).expect("a document over the limit");
    let at = json(&dir.join("at.json")).expect("a document at the limit");
    assert_eq!(at.as_array().map(Vec::len), Some(VALUE_LIMIT - 1));
    let detail = json(&dir.join("over.json"))
        .expect_err("a document over the limit")
        .detail;
    assert!(
        detail.contains(&format!("more than {VALUE_LIMIT} values")),
        "{detail}"
    );
    let nested = format!("{{\"schema\": 1, \"rows\": {}}}", list(VALUE_LIMIT));
    fs::write(dir.join("ledger.json"), nested).expect("a ledger over the limit");
    let detail = row(&root(&scratch), "ledger.json", "sample-geometry")
        .expect_err("a ledger over the limit")
        .detail;
    assert!(
        detail.contains(&format!("more than {VALUE_LIMIT} values")),
        "{detail}"
    );
    assert!(json(&dir.join("at.json")).is_ok());
}

#[test]
fn a_tools_list_with_crlf_line_ends_reads_as_with_line_feeds() {
    let found = project(
        "system: kestrike\r\ntools:\r\n  - cargo 1.99.0 # pin\r\n  - rustc 1.99.0\r\n",
        &["cargo", "rustc"],
    )
    .expect("the pins");
    assert_eq!(found["cargo"], "1.99.0");
    assert_eq!(found["rustc"], "1.99.0");
    let detail = project(
        "tools:\r\n  - cargo 1.99.0\r\n  - rustc 1.99.0\r",
        &["cargo", "rustc"],
    )
    .expect_err("a last line that ends in a bare carriage return")
    .detail;
    assert!(
        detail.ends_with(":3: a line break other than a line feed"),
        "{detail}"
    );
}

#[test]
fn a_tools_item_takes_its_whole_version_and_refuses_other_yaml_forms() {
    let found = project(
        "# the pins\n\ntools:\n  - cargo 1.99.0\n  - tlc 2.0 2026-10-06 # the jar\n\n  - rustc\t1.99.0\n",
        &["cargo", "tlc", "rustc"],
    )
    .expect("the pins");
    assert_eq!(found["tlc"], "2.0 2026-10-06");
    assert_eq!(found["rustc"], "1.99.0");
    for (text, reason) in [
        ("tools:\n  - cargo: 1.99.0\n", "is not `- <name> <version>`"),
        (
            "tools:\n  - [cargo, 1.99.0]\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - 'cargo' 1.99.0\n",
            "is not `- <name> <version>`",
        ),
        (
            "tools:\n  - cargo \"1.99.0\"\n",
            "is not `- <name> <version>`",
        ),
        ("tools:\n  - cargo {v: 1}\n", "is not `- <name> <version>`"),
        ("tools:\n  - cargo a: b\n", "is not `- <name> <version>`"),
        ("tools:\n  - cargo\n", "is not `- <name> <version>`"),
        ("tools:\n  -cargo 1.99.0\n", "is not `- <name> <version>`"),
        (
            "tools:\n  -\u{c}cargo 1.99.0\n",
            "a line break other than a line feed",
        ),
        (
            "notes: \"a\ntools:\n  - cargo 9\"\ntools:\n  - cargo 1.99.0\n",
            ":1: a quoted or flow value that its line does not close",
        ),
        (
            "notes: [a,\ntools:\n  - cargo 9]\n",
            ":1: a quoted or flow value that its line does not close",
        ),
        (
            "notes: '\ntools:\n  - cargo 1.99.0\n",
            "its line does not close",
        ),
    ] {
        let verdict = project(text, &["cargo"]).expect_err("a refused project");
        assert_eq!(verdict.outcome, Outcome::ToolFailure, "{text:?}");
        assert!(
            verdict.detail.contains(reason),
            "{text:?}: {}",
            verdict.detail
        );
    }
    let found = project(
        "notes: \"one line\"\nmore: [a, b]\ntools:\n  - cargo 1.99.0\n",
        &["cargo"],
    )
    .expect("closed values");
    assert_eq!(found["cargo"], "1.99.0");
}

#[test]
fn a_descriptor_is_adopted_only_where_it_is_open_and_new() {
    let held = fs::File::open("/proc/self/stat").expect("a file");
    let fd = std::os::fd::IntoRawFd::into_raw_fd(held);
    let file = adopted(libc::c_long::from(fd), false).expect("an open descriptor");
    drop(file);
    let detail = adopted(libc::c_long::from(fd), false).expect_err("a closed descriptor");
    assert_eq!(detail.raw_os_error(), Some(libc::EBADF));
    assert!(adopted(libc::c_long::from(i32::MAX) + 1, true).is_err());
    // SAFETY: `fcntl` with `F_GETFD` reads descriptor 0's flags and reports `EBADF` if descriptor 0 is closed.
    let before = unsafe { libc::fcntl(0, libc::F_GETFD) };
    if before != -1 {
        let error = adopted(0, false).expect_err("descriptor 0 that was open before the call");
        assert!(error.to_string().contains("descriptor 0"), "{error}");
        // SAFETY: `fcntl` with `F_GETFD` reads descriptor 0's flags and reports `EBADF` if descriptor 0 is closed.
        assert_eq!(unsafe { libc::fcntl(0, libc::F_GETFD) }, before);
        assert!(!vacant_zero());
    }
}

#[test]
fn an_open_that_fails_names_its_path_and_a_text_reads_whole() {
    let scratch = fresh();
    let dir = canonical(&scratch);
    let tree = root(&scratch);
    let detail = row(&tree, "absent.json", "sample-geometry")
        .expect_err("a missing ledger")
        .detail;
    assert!(detail.contains("absent.json: No such file"), "{detail}");
    std::os::unix::fs::symlink("loop-b", dir.join("loop-a")).expect("a link");
    std::os::unix::fs::symlink("loop-a", dir.join("loop-b")).expect("a link");
    let detail = row(&tree, "loop-a", "sample-geometry")
        .expect_err("a link cycle")
        .detail;
    assert!(detail.contains("too many symbolic links"), "{detail}");
    std::os::unix::fs::symlink(dir.join("x.json"), dir.join("inside.json")).expect("a link");
    fs::write(dir.join("x.json"), ledger(&[ROW])).expect("a ledger");
    let detail = row(&tree, "inside.json", "sample-geometry")
        .expect_err("an absolute link")
        .detail;
    assert!(detail.contains("or through an absolute link"), "{detail}");
    let detail = Root::open(&dir.join("none"))
        .err()
        .expect("a missing root")
        .detail;
    assert!(detail.contains("none"), "{detail}");
    fs::write(dir.join("plain.txt"), "a text\n").expect("a text");
    assert_eq!(text(&dir.join("plain.txt")).expect("the text"), "a text\n");
    let ignored = ledger(&[ROW]).replace(
        r#""excluded": []"#,
        r#""excluded": [{"why": "a", "why": "b"}]"#,
    );
    refused(&ignored, "sample-geometry", "the key why occurs twice");
}
