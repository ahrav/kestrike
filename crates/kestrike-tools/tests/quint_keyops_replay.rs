#![cfg(target_os = "linux")]

#[test]
fn the_keyops_cli_matches_the_frozen_run_evidence() {
    use crate::quint_family_cli::{Refusal, Sources, check_with};

    assert!(kestrike_tools::quint_check::RUN_TABLE.contains(&"keyops"));
    let refused = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    let refusals = [
        refused("typecheck-error"),
        refused("child-nonzero"),
        refused("unordered-violation"),
        refused("short-search"),
        refused("core-replay-count"),
        Refusal {
            id: "child-incomplete",
            exit: 124,
            python_exception: None,
        },
    ];
    check_with(
        "keyops",
        72,
        Sources {
            module_path: "quint/keyops_check.py",
            module_blob: "af881482c7dc6110d238c06469f39a79ceaf4c50",
            model_path: "quint/keyops.qnt",
            model_blob: "357dd8fbdf12144ec37c371a614e2a9457f9c901",
        },
        &refusals,
        &expected_cli_evidence(),
    );
}

fn expected_cli_evidence() -> String {
    use kestrike_tools::json::{self, Value};

    let mut document =
        json::parse_unique(include_str!("../src/quint_check/keyops_cli_recorded.json")).unwrap();
    let Value::Object(ref mut record) = document else {
        panic!("expected corpus object")
    };
    let Some(Value::Array(rows)) = record.get_mut("rows") else {
        panic!("expected corpus rows")
    };
    let mut locked_logs = 0;
    for row in rows {
        let Value::Object(row) = row else {
            panic!("expected CLI row")
        };
        let Some(Value::Object(files)) = row.get_mut("files") else {
            panic!("expected output files")
        };
        let Some(Value::String(log)) = files.get_mut("keyops-replay/quint.log") else {
            continue;
        };
        let text = log.to_str().unwrap();
        assert!(!text.lines().any(|line| line == "arg=--locked"));
        let tail = text
            .strip_prefix("arg=test\n")
            .expect("recorded Cargo start");
        *log = format!("arg=test\narg=--locked\n{tail}").into();
        locked_logs += 1;
    }
    assert_eq!(locked_logs, 2);
    json::text(&document)
}
