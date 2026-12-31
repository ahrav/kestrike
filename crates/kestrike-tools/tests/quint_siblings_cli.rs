#![cfg(target_os = "linux")]

//! These tests run `quint-check` on `siblings` cases using a `quint` stand-in that exits silently.

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_endbind_cli::changed_lines;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run, verify_in};

fn verify(case: &str, invariant: &str, step: &[&str]) -> Vec<String> {
    verify_in("siblingsCase", case, invariant, step)
}

fn model() -> String {
    fs::read_to_string(tree().join("quint/siblings.qnt")).expect("the model reads")
}

const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
const COMPLETED: &str = "expected a completed check without violation (exit 0)";

/// The second field of a row is the diagnostic `quint-check` emits when `quint` exits successfully with an
/// empty log.
#[rustfmt::skip]
const KINDS: [(&str, &str, &str, bool, &str, bool); 5] = [
    ("siblings-safety", COMPLETED, "safety", false, "16", false),
    ("siblings-reach-witnessKept", VIOLATION, "unreached", false, "16", false),
    ("siblings-run-restart-beside-sibling", COMPLETED, "runSafety", true, "11", false),
    ("siblings-run-restart-beside-sibling-reached", VIOLATION, "runWitness", true, "11", false),
    ("siblings-mutant-start-ahead-of-the-drain", VIOLATION, "tenuresLandInOrder", true, "6", true),
];

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_invariant_bound_and_model() {
    let (run, argv) = self::run(SILENT, "siblings-typecheck");
    assert_eq!(run.code, Some(0), "{run:?}");
    let passed = "Evidence: {dir}/out\nRUN  siblings-typecheck\nPASS siblings-typecheck\nAll 1 expected outcomes verified.\n";
    assert_eq!((run.out.as_str(), run.err.as_str()), (passed, ""));
    let typecheck = ["typecheck".to_owned(), "siblings.qnt".to_owned()];
    assert_eq!(argv.as_deref(), Some(&typecheck[..]));
    let tracked = model();
    assert_eq!(run.files["out/siblings-typecheck/siblings.qnt"], tracked);
    let Ok(Value::Object(record)) = json::parse_unique(&run.files["out/results.json"]) else {
        panic!("the record is an object");
    };
    let Value::Array(results) = member(&record, "results") else {
        panic!("the record holds its results");
    };
    let [Value::Object(result)] = &results[..] else {
        panic!("one case ran: {results:?}");
    };
    let constants = json::text(member(result, "constants"));
    assert_eq!(constants, r#"{"BOUND":"16"}"#);

    let recipe = ["--step", "recipe"];
    for (case, wanted, invariant, stepped, bound, mutant) in KINDS {
        let step = if stepped { &recipe[..] } else { &[] };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.out, format!("Evidence: {{dir}}/out\nRUN  {case}\n"));
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(argv, Some(verify(case, invariant, step)), "{case}");
        let instance = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import siblings(BOUND = {bound}).* from \"./siblings\"");
        assert!(instance.contains(&import), "{case}: {instance}");
        let changed = changed_lines(&tracked, &run.files[&format!("out/{case}/siblings.qnt")]);
        assert_eq!(changed.len(), usize::from(mutant), "{case}: {changed:?}");
    }
}

#[rustfmt::skip]
const CHANGES: [(&str, &str, &str); 10] = [
    ("siblings-mutant-start-ahead-of-the-drain", "drained(r), rng(r).tenure", "rng(r).tenure"),
    (
        "siblings-mutant-made-up-completion-counts",
        r#"val counts = kind == "success""#,
        r#"val counts = kind == "success" or kind == "madeup""#,
    ),
    (
        "siblings-mutant-posted-error-counts",
        r#"val counts = kind == "success""#,
        r#"val counts = kind == "success" or kind == "error""#,
    ),
    ("siblings-mutant-submit-on-the-other-range", "unit: r,", "unit: 1 - r,"),
    ("siblings-mutant-disable-spares-the-sibling", "noneServes, allGaveUp,", "allGaveUp,"),
    ("siblings-mutant-loss-stops-one-owner", "if (lost)", "if (lost and r == 0)"),
    ("siblings-mutant-disable-ahead-of-a-give-up", "noneServes, allGaveUp,", "noneServes,"),
    ("siblings-mutant-end-with-a-write-open", r#"st.ctrl == "disabled","#, "noneServes,"),
    ("siblings-mutant-disable-ahead-of-an-overdue-owner", r#" and rng(r).word != "overdue""#, ""),
    ("siblings-mutant-older-tenure-moves-the-word", "own == old.tenure", "own < old.tenure"),
];

#[test]
fn each_mutant_s_model_is_the_tracked_model_with_one_part_of_one_line_replaced() {
    let tracked = model();
    for (case, was, is) in CHANGES {
        let (run, _) = self::run(SILENT, case);
        let checked = &run.files[&format!("out/{case}/siblings.qnt")];
        let [(tracked_line, checked_line)] = changed_lines(&tracked, checked)[..] else {
            panic!("{case}: one changed line");
        };
        assert_eq!(
            tracked_line.matches(was).count(),
            1,
            "{case}: {tracked_line}"
        );
        assert_eq!(checked_line, tracked_line.replace(was, is), "{case}");
    }
}

const CASES: [(&str, &str); 28] = [
    ("siblings-typecheck", "ok"),
    ("siblings-safety", "ok safety"),
    (
        "siblings-reach-witnessRestartBesideSibling",
        "violation unreached",
    ),
    (
        "siblings-reach-witnessEndBehindUndrained",
        "violation unreached",
    ),
    (
        "siblings-reach-witnessTenuresBehindCut",
        "violation unreached",
    ),
    ("siblings-reach-witnessLossFindsBoth", "violation unreached"),
    ("siblings-reach-witnessKept", "violation unreached"),
    (
        "siblings-reach-witnessServesBehindOwnEnd",
        "violation unreached",
    ),
    ("siblings-run-restart-beside-sibling", "ok runSafety"),
    (
        "siblings-run-restart-beside-sibling-reached",
        "violation runWitness",
    ),
    ("siblings-run-undrained-ends-process", "ok runSafety"),
    (
        "siblings-run-undrained-ends-process-reached",
        "violation runWitness",
    ),
    ("siblings-run-kill-then-two-tenures", "ok runSafety"),
    (
        "siblings-run-kill-then-two-tenures-reached",
        "violation runWitness",
    ),
    ("siblings-run-loss-stops-both", "ok runSafety"),
    (
        "siblings-run-loss-stops-both-reached",
        "violation runWitness",
    ),
    ("siblings-run-stuck-owner-kept", "ok runSafety"),
    (
        "siblings-run-stuck-owner-kept-reached",
        "violation runWitness",
    ),
    (
        "siblings-mutant-start-ahead-of-the-drain",
        "violation tenuresLandInOrder",
    ),
    (
        "siblings-mutant-made-up-completion-counts",
        "violation tenuresLandInOrder",
    ),
    (
        "siblings-mutant-posted-error-counts",
        "violation tenuresLandInOrder",
    ),
    (
        "siblings-mutant-submit-on-the-other-range",
        "violation writesStayInRange",
    ),
    (
        "siblings-mutant-disable-spares-the-sibling",
        "violation resetEndsEveryTenure",
    ),
    (
        "siblings-mutant-loss-stops-one-owner",
        "violation lossReachesEvery",
    ),
    (
        "siblings-mutant-disable-ahead-of-a-give-up",
        "violation disableWaitsForEvery",
    ),
    (
        "siblings-mutant-end-with-a-write-open",
        "violation noEndWithOpenCommand",
    ),
    (
        "siblings-mutant-disable-ahead-of-an-overdue-owner",
        "violation disableWaitsForEvery",
    ),
    (
        "siblings-mutant-older-tenure-moves-the-word",
        "violation resetEndsEveryTenure",
    ),
];

#[test]
fn the_tool_lists_each_case_of_the_family_with_the_outcome_the_registry_pins() {
    let pairs: Vec<&str> = (CASES.iter())
        .flat_map(|(name, _)| ["--case", *name])
        .collect();
    let (code, out, err) = listing(&pairs);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(listed)) = json::parse_unique(&out) else {
        panic!("the listing is an array");
    };
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is an object");
    };
    let Value::Object(pins) = member(&registry, "cases") else {
        panic!("the registry holds its cases");
    };
    assert_eq!(listed.len(), CASES.len());
    for (case, (name, outcome)) in listed.iter().zip(CASES) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        let family = json::text(member(case, "family"));
        assert_eq!(family, r#""siblings""#, "{name}");
        assert_eq!(declared(case), outcome, "{name}");
        let Value::Object(pin) = member(pins, name) else {
            panic!("the registry pins {name}");
        };
        let pinned = format!("\"{outcome}\"");
        assert_eq!(json::text(member(pin, "outcome")), pinned, "{name}");
        let counted = outcome.starts_with("ok ");
        assert_eq!(pin.get("distinct").is_some(), counted, "{name}");
        assert_eq!(pin.len(), 1 + usize::from(counted), "{name}");
    }
    let prefixed = |name: &&str| name.starts_with("siblings-");
    let named: Vec<&str> = CASES.iter().map(|(name, _)| *name).collect();
    let pinned: Vec<&str> = pins.iter().filter_map(|(name, _)| name.to_str()).collect();
    let mut sorted = named.clone();
    sorted.sort_unstable();
    assert_eq!(
        pinned.into_iter().filter(prefixed).collect::<Vec<_>>(),
        sorted
    );
    let Value::Array(tests) = member(&registry, "tests") else {
        panic!("the registry holds its tests");
    };
    let tests = tests.iter().filter_map(|name| match name {
        Value::String(name) => name.to_str(),
        _ => None,
    });
    assert_eq!(tests.filter(prefixed).collect::<Vec<_>>(), named);

    let (code, out, err) = listing(&["--fields"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(fields)) = json::parse_unique(&out) else {
        panic!("the fields are an array");
    };
    let whole: Vec<(String, String)> = (fields.iter())
        .map(|case| match case {
            Value::Object(case) => {
                let word = |key| json::text(member(case, key)).trim_matches('"').to_owned();
                (word("name"), word("family"))
            }
            _ => panic!("a listed case is an object"),
        })
        .collect();
    let own =
        |(name, family): &(String, String)| name.starts_with("siblings-") || family == "siblings";
    let first = whole.iter().position(own);
    let first = first.expect("the listing holds the family");
    let listed: Vec<&str> = (whole[first..].iter())
        .take_while(|case| own(case))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(listed, named);
    assert_eq!(whole.iter().filter(|case| own(case)).count(), named.len());
    let ahead = &whole[first - 1].0;
    assert!(ahead.starts_with("starting-"), "{ahead}");

    let (code, out, err) = listing(&["--case", "siblings-typecheck", "--case", "siblings-replay"]);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(
        err,
        "quint-check: error: unknown cases: ['siblings-replay']\n"
    );
}
