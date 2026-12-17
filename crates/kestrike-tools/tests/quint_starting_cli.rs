#![cfg(target_os = "linux")]

//! The command-level cases of the Quint family `starting`. The family was added behind the departure of the
//! Python runner, so no recording of that runner holds its command line: these cases start the built tool
//! `quint-check` on the family's cases over stand-ins for `quint`, and state what the tool starts, prints and
//! leaves in its own words. A stand-in ends at once, so no case here checks the model: the lane's run of the
//! family does.

use std::fs;
use std::os::unix::process::CommandExt;
use std::process::Stdio;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::quint_check::{Outcome, ended, scratch, tool, tree};
use crate::restart::waitable;

/// The Quint stand-in that ends each command at once with an empty log, after it writes its arguments to
/// `argv` beside itself.
const SILENT: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\necho \"$@\" > \"${0%/*}/argv\"\nexit 0\n";
/// The Quint stand-in whose every command fails.
const FAILS: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nexit 1\n";

/// What one run of `case` over the stand-in `quint` left, and the arguments the stand-in's last command
/// took, if it wrote them.
fn run(quint: &str, case: &str) -> (Outcome, Option<String>) {
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let dir = scratch(quint);
    let mut searched = dir.0.join("bin").into_os_string();
    searched.push(":");
    searched.push(std::env::var_os("PATH").unwrap_or_default());
    let mut command = tool(&tree());
    command
        .arg("--quint")
        .arg(dir.0.join("quint"))
        .args(["--workers", "1", "--case", case, "--output"])
        .arg(dir.0.join("out"))
        .current_dir(&dir.0)
        .env("PATH", searched)
        .env("LC_ALL", "C.UTF-8")
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
        .env_remove("QUINT_HOST_RUN")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().expect("the run starts");
    let outcome = ended(child, &dir.0);
    let argv = fs::read_to_string(dir.0.join("argv")).ok();
    (outcome, argv)
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the record holds {key}"))
}

fn model() -> String {
    fs::read_to_string(tree().join("quint/starting.qnt")).expect("the model reads")
}

/// The family's typecheck case over a stand-in that passes: the tool starts `quint typecheck` on the model's
/// copy, prints the case's pass and exits 0, and its record holds the case as complete, with the constant the
/// family's cases instantiate the model at and the digest of the tracked model as its input. Over a stand-in
/// that fails, the tool refuses the case by its own sentence and exits 1.
#[test]
fn the_tool_runs_the_family_s_typecheck_case_and_refuses_a_model_that_does_not_typecheck() {
    let (run, argv) = self::run(SILENT, "starting-typecheck");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        run.out,
        "Evidence: {dir}/out\nRUN  starting-typecheck\nPASS starting-typecheck\nAll 1 expected outcomes \
         verified.\n"
    );
    assert_eq!(run.err, "");
    assert_eq!(argv.as_deref(), Some("typecheck starting.qnt\n"));
    assert_eq!(run.files["out/starting-typecheck/starting.qnt"], model());
    let Ok(Value::Object(record)) = json::parse_unique(&run.files["out/results.json"]) else {
        panic!("the record is an object");
    };
    let text = |value: &Value| json::text(value);
    assert_eq!(text(member(&record, "complete")), "true");
    let Value::Array(results) = member(&record, "results") else {
        panic!("the record holds its results");
    };
    let [Value::Object(result)] = &results[..] else {
        panic!("one case ran: {results:?}");
    };
    assert_eq!(text(member(result, "case")), r#""starting-typecheck""#);
    assert_eq!(text(member(result, "expected")), r#""ok""#);
    assert_eq!(text(member(result, "constants")), r#"{"BOUND":"16"}"#);
    let Value::Object(inputs) = member(result, "inputs") else {
        panic!("the result holds its inputs");
    };
    let digest = format!("\"{}\"", hexdigest(model().as_bytes()));
    assert_eq!(text(member(inputs, "starting.qnt")), digest);

    let (refused, _) = self::run(FAILS, "starting-typecheck");
    assert_eq!(refused.code, Some(1), "{refused:?}");
    assert_eq!(
        refused.out,
        "Evidence: {dir}/out\nRUN  starting-typecheck\n"
    );
    assert_eq!(
        refused.err,
        "quint-check: starting-typecheck: the model does not typecheck\n"
    );
}

/// A run whose log holds no violation credits no mutant and no witness of the family, and one whose log holds
/// no completed check credits neither its safety case nor a directed run: over the stand-in that ends at once
/// the tool refuses each by its own sentence and exits 1.
#[test]
fn a_run_with_an_empty_log_is_refused_for_the_family_s_mutant_witness_safety_and_directed_cases() {
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    for (case, wanted) in [
        ("starting-mutant-hand-over-after-start", violation),
        ("starting-reach-witnessRestartBehindKill", violation),
        ("starting-safety", completed),
        ("starting-run-kill-restart", completed),
    ] {
        let (run, _) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.out, format!("Evidence: {{dir}}/out\nRUN  {case}\n"));
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
    }
}

/// The command and the model of the family's mutant `starting-mutant-hand-over-after-start`. The tool starts
/// `quint verify` on the case's module with the TLC backend, the invariant `finalNeverReplacesSuccessor` and
/// the case's recipe as the step. The model it checks is the tracked model with one line changed, the one
/// that decides whether a tick starts an incarnation: the mutant's line also starts one while a hand-over is
/// open. The safety case checks the tracked model as it stands, under the invariant `safety`.
#[test]
fn the_family_s_mutant_checks_one_changed_line_of_the_model_under_its_invariant_and_recipe() {
    let (run, argv) = self::run(SILENT, "starting-mutant-hand-over-after-start");
    let argv = argv.expect("the stand-in ran");
    let words: Vec<&str> = argv.split_whitespace().collect();
    assert_eq!(words[..4], ["verify", "case.qnt", "--main", "startingCase"]);
    let behind = |flag: &str| {
        let at = words.iter().position(|word| *word == flag);
        at.and_then(|at| words.get(at + 1)).copied()
    };
    assert_eq!(behind("--backend"), Some("tlc"));
    assert_eq!(behind("--invariant"), Some("finalNeverReplacesSuccessor"));
    assert_eq!(behind("--step"), Some("recipe"));
    let tracked = model();
    let checked = &run.files["out/starting-mutant-hand-over-after-start/starting.qnt"];
    let changed: Vec<(&str, &str)> = (tracked.lines().zip(checked.lines()))
        .filter(|(tracked, checked)| tracked != checked)
        .collect();
    assert_eq!(tracked.lines().count(), checked.lines().count());
    let [(was, is)] = changed[..] else {
        panic!("one changed line: {changed:?}");
    };
    assert!(
        was.contains("val due = ") && !was.contains("HandingOver"),
        "{was}"
    );
    assert!(
        is.contains("val due = ") && is.contains(r#"st.sup == "HandingOver""#),
        "{is}"
    );
    let recipe = &run.files["out/starting-mutant-hand-over-after-start/case.qnt"];
    assert!(
        recipe.contains("handOver(true)") && recipe.contains("leave(false)"),
        "{recipe}"
    );

    let (safety, argv) = self::run(SILENT, "starting-safety");
    let argv = argv.expect("the stand-in ran");
    let words: Vec<&str> = argv.split_whitespace().collect();
    let invariant = words.iter().position(|word| *word == "--invariant");
    assert_eq!(invariant.and_then(|at| words.get(at + 1)), Some(&"safety"));
    assert_eq!(safety.files["out/starting-safety/starting.qnt"], tracked);
}
