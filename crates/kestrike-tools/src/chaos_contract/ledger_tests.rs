use std::fs;
use std::os::unix::fs::symlink;

use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

fn checker(ledger: &str, root: Option<Text>) -> Checker {
    let Value::Object(doc) = json::parse(ledger).expect("JSON") else {
        panic!("an object");
    };
    let args = Arguments {
        root,
        ..Arguments::default()
    };
    Checker::new(doc, args)
}

fn findings(checker: &Checker) -> Vec<String> {
    checker.findings().iter().map(Text::to_string).collect()
}

fn long_command() -> Value {
    Value::String(Text::from(format!("{} b", "n".repeat(300)).as_str()))
}

#[test]
fn judge_ends_the_check_where_the_status_call_fails_for_a_long_component() {
    let mut checker = checker(r#"{"invariants": [{"id": "a"}]}"#, Some(Text::from("/")));
    let refused = checker
        .judge(Some(&Text::from("a")), &long_command())
        .expect_err("a component of 300 bytes");
    assert_eq!(
        refused.line().to_string(),
        format!(
            "validate_contract: the check itself failed and decided nothing: OSError: [Errno 36] \
             File name too long: '/{}",
            "n".repeat(167)
        )
    );
}

#[test]
fn invariant_rows_stop_at_the_judge_refusal_of_a_row() {
    let command = format!("{} b", "n".repeat(300));
    let ledger = format!(
        r#"{{"invariants": [{{"id": "a", "judge": "{command}"}}, {{"id": "b"}}],
            "scenarios": [{{"id": "s", "invariants": ["a", "b"]}}]}}"#
    );
    let mut checker = checker(&ledger, Some(Text::from("/")));
    checker
        .invariant_rows()
        .expect_err("a component of 300 bytes");
    assert_eq!(
        findings(&checker),
        [
            "a: missing-property: the invariant needs its text in the owner's words",
            "a: bad-agreed: an invariant enters the ledger when the owner agreed to it",
            "a: missing-source: property.source needs kind and ref: where the agreement is recorded",
            "a: bad-kind: kind must be one of history, threshold, recovery, state",
        ]
    );
}

#[test]
fn invariant_rows_add_each_finding_of_a_row_in_order() {
    let ledger = r#"{"invariants": [
        {"id": "a", "property": {"text": "t", "agreed": "owner", "source": {"kind": "k", "ref": "r"}},
         "kind": "threshold", "judge": "j.py", "threshold": {"measured": "m"}, "oracle": "o",
         "witness": {"check": "c", "expect": "e"},
         "control": {"kind": "seeded-defect", "how": "h", "expect": "e", "scenario": "s"}},
        {"id": "b"}],
        "scenarios": [{"id": "s", "invariants": ["b"]}]}"#;
    let mut checker = checker(ledger, None);
    checker.invariant_rows().expect("no refusal");
    assert_eq!(
        findings(&checker),
        [
            "a: missing-threshold: a threshold or recovery invariant needs the owner's number and where it is measured",
            "a: missing-control: a seeded-defect control names its defect, as the harness's switch spells it",
            "a: unused-invariant: no scenario checks this invariant",
            "b: missing-property: the invariant needs its text in the owner's words",
            "b: bad-agreed: an invariant enters the ledger when the owner agreed to it",
            "b: missing-source: property.source needs kind and ref: where the agreement is recorded",
            "b: bad-kind: kind must be one of history, threshold, recovery, state",
            "b: missing-judge: the row needs the command that decides it",
            "b: missing-oracle: say where the expected result comes from, apart from the system under test",
            "b: missing-witness: witness needs check and expect: what shows the check ran on real data",
            "b: missing-control: control needs kind (seeded-defect or seeded-evidence), how, scenario and expect: a known-bad case this judge must report as broken",
        ]
    );
}

#[test]
fn judge_tests_the_pure_form_of_the_script_under_the_root_through_links() {
    let scratch = Scratch::new("chaos-contract-ledger");
    let root = &scratch.0;
    fs::write(root.join("judge.py"), b"").expect("a scratch file");
    fs::create_dir(root.join("dir")).expect("a scratch directory");
    symlink("judge.py", root.join("link")).expect("a link");
    symlink("loop", root.join("loop")).expect("a link loop");
    let surrogate = Text::from_code_points([0x61, 0xd800]).expect("a lone surrogate");
    let mut checker = checker(
        r#"{"invariants": [{"id": "a"}]}"#,
        Some(Text::from(root.to_str().expect("a UTF-8 path"))),
    );
    let words = [
        Text::from("judge.py"),
        Text::from("judge.py/"),
        Text::from("./judge.py/."),
        Text::from("link"),
        Text::from("missing/judge.py"),
        Text::from("judge.py/below"),
        Text::from("dir"),
        Text::from("loop"),
        Text::from("a\0b"),
        surrogate.clone(),
    ];
    for word in words {
        checker
            .judge(None, &Value::String(word))
            .expect("no refusal");
    }
    let missing: Vec<String> = [
        Text::from("missing/judge.py"),
        Text::from("judge.py/below"),
        Text::from("dir"),
        Text::from("loop"),
        Text::from("a\0b"),
        surrogate,
    ]
    .iter()
    .map(|word| format!("ledger: missing-judge-script: {word} does not exist under --root"))
    .collect();
    assert_eq!(findings(&checker), missing);
}

/// The frozen script reports four findings on an empty root (Python 3.9.25, `--root .` on a
/// ledger of four rows), three of them the lines of `scripts`. For the judge tool's name, the
/// line carries the first file of the judges' library that the root lacks. The test uses the
/// checkout root because it contains the judges' library.
#[test]
fn judge_finds_a_judge_tool_whose_library_stands_under_the_root_and_tests_any_other_word_as_a_script()
 {
    let words = [
        "chaos-judge-invariant",
        "chaos-judge-invariants",
        "chaos-run-scenario",
        "chaos-reach-probe",
    ];
    let judged = |root: &std::path::Path| {
        let root = Text::from(root.to_str().expect("a UTF-8 path"));
        let mut checker = checker(r#"{"invariants": [{"id": "a"}]}"#, Some(root));
        for word in words {
            checker
                .judge(
                    Some(&Text::from("a")),
                    &Value::String(Text::from(format!("{word} a"))),
                )
                .expect("no refusal");
        }
        findings(&checker)
    };
    let scripts = [
        "a: missing-judge-script: chaos-judge-invariants does not exist under --root",
        "a: missing-judge-script: chaos-run-scenario does not exist under --root",
        "a: missing-judge-script: chaos-reach-probe does not exist under --root",
    ];
    let lacking = |file: &str| {
        let tool = "a: missing-judge-script: chaos-judge-invariant does not exist under --root";
        let mut lines = vec![format!("{tool} ({file})")];
        lines.extend(scripts.map(str::to_owned));
        lines
    };
    let scratch = Scratch::new("chaos-contract-ledger");
    let listed = crate::judges::files("chaos_judges").expect("the build lists the judges");
    let files: Vec<String> = listed
        .iter()
        .map(|file| crate::judges::below_top(file))
        .collect();
    assert_eq!(files[0], ".cargo/config.toml");
    assert_eq!(judged(&scratch.0), lacking(&files[0]));
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_eq!(judged(&top), scripts);

    for file in &files {
        let to = scratch.0.join(file);
        fs::create_dir_all(to.parent().expect("a parent")).expect("the directories");
        fs::copy(top.join(file), to).expect("a file of the library is copied");
    }
    assert_eq!(judged(&scratch.0), scripts);
    let at = |part: usize| &files[files.len() / part];
    let (linked, early, late) = (at(4), at(3), at(2));
    fs::remove_file(scratch.0.join(late)).expect("a file leaves");
    assert_eq!(judged(&scratch.0), lacking(late));
    fs::remove_file(scratch.0.join(early)).expect("an earlier file leaves");
    fs::create_dir(scratch.0.join(early)).expect("a directory under the file's name");
    assert_eq!(judged(&scratch.0), lacking(early));
    let aside = scratch.0.join("aside");
    fs::rename(scratch.0.join(linked), &aside).expect("a file moves aside");
    symlink(scratch.0.join("absent"), scratch.0.join(linked)).expect("a link to no file");
    assert_eq!(judged(&scratch.0), lacking(linked));
    fs::remove_file(scratch.0.join(linked)).expect("the link leaves");
    symlink(&aside, scratch.0.join(linked)).expect("a link to the file under its name");
    assert_eq!(judged(&scratch.0), lacking(early));
    fs::remove_dir(scratch.0.join(early)).expect("the directory leaves");
    fs::copy(top.join(early), scratch.0.join(early)).expect("the earlier file returns");
    assert_eq!(judged(&scratch.0), lacking(late));
    fs::copy(top.join(late), scratch.0.join(late)).expect("the file returns");
    assert_eq!(judged(&scratch.0), scripts);
    let (crates, moved) = (scratch.0.join("crates"), scratch.0.join("moved"));
    fs::rename(&crates, &moved).expect("a directory above the library moves aside");
    symlink(&moved, &crates).expect("a link to the directory under its name");
    assert_eq!(judged(&scratch.0), scripts);
}

#[test]
fn judge_takes_a_root_no_file_name_encodes_as_naming_no_script() {
    let root = Text::from_code_points([0x2f, 0xd800]).expect("a lone surrogate");
    let mut checker = checker(r#"{"invariants": [{"id": "a"}]}"#, Some(root));
    checker
        .judge(None, &Value::String(Text::from("judge.py")))
        .expect("no refusal");
    assert_eq!(
        findings(&checker),
        ["ledger: missing-judge-script: judge.py does not exist under --root"]
    );
}

#[test]
fn shape_takes_an_id_with_one_final_line_feed_and_refuses_two() {
    let mut checker = checker(
        r#"{"schema": 1, "system": "s", "fences": [{"id": "a\n"}, {"id": "b\n\n"}],
            "invariants": [{"id": "c"}], "scenarios": [{"id": "d"}]}"#,
        None,
    );
    checker.shape();
    assert_eq!(
        findings(&checker),
        ["b\n\n: bad-id: a fences id must be lowercase words joined by hyphens"]
    );
}

#[test]
fn shape_refuses_a_schema_of_true_and_an_id_in_two_sections() {
    let mut checker = checker(
        r#"{"schema": true, "system": "s", "fences": [{"id": "x"}],
            "invariants": [{"id": "x"}], "scenarios": [{"id": "y"}]}"#,
        None,
    );
    checker.shape();
    assert_eq!(
        findings(&checker),
        [
            "ledger: bad-schema: schema must be the integer 1",
            "x: duplicate-id: the id is used by another row",
        ]
    );
}

#[test]
fn quoted_values_escape_a_code_point_python_3_9_leaves_unassigned() {
    let ledger = format!(
        "{{\"\u{378}new\u{323b0}\": 1, \"invariants\": [{{\"id\": [\"{}\", \"tail-of-the-label\"]}}],
          \"scenarios\": [{{\"id\": \"s\", \"invariants\": [[\"\u{378}\", {{\"\u{e0080}\": 1.5}}]]}}]}}",
        "\u{378}".repeat(30)
    );
    let mut checker = checker(&ledger, None);
    checker.shape();
    checker.scenario_rows().expect("no refusal");
    checker
        .judge(
            Some(&Text::from("a")),
            &Value::String(Text::from("../\u{378}x a")),
        )
        .expect("no refusal");
    let found = findings(&checker);
    for line in [
        "ledger: unknown-field: top field '\\u0378new\\U000323b0' is not part of the schema",
        "['\\u0378\\u0378\\u0378\\u0378\\u0378\\u0378\\u: bad-id: a invariants id must be lowercase \
         words joined by hyphens",
        "s: unknown-invariant: ['\\u0378', {'\\U000e0080': 1.5}] is not an invariant row",
        "a: bad-judge-path: '../\\u0378x' must be a path inside the repository with no `..`",
    ] {
        assert!(found.iter().any(|one| one == line), "{line}: {found:?}");
    }
}

#[test]
fn fences_check_each_element_and_read_a_non_object_as_empty() {
    let mut checker = checker(
        r#"{"fences": [{"id": "f", "text": "t", "enforced_by": " ", "extra": 1,
            "probe": {"command": "c", "expect": "e"}}, 5]}"#,
        None,
    );
    checker.fences();
    let fence = "a fence states what is out of reach and which boundary enforces it";
    let probe = "a fence needs a probe: identity (a command that prints who the campaign runs as), \
                 command (the forbidden action) and expect (text of its refusal)";
    assert_eq!(
        findings(&checker),
        [
            "f: unknown-field: fence field 'extra' is not part of the schema".to_owned(),
            format!("f: missing-fence: {fence}"),
            format!("f: missing-fence-probe: {probe}"),
            format!("ledger: missing-fence: {fence}"),
            format!("ledger: missing-fence-probe: {probe}"),
        ]
    );
}
