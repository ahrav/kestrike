#![cfg(target_os = "linux")]

//! The `shell` cases start the built tool `quint-check` over the `quint` stand-in shared with the `starting`
//! cases. The stand-in exits at once, so the cases check the arguments `quint-check` passes to `quint` and
//! the files `quint-check` writes.

use std::fs;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::quint_check::tree;
use crate::quint_endbind_cli::{listed_as_registered, verify};
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{RECIPE, SILENT, listing, run};

const MUTANT: &str = "shell-mutant-stop-skips-the-waiters";

fn model() -> String {
    fs::read_to_string(tree().join("quint/shell.qnt")).expect("the model reads")
}

#[test]
fn the_typecheck_passes_its_command_over_the_copied_model_and_records_the_family_s_constant() {
    let (run, argv) = run(SILENT, "shell-typecheck");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        "Evidence: {dir}/out\nRUN  shell-typecheck\nPASS shell-typecheck\nAll 1 expected outcomes \
         verified.\n"
    );
    assert_eq!(run.err, "");
    assert_eq!(
        argv.as_deref(),
        Some(&["typecheck".to_owned(), "shell.qnt".to_owned()][..])
    );
    assert_eq!(run.files["out/shell-typecheck/shell.qnt"], model());
    let Ok(Value::Object(record)) = json::parse_unique(&run.files["out/results.json"]) else {
        panic!("the record is an object");
    };
    assert_eq!(json::text(member(&record, "complete")), "true");
    let Value::Array(results) = member(&record, "results") else {
        panic!("the record holds its results");
    };
    let [Value::Object(result)] = &results[..] else {
        panic!("one case ran: {results:?}");
    };
    assert_eq!(json::text(member(result, "constants")), r#"{"BOUND":"24"}"#);
    let Value::Object(inputs) = member(result, "inputs") else {
        panic!("the result holds its inputs");
    };
    let digest = format!("\"{}\"", hexdigest(model().as_bytes()));
    assert_eq!(json::text(member(inputs, "shell.qnt")), digest);
}

#[test]
fn the_mutant_checks_one_changed_line_of_the_model_under_its_invariant_and_recipe() {
    let (run, argv) = run(SILENT, MUTANT);
    assert_eq!(run.code, Some(1), "{run:?}");
    assert_eq!(
        run.err,
        format!("quint-check: {MUTANT}: expected 'Error: Invariant q_inv is violated.' (exit 0)\n")
    );
    assert_eq!(
        argv,
        Some(verify("shell", MUTANT, "noWaiterAfterStop", &RECIPE))
    );
    let tracked = model();
    let checked = &run.files[&format!("out/{MUTANT}/shell.qnt")];
    let changed: Vec<(&str, &str)> = (tracked.lines().zip(checked.lines()))
        .filter(|(tracked, checked)| tracked != checked)
        .collect();
    assert_eq!(tracked.lines().count(), checked.lines().count());
    let [(was, is)] = changed[..] else {
        panic!("one changed line: {changed:?}");
    };
    assert_eq!(
        was.trim_start(),
        "if (s.holds != NO) ended(closed, s.holds, outcome) else closed"
    );
    assert_eq!(
        is.trim_start(),
        "if (s.holds != NO and not(CALLERS.exists(c => waits(s, c)))) ended(closed, s.holds, outcome) \
         else closed"
    );
    let recipe = &run.files[&format!("out/{MUTANT}/case.qnt")];
    assert!(
        recipe.contains("import shell(BOUND = 4).*") && recipe.contains("settle(true)"),
        "{recipe}"
    );

    let (safety, argv) = self::run(SILENT, "shell-safety");
    assert_eq!(argv, Some(verify("shell", "shell-safety", "safety", &[])));
    assert_eq!(safety.files["out/shell-safety/shell.qnt"], tracked);
    // The search covers every schedule to its end only at the family's bound: under a smaller one it ends
    // at the bound, at the depth the judge takes for the longest schedule's.
    let instance = &safety.files["out/shell-safety/case.qnt"];
    assert!(
        instance.contains("import shell(BOUND = 24).*"),
        "{instance}"
    );
}

/// An `unreached` violation confirms that the case's witness is reachable.
const CASES: [(&str, &str); 19] = [
    ("shell-typecheck", "ok"),
    ("shell-safety", "ok safety"),
    ("shell-reach-witnessTaken", "violation unreached"),
    ("shell-reach-witnessBusy", "violation unreached"),
    ("shell-reach-witnessRefusedStopped", "violation unreached"),
    ("shell-reach-witnessRefusedContained", "violation unreached"),
    ("shell-reach-witnessComplete", "violation unreached"),
    ("shell-reach-witnessDropped", "violation unreached"),
    ("shell-reach-witnessExpiredParked", "violation unreached"),
    ("shell-reach-witnessExpiredEnded", "violation unreached"),
    ("shell-reach-witnessStopped", "violation unreached"),
    ("shell-reach-witnessUnproven", "violation unreached"),
    ("shell-reach-witnessContained", "violation unreached"),
    ("shell-reach-witnessContainedStalled", "violation unreached"),
    ("shell-reach-witnessHeld", "violation unreached"),
    (
        "shell-reach-witnessAnsweredContained",
        "violation unreached",
    ),
    (
        "shell-reach-witnessReadBehindContainment",
        "violation unreached",
    ),
    ("shell-reach-witnessAllComplete", "violation unreached"),
    (
        "shell-mutant-stop-skips-the-waiters",
        "violation noWaiterAfterStop",
    ),
];

#[test]
fn the_tool_lists_each_case_of_the_family_with_the_outcome_its_design_and_the_registry_give() {
    listed_as_registered("shell", &CASES, "displaced-", Some("following-typecheck"));
}

#[test]
fn the_tool_declares_the_safety_search_s_depth_and_the_mutant_s_recipe_and_replacement() {
    let (code, out, err) = listing(&["--case", "shell-safety", "--case", MUTANT]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(listed)) = json::parse_unique(&out) else {
        panic!("the listing is an array");
    };
    let [Value::Object(safety), Value::Object(mutant)] = &listed[..] else {
        panic!("two cases are listed: {listed:?}");
    };
    let held = |case: &Object, keys: &[&str]| {
        let members: Vec<String> = keys
            .iter()
            .map(|key| json::text(member(case, key)))
            .collect();
        members.join(" ")
    };
    assert_eq!(held(safety, &["settings", "depth", "recipe"]), "{} 24 []");
    assert_eq!(
        held(mutant, &["settings", "trace", "recipe"]),
        r#"{"BOUND":"4"} null ["submit(0)","close","leave","settle(true)"]"#
    );
    assert_eq!(
        held(mutant, &["extra", "mutations"]),
        r#""" [["if (s.holds != NO) ended(closed","if (s.holds != NO and not(CALLERS.exists(c => waits(s, c)))) ended(closed"]]"#
    );
}
