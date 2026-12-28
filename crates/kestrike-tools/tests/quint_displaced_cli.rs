#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run};

#[rustfmt::skip]
const CASES: [(&str, &str); 39] = [
    ("displaced-typecheck", "ok"),
    ("displaced-safety", "ok safety"),
    ("displaced-safety-three-tenures", "ok safety"),
    ("displaced-safety-detach-for-end-foreign", "ok safety"),
    ("displaced-safety-end-self-for-disable", "ok safety"),
    ("displaced-checks-hold-alone", "ok checksHold"),
    ("displaced-checks-hold-alone-three-tenures", "ok checksHold"),
    ("displaced-reach-witnessSlotTwice", "violation unreached"),
    ("displaced-reach-witnessLateReturn", "violation unreached"),
    ("displaced-reach-witnessLateReturnMisses", "violation unreached"),
    ("displaced-run-turned", "ok safety"),
    ("displaced-reach-witnessTurned", "violation unreached"),
    ("displaced-no-end-foreign-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-no-end-foreign-place-behind-a-restart", "violation PlaceHasNoEarlierWrite"),
    ("displaced-no-end-foreign-history", "violation HistoryStands"),
    ("displaced-no-end-foreign-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-no-end-foreign-refused-load", "violation LoadIsWhole"),
    ("displaced-no-end-foreign-slot", "violation NamedSlotStands"),
    ("displaced-no-end-foreign-payload", "violation PayloadStands"),
    ("displaced-no-disable-place", "violation PlaceHasNoEarlierWrite"),
    ("displaced-no-disable-history", "violation HistoryStands"),
    ("displaced-no-disable-lost-remove", "violation LoadKeepsRecords"),
    ("displaced-no-disable-refused-load", "violation LoadIsWhole"),
    ("displaced-no-disable-slot", "violation NamedSlotStands"),
    ("displaced-no-disable-payload", "violation PayloadStands"),
    ("displaced-mutant-reuse-behind-a-made-up-completion", "violation PlaceHasNoEarlierWrite"),
    ("displaced-mutant-reuse-behind-an-error-status", "violation PlaceHasNoEarlierWrite"),
    ("displaced-mutant-reuse-with-a-child-open", "violation PlaceHasNoEarlierWrite"),
    ("displaced-mutant-reuse-ahead-of-the-cut", "violation HistoryStands"),
    ("displaced-mutant-unanswered-publication-settles", "violation HistoryStands"),
    ("displaced-mutant-late-block-taken-for-the-later-one", "violation LoadTakesItsOwn"),
    ("displaced-mutant-block-of-the-turn-before-taken", "violation LoadTakesItsOwn"),
    ("displaced-mutant-late-unit-taken-for-the-later-one", "violation LoadTakesItsOwn"),
    ("displaced-mutant-late-payload-served", "violation HitIsOwn"),
    ("displaced-mutant-page-unread-at-the-load", "violation InvalidationHolds"),
    ("displaced-mutant-closed-journal-takes-a-fill", "violation LoadKeepsRecords"),
    ("displaced-mutant-earlier-suffix-read-past-its-end", "violation BarredStaysOut"),
    ("displaced-mutant-last-suffix-read-to-its-certified-end", "violation LoadKeepsRecords"),
    ("displaced-mutant-publication-keeps-the-earlier-suffix", "violation PublicationDropsEarlier"),
];

fn named() -> Vec<&'static str> {
    CASES.iter().map(|(name, _)| *name).collect()
}

fn array(text: &str) -> Vec<Value> {
    match json::parse_unique(text) {
        Ok(Value::Array(rows)) => rows,
        other => panic!("the text is an array: {other:?}"),
    }
}

#[test]
fn the_tool_lists_the_family_s_cases_behind_the_other_families_with_the_outcomes_the_registry_pins()
{
    let pairs: Vec<&str> = named()
        .into_iter()
        .flat_map(|name| ["--case", name])
        .collect();
    let (code, out, err) = listing(&pairs);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is an object");
    };
    let Value::Object(pins) = member(&registry, "cases") else {
        panic!("the registry holds its cases");
    };
    let listed = array(&out);
    assert_eq!(listed.len(), CASES.len());
    for (case, (name, outcome)) in listed.iter().zip(CASES) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        assert_eq!(declared(case), outcome, "{name}");
        let Value::Object(pin) = member(pins, name) else {
            panic!("the registry pins {name}");
        };
        let pinned = json::text(member(pin, "outcome"));
        assert_eq!(pinned, format!("\"{outcome}\""), "{name}");
        let counted = outcome.starts_with("ok ");
        assert_eq!(pin.get("distinct").is_some(), counted, "{name}");
    }

    let (code, out, err) = listing(&["--fields"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let family = array(&out);
    let last = family[family.len() - CASES.len()..].iter();
    let last: Vec<String> = last
        .map(|case| match case {
            Value::Object(case) => json::text(member(case, "name"))
                .trim_matches('"')
                .to_owned(),
            other => panic!("a listed case is an object: {other:?}"),
        })
        .collect();
    assert_eq!(last, named());
}

#[test]
fn a_run_with_an_empty_log_credits_no_case_of_the_family() {
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    for (case, wanted, recipe) in [
        ("displaced-safety", completed, false),
        ("displaced-run-turned", completed, true),
        ("displaced-reach-witnessLateReturn", violation, false),
        ("displaced-no-end-foreign-lost-remove", violation, true),
        ("displaced-mutant-page-unread-at-the-load", violation, true),
    ] {
        let (run, argv) = run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let argv = argv.expect("the tool starts Quint");
        assert_eq!(
            argv.ends_with(&["--step".into(), "recipe".into()]),
            recipe,
            "{case}: {argv:?}"
        );
    }
    let (run, argv) = run(SILENT, "displaced-typecheck");
    assert_eq!((run.code, run.err.as_str()), (Some(0), ""));
    assert_eq!(argv, Some(vec!["typecheck".into(), "displaced.qnt".into()]));
}
