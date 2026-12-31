#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run};

const CASES: &[(&str, &str)] = &[
    ("reopen-typecheck", "ok"),
    ("reopen-safety", "ok safety"),
    ("reopen-reach-witnessClean", "violation unreached"),
    ("reopen-reach-witnessQuiet", "violation unreached"),
    ("reopen-reach-witnessReset", "violation unreached"),
    ("reopen-reach-witnessOldLanding", "violation unreached"),
    ("reopen-reach-witnessLateReply", "violation unreached"),
    (
        "reopen-reach-witnessUnknownCommitted",
        "violation unreached",
    ),
    (
        "reopen-reach-witnessUnknownUncommitted",
        "violation unreached",
    ),
    (
        "reopen-mutant-reset-leaves-admission",
        "violation afterCustody",
    ),
    (
        "reopen-mutant-reset-leaves-medium",
        "violation mediumAfterCustody",
    ),
    ("reopen-mutant-cross-without-ack", "violation ownWindow"),
];

#[test]
fn the_listing_names_each_reopen_search_and_its_outcome() {
    let selectors: Vec<_> = CASES
        .iter()
        .flat_map(|(name, _)| ["--case", *name])
        .collect();
    let (status, out, err) = listing(&selectors);
    assert_eq!((status, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(listed)) = json::parse_unique(&out) else {
        panic!("expected a case array: {out}");
    };
    assert_eq!(listed.len(), CASES.len());
    for (row, &(name, expected)) in listed.iter().zip(CASES) {
        let Value::Object(row) = row else {
            panic!("expected a case object: {row:?}");
        };
        assert_eq!(member(row, "name"), &Value::String(name.into()));
        assert_eq!(declared(row), expected, "{name}");
    }
}

#[test]
fn the_baseline_and_controls_use_the_full_bound_and_the_selected_fault() {
    let tracked = fs::read_to_string(tree().join("quint/reopen.qnt")).unwrap();
    let reset = "action connect = all {s.lock == \"next\", s.next == \"idle\",\n    moved({...s, next: \"connected\", oldWork: settled(s.oldWork)})}";
    let bypass_reset = "action connect = all {s.lock == \"next\", s.next == \"idle\",\n    moved({...s, next: \"connected\"})}";
    let cross = "action crossNew = all {s.next == \"acknowledged\",";
    let bypass_ack = "action crossNew = all {Set(\"acknowledged\", \"unknown\").contains(s.next),";
    for anchor in [reset, cross] {
        assert_eq!(tracked.matches(anchor).count(), 1);
    }
    let (checked, argv) = run(SILENT, "reopen-typecheck");
    assert_eq!(checked.code, Some(0), "{checked:?}");
    assert_eq!(argv, Some(vec!["typecheck".into(), "reopen.qnt".into()]));
    assert_eq!(checked.files["out/reopen-typecheck/reopen.qnt"], tracked);

    let reset_fault = tracked.replace(reset, bypass_reset);
    for (case, invariant, model) in [
        ("reopen-safety", "safety", tracked.clone()),
        (
            "reopen-mutant-reset-leaves-admission",
            "afterCustody",
            reset_fault.clone(),
        ),
        (
            "reopen-mutant-reset-leaves-medium",
            "mediumAfterCustody",
            reset_fault,
        ),
        (
            "reopen-mutant-cross-without-ack",
            "ownWindow",
            tracked.replace(cross, bypass_ack),
        ),
    ] {
        let (checked, argv) = run(SILENT, case);
        assert_eq!(checked.code, Some(1), "{checked:?}");
        let config = format!("{{dir}}/out/{case}/tlc.json");
        let words = [
            "verify",
            "case.qnt",
            "--main",
            "reopenCase",
            "--server-endpoint",
            "127.0.0.1:{port}",
            "--backend",
            "tlc",
            "--tlc-config",
            &config,
            "--invariant",
            invariant,
        ];
        assert_eq!(argv, Some(words.map(str::to_owned).to_vec()));
        assert_eq!(checked.files[&format!("out/{case}/reopen.qnt")], model);
        assert!(
            checked.files[&format!("out/{case}/case.qnt")]
                .contains("import reopen(BOUND = 30).* from \"./reopen\"")
        );
    }
}
