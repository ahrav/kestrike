//! The receipt's unit cases: the four outcomes, the reading of an absolute path in a text of a
//! key, the place of a receipt and the receipt's two objects.

use std::fs;
use std::path::PathBuf;

use super::row_receipt::{Outcome, absolute, placed, written};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

#[test]
fn each_outcome_has_its_exit_and_its_word() {
    let outcomes = [
        (Outcome::Credited, 0, "credited"),
        (Outcome::Mismatch, 1, "mismatch"),
        (Outcome::Failure, 2, "tool-failure"),
        (Outcome::Incomplete, 3, "incomplete"),
    ];
    for (outcome, exit, word) in outcomes {
        assert_eq!((outcome.exit(), outcome.word()), (exit, word));
    }
}

/// A `/` that opens a name at the text's start or behind a character no name holds names a
/// place outside the tree; a `/` between two names or behind a dot is part of a relative path.
#[test]
fn a_text_names_a_place_outside_the_tree_by_a_slash_that_opens_a_name() {
    for text in [
        "/tmp/x",
        "saw \"/home/u\"",
        "at //host/x",
        "left: /a",
        "(/usr/lib)",
    ] {
        assert!(absolute(text), "{text}");
    }
    for text in [
        "crates/kestrike/src/lib.rs:7:5",
        "unit::one ... ok",
        "a / b",
        "./a/b",
        "../a",
        "ends with /",
        "",
    ] {
        assert!(!absolute(text), "{text}");
    }
}

/// A receipt's place is a file in a directory that stands, outside each closed directory, and a
/// file that stands there is removed; a place inside a closed directory is refused with the file
/// left as it stood, through a link to that directory as by its own name.
#[test]
fn a_place_is_cleared_outside_the_closed_directories_alone() {
    let scratch = Scratch::new("row-receipt");
    let [open, closed] = ["open", "closed"].map(|name| scratch.0.join(name));
    for directory in [&open, &closed] {
        fs::create_dir(directory).expect("a directory is made");
        fs::write(directory.join("r.json"), "an earlier receipt").expect("a file is written");
    }
    std::os::unix::fs::symlink(&closed, scratch.0.join("link")).expect("a link is made");
    let shut = [closed.clone()];
    let place = placed(&open.join("r.json"), &shut).expect("an open place is taken");
    let resolved = open.canonicalize().expect("the open directory resolves");
    assert_eq!(place, resolved.join("r.json"));
    assert!(
        !open.join("r.json").exists(),
        "the earlier receipt is removed"
    );
    assert_eq!(
        placed(&open.join("new.json"), &shut).ok(),
        Some(resolved.join("new.json"))
    );
    for inside in [closed.join("r.json"), scratch.0.join("link/r.json")] {
        let refused = placed(&inside, &shut).expect_err("a closed place is refused");
        assert!(
            refused.reason().to_string().contains("lies inside"),
            "{refused}"
        );
    }
    let kept = fs::read_to_string(closed.join("r.json")).expect("the closed file stands");
    assert_eq!(kept, "an earlier receipt");
    for unplaced in [open.join("none/r.json"), PathBuf::from("/")] {
        let refused = placed(&unplaced, &shut).expect_err("no file in a directory");
        assert!(
            refused
                .reason()
                .to_string()
                .contains("names no file in a directory")
        );
    }
}

/// A receipt is one object of `key` and `run`: the key holds the row, the mode, the judge's
/// words, the inputs, the tool with the verifier's digest, the outcome and the detail, and the
/// run the start, the seconds and the commit. A row's id or a detail that holds an absolute
/// path leaves no file.
#[test]
fn a_receipt_holds_its_key_and_its_run_and_no_absolute_path() {
    let scratch = Scratch::new("row-receipt");
    let place = scratch.0.join("r.json");
    let inputs = [
        ("a/statement.md", "0".repeat(64)),
        ("a/lib.rs", "1".repeat(64)),
    ];
    let command = [
        "scripts/tool.sh",
        "verify-receipts",
        "row",
        "--ledger",
        "a/l.json",
    ];
    let texts = [
        "a-row",
        "live",
        "a-record: workspace credited at c; t ... ok",
        "c",
        "s",
    ];
    written(&place, texts, &command, &inputs, Outcome::Credited, 1.5).expect("a receipt");
    let text = fs::read_to_string(&place).expect("the receipt reads");
    let Ok(Value::Object(receipt)) = json::parse(&text) else {
        panic!("a receipt is a JSON object: {text}");
    };
    let key = json::line(receipt.get("key").expect("a key"));
    let digest = crate::judges::digest("verify_receipts").expect("the verifier's digest");
    let wanted = format!(
        r#"{{"row": "a-row", "mode": "live", "command": ["scripts/tool.sh", "verify-receipts", "row", "--ledger", "a/l.json"], "inputs": {{"a/statement.md": "{}", "a/lib.rs": "{}"}}, "tool": {{"name": "verify-receipts", "version": null, "sha256": "{digest}"}}, "outcome": "credited", "detail": "a-record: workspace credited at c; t ... ok"}}"#,
        "0".repeat(64),
        "1".repeat(64)
    );
    assert_eq!(key, wanted);
    let run = json::line(receipt.get("run").expect("a run"));
    assert_eq!(run, r#"{"started": "s", "seconds": 1.5, "commit": "c"}"#);
    assert!(
        text.ends_with("}\n") && text.starts_with("{\n  \"key\": {"),
        "{text}"
    );
    fs::remove_file(&place).expect("the receipt is removed");
    for texts in [
        ["/tmp/a-row", "live", "a detail", "c", "s"],
        [
            "a-row",
            "live",
            "t FAILED: /tmp/x/tree/a.rs holds 2",
            "c",
            "s",
        ],
    ] {
        let refused = written(&place, texts, &command, &inputs, Outcome::Mismatch, 1.5);
        let refused = refused.expect_err("an absolute path is refused");
        assert!(
            refused.reason().to_string().contains("absolute path"),
            "{refused}"
        );
        assert!(!place.exists(), "a refused receipt leaves no file");
    }
}
