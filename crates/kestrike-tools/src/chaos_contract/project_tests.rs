use std::os::unix::fs::symlink;

use crate::chaos_contract::support_tests::object;
use crate::chaos_contract::{Arguments, Checker, cell, claim, read_text};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;

fn rooted(root: &std::path::Path) -> Checker {
    let args = Arguments {
        root: Some(Text::from(root.to_str().expect("a UTF-8 path"))),
        ..Arguments::default()
    };
    Checker::new(Object::new(), args)
}

#[test]
fn claim_refuses_a_ledger_that_lacks_a_member_it_prints() {
    let ledger = r#"{"system": "s", "scenarios": [], "invariants": [], "fences": []}"#;
    let project = Text::from("trusted_base:\n  - the judge\n");
    let rendered = claim(&project, &object(ledger), &[]).expect("a claim");
    assert!(
        rendered
            .to_string()
            .ends_with("## Trusted base\n\n- the judge\n")
    );
    let lacking = r#"{"system": "s", "scenarios": [], "invariants": []}"#;
    let refused = claim(&project, &object(lacking), &[]).expect_err("no fences");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: KeyError: 'fences'"
    );
}

#[test]
fn relative_ends_the_check_for_a_root_in_a_link_loop() {
    let scratch = Scratch::new("chaos-contract-project");
    let inside = scratch.0.join("chaos").join("project.yaml");
    std::fs::create_dir_all(inside.parent().expect("a parent")).expect("a directory");
    std::fs::write(&inside, "").expect("a file");
    let path = Text::from(inside.to_str().expect("a UTF-8 path"));
    let found = rooted(&scratch.0).relative(&path).expect("a relative path");
    assert_eq!(found.to_string(), "chaos/project.yaml");
    symlink("b", scratch.0.join("a")).expect("a link");
    symlink("a", scratch.0.join("b")).expect("a link");
    let refused = rooted(&scratch.0.join("a"))
        .relative(&path)
        .expect_err("a loop");
    assert!(
        refused.line().to_string().starts_with(
            "validate_contract: the check itself failed and decided nothing: RuntimeError: "
        ),
        "{}",
        refused.line()
    );
}

#[test]
fn relative_resolves_the_path_before_it_looks_at_the_root() {
    let scratch = Scratch::new("chaos-contract-project");
    symlink("loop", scratch.0.join("loop")).expect("a link to itself");
    let root = Text::from(format!("{}\0", scratch.0.display()).as_str());
    let args = Arguments {
        root: Some(root),
        ..Arguments::default()
    };
    let checker = Checker::new(Object::new(), args);
    let looped = Text::from(scratch.0.join("loop").to_str().expect("a UTF-8 path"));
    let refused = checker.relative(&looped).expect_err("a loop");
    assert!(
        refused.line().to_string().starts_with(
            "validate_contract: the check itself failed and decided nothing: RuntimeError: "
        ),
        "{}",
        refused.line()
    );
    let plain = Text::from(scratch.0.join("plain").to_str().expect("a UTF-8 path"));
    assert_eq!(checker.relative(&plain).expect("no refusal"), Text::new());
}

#[test]
fn read_text_reads_each_line_end_as_a_line_feed_and_refuses_bytes_that_are_no_utf8() {
    let scratch = Scratch::new("chaos-contract-project");
    let path = scratch.0.join("project.yaml");
    std::fs::write(&path, b"scope:\r\n - a\r - b\n").expect("a project file");
    let given = Text::from(path.to_str().expect("a UTF-8 path"));
    assert_eq!(
        read_text(&given).expect("a text"),
        Text::from("scope:\n - a\n - b\n")
    );
    std::fs::write(&path, b"scope:\n - \xff\n").expect("a project file");
    assert_eq!(
        read_text(&given).expect_err("no UTF-8").line().to_string(),
        format!(
            "validate_contract: cannot read {}: 'utf-8' codec can't decode byte 0xff in position 10: \
             invalid start byte",
            path.display()
        )
    );
}

#[test]
fn cell_escapes_an_unassigned_code_point_inside_a_list_and_keeps_it_in_a_text() {
    let listed = json::parse("[\"\\u0378\"]").expect("JSON");
    assert_eq!(cell(&listed), Text::from(r"['\\u0378']"));
    assert_eq!(
        cell(&Value::String(Text::from("\u{378}"))),
        Text::from("\u{378}")
    );
}

#[test]
fn claim_refuses_a_section_that_is_no_list_and_an_id_that_is_a_list() {
    let project = Text::new();
    let text_section = r#"{"system": "s", "scenarios": "ab", "invariants": [], "fences": []}"#;
    let refused = claim(&project, &object(text_section), &[]).expect_err("a text section");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: TypeError: the claim \
         reads a list, and the value is of type str"
    );
    let listed_id =
        r#"{"system": "s", "scenarios": [], "invariants": [{"id": ["a"]}], "fences": []}"#;
    let refused = claim(&project, &object(listed_id), &[]).expect_err("a list as an id");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: TypeError: unhashable \
         type: 'list'"
    );
}

/// The frozen script gives the line of `s` for a path outside `frozen_paths` (Python 3.9.25). A
/// judge tool's name stands for the files of the judges' library, which the six entries of
/// `tops` cover.
#[test]
fn project_names_the_first_file_of_the_judges_library_outside_frozen_paths() {
    let ledger = r#"{"invariants": [{"id": "a", "judge": "chaos-judge-invariant a"}],
                     "scenarios": [{"id": "s", "judge": "judges/s.py s"}]}"#;
    let scratch = Scratch::new("chaos-contract-project");
    let path = scratch.0.join("project.yaml");
    let tops = [
        ".cargo/",
        ".github/",
        "Cargo.lock",
        "Cargo.toml",
        "crates/",
        "scripts/",
    ];
    let unfrozen = |frozen: &[&str]| {
        let entries: String = frozen
            .iter()
            .map(|entry| format!("  - {entry}\n"))
            .collect();
        std::fs::write(&path, format!("frozen_paths:\n{entries}")).expect("the project file");
        let args = Arguments {
            project: Some(Text::from(path.to_str().expect("a UTF-8 path"))),
            ..Arguments::default()
        };
        let mut checker = Checker::new(object(ledger), args);
        checker.project().expect("the project file reads");
        let lines = checker.findings().iter().map(Text::to_string);
        lines
            .filter(|line| line.contains(": judge-not-frozen: "))
            .collect::<Vec<_>>()
    };
    let script = "s: judge-not-frozen: judges/s.py is outside frozen_paths, so a campaign could \
                  edit its own judge";
    let tool = |file: &str| {
        format!(
            "a: judge-not-frozen: chaos-judge-invariant is outside frozen_paths, so a campaign \
             could edit its own judge ({file})"
        )
    };
    assert_eq!(unfrozen(&tops), [script]);
    assert_eq!(unfrozen(&[&tops[..], &["judges/"]].concat()), [""; 0]);
    let without_lock: Vec<&str> = tops
        .into_iter()
        .filter(|top| *top != "Cargo.lock")
        .collect();
    assert_eq!(
        unfrozen(&without_lock),
        [tool("Cargo.lock"), script.to_owned()]
    );
    assert_eq!(
        unfrozen(&["chaos/"]),
        [tool(".cargo/config.toml"), script.to_owned()]
    );
    // The recorded rows `191.a-script-row-with-no-valid-entry` and
    // `191.a-script-row-with-no-entry` hold the frozen script's result for a script's path.
    assert_eq!(unfrozen(&[]), [tool(".cargo/config.toml")]);
    assert_eq!(unfrozen(&["../outside"]), [tool(".cargo/config.toml")]);
}
