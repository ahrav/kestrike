use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Text, Value};

fn checker(ledger: &str, root: Option<&str>) -> Checker {
    let Value::Object(doc) = json::parse(ledger).expect("JSON") else {
        panic!("an object");
    };
    let args = Arguments {
        root: root.map(Text::from),
        ..Arguments::default()
    };
    Checker::new(doc, args)
}

#[test]
fn judge_ends_the_check_where_the_status_call_fails_for_a_long_component() {
    let mut checker = checker(r#"{"invariants": [{"id": "a"}]}"#, Some("/"));
    let command = Value::String(Text::from(format!("{} x", "n".repeat(300)).as_str()));
    let refused = checker
        .judge(Some(&Text::from("a")), &command)
        .expect_err("a component of 300 bytes");
    assert!(
        refused.line().to_string().starts_with(
            "validate_contract: the check itself failed and decided nothing: OSError: "
        ),
        "{}",
        refused.line()
    );
}

#[test]
fn judge_takes_a_missing_name_and_a_name_below_a_file_as_no_file() {
    let root =
        crate::temp_dir::make_temp_dir("chaos-contract-ledger-tests-", &std::env::temp_dir())
            .expect("a scratch directory");
    std::fs::write(root.join("file"), b"").expect("a scratch file");
    let mut checker = checker(r#"{"invariants": [{"id": "a"}]}"#, root.to_str());
    for script in ["missing/judge.py", "file/below"] {
        checker
            .judge(None, &Value::String(Text::from(script)))
            .expect("no file, and no refusal");
    }
    let findings: Vec<String> = checker.findings().iter().map(Text::to_string).collect();
    assert_eq!(
        findings,
        [
            "ledger: missing-judge-script: missing/judge.py does not exist under --root",
            "ledger: missing-judge-script: file/below does not exist under --root",
        ]
    );
    std::fs::remove_dir_all(&root).expect("the scratch directory is removed");
}

#[test]
fn shape_takes_an_id_with_one_final_line_feed_and_refuses_two() {
    let mut checker = checker(
        r#"{"schema": 1, "system": "s", "fences": [{"id": "a\n"}, {"id": "b\n\n"}],
            "invariants": [{"id": "c"}], "scenarios": [{"id": "d"}]}"#,
        None,
    );
    checker.shape();
    let findings: Vec<String> = checker.findings().iter().map(Text::to_string).collect();
    assert_eq!(
        findings,
        ["b\n\n: bad-id: a fences id must be lowercase words joined by hyphens"]
    );
}
