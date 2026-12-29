#![cfg(target_os = "linux")]

//! The command-level cases of the Quint family `starting`. The family was added behind the departure of the
//! Python runner, so no recording of that runner holds its command line: these cases start the built tool
//! `quint-check` on the family's cases over stand-ins for `quint`, and state what the tool starts, prints and
//! leaves in its own words. A stand-in ends at once, so no case here checks the model: the lane's run of the
//! family does.

use std::fs;
use std::process::Stdio;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::quint_check::{Outcome, ended, scratch, start, tool, tree};
use crate::quint_family_cli::member;
use crate::restart::{bounded, executable};

/// The Quint stand-in that ends each command at once with an empty log, after it writes its arguments to
/// `argv` beside itself, each followed by a NUL byte.
pub(super) const SILENT: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nprintf '%s\\0' \"$@\" > \"${0%/*}/argv\"\nexit 0\n";
/// The Quint stand-in whose every command fails.
const FAILS: &str = "#!/bin/sh\n[ \"$1\" != --version ] || exec echo 0.33.0\nexit 1\n";
/// The Git stand-in that answers the two reads of the tool's heading, the head's revision and the changed
/// files, and fails every other command, so no run here reads the checkout through the host's Git.
const GIT: &str =
    "#!/bin/sh\ncase \"$3\" in\nshow-ref) printf '%040d\\n' 1;;\nstatus) ;;\n*) exit 9;;\nesac\n";

/// What one run of `case` over the stand-in `quint` left, and the arguments the stand-in's last command
/// took, if it wrote them, each as [`stated`] gives it.
pub(super) fn run(quint: &str, case: &str) -> (Outcome, Option<Vec<String>>) {
    let dir = scratch(quint);
    executable(&dir.0.join("bin/git"), GIT);
    let mut command = tool(&tree());
    command
        .env("LC_ALL", "C.UTF-8")
        .env_remove("GITHUB_RUN_ID")
        .env_remove("GITHUB_RUN_ATTEMPT")
        .env_remove("QUINT_HOST_RUN");
    let outcome = ended(start(command, &dir.0, "1", case), &dir.0);
    let argv = fs::read_to_string(dir.0.join("argv")).ok();
    let place = dir.0.to_str().expect("the scratch path is text");
    let words = |recorded: &str| -> Vec<String> {
        let words = arguments(recorded).into_iter();
        words.map(|word| stated(&word, place)).collect()
    };
    (outcome, argv.as_deref().map(words))
}

/// The arguments of one recorded command: each ends in a NUL byte, so an argument keeps its spaces and two
/// arguments never read as one.
fn arguments(recorded: &str) -> Vec<String> {
    recorded.split_terminator('\0').map(str::to_owned).collect()
}

/// One recorded argument as the cases state it: the run's scratch directory `place` reads `{dir}`, and
/// the endpoint of a port number, which each run takes for itself, reads `127.0.0.1:{port}`.
fn stated(word: &str, place: &str) -> String {
    let word = word.replace(place, "{dir}");
    match word.strip_prefix("127.0.0.1:").map(str::parse::<u16>) {
        Some(Ok(_)) => "127.0.0.1:{port}".to_owned(),
        _ => word,
    }
}

/// The whole argument list of the family's `quint verify` command for `case`, as [`stated`] gives a
/// recorded one: the case's module and endpoint, the TLC backend with the configuration of the case's
/// directory, `invariant`, and `step`, which is `--step recipe` for a case with a recipe and empty for any
/// other.
fn verify(case: &str, invariant: &str, step: &[&str]) -> Vec<String> {
    verify_in("startingCase", case, invariant, step)
}

pub(super) fn verify_in(main: &str, case: &str, invariant: &str, step: &[&str]) -> Vec<String> {
    let config = format!("{{dir}}/out/{case}/tlc.json");
    let words = [
        "verify",
        "case.qnt",
        "--main",
        main,
        "--server-endpoint",
        "127.0.0.1:{port}",
        "--backend",
        "tlc",
        "--tlc-config",
        config.as_str(),
        "--invariant",
        invariant,
    ];
    let words = words.iter().chain(step);
    words.map(|word| (*word).to_owned()).collect()
}

/// The step of a case that follows a recipe.
pub(super) const RECIPE: [&str; 2] = ["--step", "recipe"];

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
    assert_eq!(
        argv.as_deref(),
        Some(&["typecheck".to_owned(), "starting.qnt".to_owned()][..])
    );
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
/// the tool refuses each by its own sentence and exits 1. Each run starts one command, whose whole argument
/// list is the `quint verify` of the case's own invariant, with the recipe as its step for the mutant and the
/// directed run and no step for the witness and the safety case.
#[test]
fn a_run_with_an_empty_log_is_refused_for_the_family_s_mutant_witness_safety_and_directed_cases() {
    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let mutant = "finalNeverReplacesSuccessor";
    for (case, wanted, invariant, recipe) in [
        (
            "starting-mutant-hand-over-after-start",
            violation,
            mutant,
            true,
        ),
        (
            "starting-reach-witnessRestartBehindKill",
            violation,
            "unreached",
            false,
        ),
        ("starting-safety", completed, "safety", false),
        ("starting-run-kill-restart", completed, "runSafety", true),
    ] {
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.out, format!("Evidence: {{dir}}/out\nRUN  {case}\n"));
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        let step = if recipe { &RECIPE[..] } else { &[] };
        assert_eq!(argv, Some(verify(case, invariant, step)), "{case}");
    }
}

/// The command and the model of the family's mutant `starting-mutant-hand-over-after-start`. The tool starts
/// `quint verify` on the case's module with the TLC backend, the invariant `finalNeverReplacesSuccessor` and
/// the case's recipe as the step, and with no other argument. The model it checks is the tracked model with
/// one line changed, the one that decides whether a tick starts an incarnation: the mutant's line also starts
/// one while a hand-over is open. The safety case checks the tracked model as it stands, under the invariant
/// `safety` and no step.
#[test]
fn the_family_s_mutant_checks_one_changed_line_of_the_model_under_its_invariant_and_recipe() {
    let case = "starting-mutant-hand-over-after-start";
    let (run, argv) = self::run(SILENT, case);
    let command = verify(case, "finalNeverReplacesSuccessor", &RECIPE);
    assert_eq!(argv, Some(command));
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
    assert_eq!(argv, Some(verify("starting-safety", "safety", &[])));
    assert_eq!(safety.files["out/starting-safety/starting.qnt"], tracked);
}

/// A recorded command whose option and value stand in one argument is not the command with the two apart:
/// the stand-in's record keeps each argument whole. A record is compared as its whole list, so one that
/// holds a second step behind the first, or lacks the TLC configuration, is not the mutant's command.
#[test]
fn a_recorded_command_keeps_an_option_and_its_value_as_the_two_arguments_they_are() {
    let apart = arguments("verify\0case.qnt\0--main\0startingCase\0");
    assert_eq!(apart, ["verify", "case.qnt", "--main", "startingCase"]);
    let joined = arguments("verify\0case.qnt\0--main startingCase\0--backend\0tlc\0");
    let whole = [
        "verify",
        "case.qnt",
        "--main startingCase",
        "--backend",
        "tlc",
    ];
    assert_eq!(joined, whole);
    assert_eq!(arguments("a b\0\0c\0"), ["a b", "", "c"]);
    assert_eq!(
        stated("/scratch/run/out/case/tlc.json", "/scratch/run"),
        "{dir}/out/case/tlc.json"
    );
    assert_eq!(
        stated("127.0.0.1:50123", "/scratch/run"),
        "127.0.0.1:{port}"
    );
    assert_eq!(stated("127.0.0.1:None", "/scratch/run"), "127.0.0.1:None");
    let case = "starting-mutant-hand-over-after-start";
    let command = verify(case, "finalNeverReplacesSuccessor", &RECIPE);
    let recorded = |words: &[String]| {
        let record: String = words.iter().map(|word| format!("{word}\0")).collect();
        arguments(&record)
    };
    assert_eq!(recorded(&command), command);
    let mut twice = command.clone();
    twice.extend(["--step".to_owned(), "other".to_owned()]);
    assert_ne!(recorded(&twice), command);
    let at = command.iter().position(|word| word == "--tlc-config");
    let at = at.expect("the command names the TLC configuration");
    let mut without = command.clone();
    without.drain(at..at + 2);
    assert_ne!(recorded(&without), command);
}

/// `CASES` records each case's expected outcome in the family's declaration order. An `unreached`
/// violation confirms that a witness is reachable. A `runWitness` violation in a `-reached` case
/// confirms that the directed run reaches its end.
const CASES: [(&str, &str); 34] = [
    ("starting-typecheck", "ok"),
    ("starting-safety", "ok safety"),
    ("starting-reach-witnessFirstStart", "violation unreached"),
    ("starting-reach-witnessZeroTick", "violation unreached"),
    ("starting-reach-witnessWake", "violation unreached"),
    ("starting-reach-witnessTickKeeps", "violation unreached"),
    ("starting-reach-witnessAnnounced", "violation unreached"),
    ("starting-reach-witnessServed", "violation unreached"),
    ("starting-reach-witnessTaken", "violation unreached"),
    ("starting-reach-witnessKilled", "violation unreached"),
    ("starting-reach-witnessLeftPublished", "violation unreached"),
    (
        "starting-reach-witnessLeftUnpublished",
        "violation unreached",
    ),
    ("starting-reach-witnessAccepted", "violation unreached"),
    ("starting-reach-witnessRetried", "violation unreached"),
    ("starting-reach-witnessAbandoned", "violation unreached"),
    (
        "starting-reach-witnessRestartBehindKill",
        "violation unreached",
    ),
    (
        "starting-reach-witnessStartingBehindHandOver",
        "violation unreached",
    ),
    (
        "starting-reach-witnessUntakenReplaced",
        "violation unreached",
    ),
    ("starting-reach-witnessForwarded", "violation unreached"),
    ("starting-reach-witnessStopKeeps", "violation unreached"),
    ("starting-reach-witnessStoppedAtOnce", "violation unreached"),
    (
        "starting-reach-witnessStoppedBehindKill",
        "violation unreached",
    ),
    (
        "starting-reach-witnessStoppedBehindLeave",
        "violation unreached",
    ),
    ("starting-run-kill-restart", "ok runSafety"),
    ("starting-run-kill-restart-reached", "violation runWitness"),
    ("starting-run-hand-over-then-start", "ok runSafety"),
    (
        "starting-run-hand-over-then-start-reached",
        "violation runWitness",
    ),
    ("starting-run-abandoned-hand-over", "ok runSafety"),
    (
        "starting-run-abandoned-hand-over-reached",
        "violation runWitness",
    ),
    (
        "starting-mutant-hand-over-after-start",
        "violation finalNeverReplacesSuccessor",
    ),
    (
        "starting-mutant-final-status-taken-late",
        "violation takenInOrder",
    ),
    (
        "starting-mutant-start-over-a-running-incarnation",
        "violation oneAtATime",
    ),
    (
        "starting-mutant-serve-before-starting",
        "violation startingFirst",
    ),
    (
        "starting-mutant-leave-before-starting",
        "violation startingFirst",
    ),
];

pub(super) fn listing(operands: &[&str]) -> (Option<i32>, String, String) {
    let mut command = tool(&tree());
    command.arg("cases").args(operands).stdin(Stdio::null());
    let ended = bounded(command, Duration::from_secs(300));
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (ended.status.code(), text(ended.stdout), text(ended.stderr))
}

pub(super) fn declared(case: &Object) -> String {
    let word = |key: &str| match member(case, key) {
        Value::String(text) => text.to_string(),
        other => panic!("{key} is a text: {other:?}"),
    };
    if word("command") == "tlc" {
        let property = match member(case, "invariant") {
            Value::Null => "temporal",
            _ => "invariant",
        };
        format!("{} {}", word("expected"), word(property))
    } else {
        word("expected")
    }
}

/// The built tool lists the 34 cases of [`CASES`] in order, each with its outcome, and the registry pins
/// that outcome. The registry's `starting-` names match the names in [`CASES`]. The registry pins state
/// counts for the four passing model checks. In the full listing, the family and the `starting-` prefix
/// select the same 34 cases.
#[test]
fn the_tool_lists_each_case_of_the_family_with_the_outcome_its_design_and_the_registry_give() {
    listed_as("starting", &CASES);
}

/// `listed_as` compares the built tool's listing of `family` and the registry with `cases`, each a case's
/// name and outcome in slice order.
pub(super) fn listed_as(family: &str, cases: &[(&str, &str)]) {
    let pairs: Vec<&str> = (cases.iter())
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
    assert_eq!(listed.len(), cases.len());
    let quoted_family = format!("\"{family}\"");
    for (case, &(name, outcome)) in listed.iter().zip(cases) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        assert_eq!(json::text(member(case, "family")), quoted_family, "{name}");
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
    let prefix = format!("{family}-");
    let prefixed = |name: &&str| name.starts_with(&prefix);
    let named: Vec<&str> = cases.iter().map(|(name, _)| *name).collect();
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
    let own: Vec<String> = (fields.iter())
        .filter_map(|case| match case {
            Value::Object(case) => Some(case),
            _ => None,
        })
        .filter(|case| {
            let name = json::text(member(case, "name"));
            name.starts_with(&format!("\"{prefix}"))
                || json::text(member(case, "family")) == quoted_family
        })
        .map(|case| json::text(member(case, "name")))
        .collect();
    let quoted: Vec<String> = named.iter().map(|name| format!("\"{name}\"")).collect();
    assert_eq!(own, quoted);

    let absent = format!("{family}-absent");
    let (code, out, err) = listing(&["--case", named[0], "--case", &absent]);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(
        err,
        format!("quint-check: error: unknown cases: ['{absent}']\n")
    );
}

/// What the family declares for each directed run and each mutant, stated here apart from the family's
/// tables and written from the tool's own listing, since no other runner recorded this family. A row is the
/// case's name, then its settings, its trace length and its recipe, then its added text and its
/// replacements, each as the listing prints the member.
#[rustfmt::skip]
const DECLARED: [(&str, &str, &str); 11] = [
    (
        "starting-run-kill-restart",
        r#"{"BOUND":"9"} null ["tick(1)","announce","take","serve","kill","tick(0)","tick(1)","announce","take"]"#,
        r#""  val runSafety = safety and (turn == 9 implies (witnessRestartBehindKill and st.child == 2 and st.cell == NONE))\n" []"#,
    ),
    (
        "starting-run-kill-restart-reached",
        r#"{"BOUND":"9"} 10 ["tick(1)","announce","take","serve","kill","tick(0)","tick(1)","announce","take"]"#,
        r#""  val runWitness = not(turn == 9 and (witnessRestartBehindKill and st.child == 2 and st.cell == NONE))\n" []"#,
    ),
    (
        "starting-run-hand-over-then-start",
        r#"{"BOUND":"10"} null ["tick(1)","announce","take","leave(false)","handOver(false)","handOver(true)","take","tick(1)","announce","take"]"#,
        r#""  val runSafety = safety and (turn == 10 implies (st.sup == \"Running\" and st.behind == \"leave\" and st.agent == {inc: 2, phase: \"Starting\"}))\n" []"#,
    ),
    (
        "starting-run-hand-over-then-start-reached",
        r#"{"BOUND":"10"} 11 ["tick(1)","announce","take","leave(false)","handOver(false)","handOver(true)","take","tick(1)","announce","take"]"#,
        r#""  val runWitness = not(turn == 10 and (st.sup == \"Running\" and st.behind == \"leave\" and st.agent == {inc: 2, phase: \"Starting\"}))\n" []"#,
    ),
    (
        "starting-run-abandoned-hand-over",
        r#"{"BOUND":"8"} null ["tick(1)","announce","leave(false)","tick(1)","handOver(false)","handOver(false)","tick(0)","announce"]"#,
        r#""  val runSafety = safety and (turn == 8 implies (witnessUntakenReplaced and st.cell == {inc: 2, phase: \"Starting\"} and not(st.replaced)))\n" []"#,
    ),
    (
        "starting-run-abandoned-hand-over-reached",
        r#"{"BOUND":"8"} 9 ["tick(1)","announce","leave(false)","tick(1)","handOver(false)","handOver(false)","tick(0)","announce"]"#,
        r#""  val runWitness = not(turn == 8 and (witnessUntakenReplaced and st.cell == {inc: 2, phase: \"Starting\"} and not(st.replaced)))\n" []"#,
    ),
    (
        "starting-mutant-hand-over-after-start",
        r#"{"BOUND":"6"} null ["tick(1)","announce","leave(false)","tick(1)","announce","handOver(true)"]"#,
        r#""" [["val due = st.sup == \"Idle\" or (st.sup == \"Backoff\" and now >= st.until)","val due = st.sup == \"Idle\" or ((st.sup == \"Backoff\" or st.sup == \"HandingOver\") and now >= st.until)"]]"#,
    ),
    (
        "starting-mutant-final-status-taken-late",
        r#"{"BOUND":"8"} null ["tick(1)","announce","leave(false)","tick(1)","announce","take","handOver(true)","take"]"#,
        r#""" [["val due = st.sup == \"Idle\" or (st.sup == \"Backoff\" and now >= st.until)","val due = st.sup == \"Idle\" or ((st.sup == \"Backoff\" or st.sup == \"HandingOver\") and now >= st.until)"]]"#,
    ),
    (
        "starting-mutant-start-over-a-running-incarnation",
        r#"{"BOUND":"2"} null ["tick(1)","tick(1)"]"#,
        r#""" [["val due = st.sup == \"Idle\" or (st.sup == \"Backoff\" and now >= st.until)","val due = st.sup == \"Idle\" or st.sup == \"Running\" or (st.sup == \"Backoff\" and now >= st.until)"]]"#,
    ),
    (
        "starting-mutant-serve-before-starting",
        r#"{"BOUND":"2"} null ["tick(1)","serve"]"#,
        r#""" [["action serve = all {counted, alive, st.announced,","action serve = all {counted, alive,"]]"#,
    ),
    (
        "starting-mutant-leave-before-starting",
        r#"{"BOUND":"2"} null ["tick(1)","leave(true)"]"#,
        r#""" [["    all {counted, alive, st.announced,\n      st' = if (st.sup == \"Stopping\") {...left,","    all {counted, alive,\n      st' = if (st.sup == \"Stopping\") {...left,"]]"#,
    ),
];

/// The built tool declares each directed run with the recipe and the end predicate of [`DECLARED`], and each
/// mutant with its recipe and its one replacement of the model's text: a run whose predicate is cut, or a
/// mutant whose recipe or replacement moves, differs from its row here.
#[test]
fn the_tool_declares_each_directed_run_and_each_mutant_as_stated_here() {
    let pairs: Vec<&str> = (DECLARED.iter())
        .flat_map(|(name, _, _)| ["--case", *name])
        .collect();
    let (code, out, err) = listing(&pairs);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(listed)) = json::parse_unique(&out) else {
        panic!("the listing is an array");
    };
    assert_eq!(listed.len(), DECLARED.len());
    for (case, (name, shape, text)) in listed.iter().zip(DECLARED) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        let held = |keys: &[&str]| {
            let members: Vec<String> = keys
                .iter()
                .map(|key| json::text(member(case, key)))
                .collect();
            members.join(" ")
        };
        assert_eq!(held(&["settings", "trace", "recipe"]), shape, "{name}");
        assert_eq!(held(&["extra", "mutations"]), text, "{name}");
    }
    let directed = |(name, _): &&(&str, &str)| name.contains("-run-") || name.contains("-mutant-");
    let wanted: Vec<&str> = CASES
        .iter()
        .filter(directed)
        .map(|(name, _)| *name)
        .collect();
    let stated: Vec<&str> = DECLARED.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(stated, wanted);
}
