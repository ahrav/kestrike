//! The capture tests check rows recorded by the script and the trace lengths `KILLS` gives. The document
//! holds the blob of `quint/capture_check.py`, `0d0722ba4fba35dbe2148fe94f7424e4bdfb6e74`, which the tests compare
//! with the frozen module's blob. The family declares two cases behind the script's rows, the replay and its control,
//! and the tests hold both to the committed traces they bind.

use std::path::Path;

use super::super::DISPATCH;
use super::super::forms_tests::{checkout_quint, probe_unbound_argv};
use super::super::keyops::tests::bound;
use super::super::recorded_tests::{control, retired};
use super::*;

const DOCUMENT: &str = include_str!("capture_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 19);
}

#[test]
fn the_recording_holds_in_a_tree_without_the_family_module_and_refuses_another_module_blob() {
    retired(DOCUMENT, FAMILY_NAME, 19);
}

#[test]
fn each_argv_takes_the_given_executable_directory_and_port_and_the_replay_s_names_its_test() {
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    let replay = replay();
    let argv = (FAMILY.argv)(&replay, "/opt/q".as_ref(), Path::new("/run/x"), None, None);
    assert_eq!(argv, Ok(forms::replay_argv(REPLAY_TEST)));
    assert!(REPLAY_TEST.starts_with("storage::capture_replay_tests::"));
}

fn replay() -> Case {
    let mut replays = replays().into_iter();
    let replay = replays.next().unwrap();
    assert_eq!(replay.fields().name, "capture-replay");
    assert_eq!(replays.count(), 1, "the replay's control follows it alone");
    replay
}

fn replays() -> Vec<Case> {
    let replays = cases(None).unwrap().into_iter();
    replays
        .filter(|case| case.fields().command == Command::Replay)
        .collect()
}

fn changed() -> Case {
    replays().pop().unwrap()
}

/// The control is the replay with one line of the model changed: it starts the replay's own command over the
/// checkout's model with that line alone in another text, behind the same binding of the committed traces.
#[test]
fn the_control_changes_one_line_of_the_staged_model_and_declares_the_first_trace_that_differs() {
    let control = changed();
    let f = control.fields();
    assert_eq!(f.name, "capture-replay-mutant-side-list-emptied");
    assert_eq!(f.expected, Expected::Violation);
    assert_eq!(f.invariant.as_deref(), Some(DECLARED));
    let argv = |case: &Case| {
        let quint = "/opt/q".as_ref();
        DISPATCH.command(case, quint, Path::new("/run/x"), None, None)
    };
    assert_eq!(argv(&control), argv(&replay()));
    let inputs = |case: &Case| DISPATCH.inputs(case, &checkout_quint()).unwrap();
    let (changed, kept) = (inputs(&control), inputs(&replay()));
    assert_eq!(changed[1], kept[1], "the instance");
    assert_eq!((&*changed[0].0, &*kept[0].0), (MODEL, MODEL));
    let pairs = changed[0].1.lines().zip(kept[0].1.lines());
    let differing: Vec<_> = pairs.filter(|(new, old)| new != old).collect();
    let line = ["Set()", "st.side"].map(|held| {
        format!(
            "        side:if (grown.size() > CAP) {held} else grown,abandoned:st.abandoned or grown.size() > CAP}}"
        )
    });
    assert_eq!(differing, [(&*line[0], &*line[1])]);
    assert_eq!(changed[0].1.lines().count(), kept[0].1.lines().count());
    bound(
        &control,
        ("reuse", FAMILY_NAME, MODEL),
        &["capture.qnt", "case.qnt"],
    );
}

/// A replay that declares a violation is a control in one form alone. Each departure from that form, a replacement that
/// changes nothing among them, a control that names a trace the family does not commit, and one of the name under which
/// another family declares the traces, gets no input text, no count of steps and no command.
#[test]
fn a_control_of_another_form_or_of_an_undeclared_trace_is_refused() {
    let clean = changed().fields().clone();
    let refused = |change: fn(&mut CaseFields)| {
        let mut fields = clean.clone();
        change(&mut fields);
        let case = Case::try_from(fields).unwrap();
        let refusal = DISPATCH.inputs(&case, &checkout_quint()).unwrap_err();
        assert_eq!(DISPATCH.replay_steps(&case), Err(refusal.clone()));
        let command = DISPATCH.command(&case, "/opt/q".as_ref(), Path::new("/run/x"), None, None);
        assert_eq!(command, Err(refusal.clone()));
        refusal.to_string()
    };
    let altered = "capture-replay-mutant-side-list-emptied: a replay of committed traces applies no mutation, recipe or extra text";
    let changes: [fn(&mut CaseFields); 8] = [
        |f| f.mutations.push(("CAP = 2".into(), "CAP = 3".into())),
        |f| f.mutations[0].1 = f.mutations[0].0.clone(),
        |f| f.recipe = vec!["start".into()],
        |f| f.extra = "  val more = true\n".into(),
        |f| f.trace = Some(Integer::from(11u64)),
        |f| f.invariant = Some("safety".into()),
        |f| f.invariant = Some("overflow: the committed trace is absent".into()),
        |f| f.expected = Expected::Ok,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        assert_eq!(refused(change), altered, "change {at}");
    }
    let unchanged = "capture-replay-mutant-side-list-emptied: a replay of committed traces shows no violation, depth or lasso";
    assert_eq!(refused(|f| f.mutations.clear()), unchanged);
    let named = |f: &mut CaseFields| {
        f.invariant = Some("cxT1: the committed trace differs from the model's".into());
    };
    assert_eq!(
        refused(named),
        "capture-replay-mutant-side-list-emptied: a regeneration's control names the trace cxT1, which its replay does not declare"
    );
    let reserved = |f: &mut CaseFields| {
        f.name = "detect-witness-replay".into();
        f.invariant =
            Some("ExhaustedThenSilent: the committed trace differs from the model's".into());
    };
    assert_eq!(
        refused(reserved),
        "detect-witness-replay: a replay of committed traces applies no mutation, recipe or extra text"
    );
}

/// The control's form on a replay of the joins, whose family stages its models as they stand, is refused ahead of a
/// run: a run of it would copy a model that no one staged.
#[test]
fn a_control_of_a_family_that_stages_no_changed_model_is_refused() {
    let source = checkout_quint();
    let name = "join-replay-capture-suffix";
    let loaded = DISPATCH.load_chosen(&source, &[name]).unwrap();
    let replay = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == name);
    let declared = DISPATCH.replay_traces(replay.unwrap()).unwrap().unwrap();
    let trace = declared.traces()[0].name();
    let control = CaseFields {
        expected: Expected::Violation,
        invariant: Some(format!(
            "{trace}: the committed trace differs from the model's"
        )),
        mutations: changed().fields().mutations.clone(),
        ..replay.unwrap().fields().clone()
    };
    let control = Case::try_from(control).unwrap();
    let refusal = Refusal(format!(
        "{name}: a replay of committed traces applies no mutation, recipe or extra text"
    ));
    assert_eq!(DISPATCH.inputs(&control, &source), Err(refusal.clone()));
    assert_eq!(DISPATCH.replay_steps(&control), Err(refusal.clone()));
    let command = DISPATCH.command(&control, "/opt/q".as_ref(), Path::new("/run/x"), None, None);
    assert_eq!(command, Err(refusal));
}

const DECLARED: &str = "overflow: the committed trace differs from the model's";
const RESULT: &str = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 8452 filtered out; finished in 3.39s\n";

/// Two digests of a changed model. The run of `failed` names the first.
const DIGESTS: [&str; 2] = [
    "5f0b2b1a6c1f4f0c9f3de2a7c4b8d9016e7a5b3c2d1f0e9a8b7c6d5e4f3a2b1c",
    "00000000000000000000000000000000000000000000000000000000000000ff",
];

/// The line by which the runner's `quint` names the changed model that it gives Quint for `trace`.
fn report(digest: &str, trace: &str) -> String {
    format!("quint-check: Quint reads the changed model {digest} in {trace}\n")
}

/// The words of a result, of a panic and of a report with `digest`, each behind text of the line's own.
fn quotes(digest: &str) -> String {
    format!(
        "note: previous test result: unavailable\nnote: thread 'other' (7) panicked at a.rs:1:1:\n\
         missing expected output: {}",
        report(digest, "overflow")
    )
}

/// The lines that the control's run leaves where its test panics at `place` in the words `said`: for each trace the
/// runner's report and Quint's own output, then the lines of the test and of Cargo.
fn failed(place: &str, said: &str) -> String {
    let made = REPLAY_TRACES.map(|(trace, _)| {
        report(DIGESTS[0], trace) + "[ok] No violation found (27ms at 37 traces/second).\n\n"
    });
    format!(
        "\nrunning 1 test\n{}\
         thread '{REPLAY_TEST}' (6845) panicked at crates/kestrike/src/{place}:\n{said}\n\
         note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\
         test {REPLAY_TEST} ... FAILED\n\nfailures:\n\nfailures:\n    {REPLAY_TEST}\n\n\
         {RESULT}\nerror: test failed, to rerun pass `-p kestrike --lib`\n",
        made.concat()
    )
}

/// The control passes on the failure it declares and on no other end of its command: another trace that differs, a
/// replay that disagrees at a state, a writer that failed, as over a model whose invariant a trace breaks, a run that
/// passes, a build that fails, a second panic or one of another thread, a result ahead of the panic, and the declared
/// words where no panic says them or with more on their line. A second panic counts where its place holds a space, and a
/// second result where a test's start stands ahead of it on its line, and the time of the one result is digits, one
/// point and digits. An ordinary replay can fail in the very words, over a fixture that went stale: its log names no
/// changed model and is refused, as is a log that names the model for other traces alone or names two models. A verdict
/// that reads the exit status alone, looks for the words anywhere in the log or asks for no model passes one of them.
///
/// A line that says the report is missing is no report, though it quotes one. A line that opens a report and holds a
/// second opening, of a report with another digest, a panic or a result, is refused: its second part would count for
/// nothing. The words of each of the three behind other text take nothing from the control.
#[test]
fn the_control_passes_on_its_declared_failure_alone() {
    use crate::json::{Object, Value};
    use crate::quint_check::{Refused, SessionModel, judge, ran_staged};

    let control = changed();
    let judged = |log: &str, code: u64| {
        let status = Value::Integer(Integer::from(code));
        judge(
            &DISPATCH,
            &control,
            log,
            &status,
            &SessionModel::no_session(),
        )
    };
    let compared = "storage/capture_replay_tests.rs:1255:9";
    let declared = failed(compared, DECLARED);
    let digests = |name: &str, digest: &str| {
        let mut digests = Object::new();
        digests.insert(name, Value::String(digest.into()));
        digests
    };
    let read = digests("model_sha256", DIGESTS[0]);
    assert_eq!(judged(&declared, 101).as_ref(), Ok(&read));
    for line in ["thread '", "quint-check: "] {
        let started = format!("\ntest {REPLAY_TEST} ... {line}");
        let opened = declared.replacen(&format!("\n{line}"), &started, 1);
        assert_eq!(judged(&opened, 101).as_ref(), Ok(&read), "{line}");
    }

    let none = Object::new();
    let staged = |case: &Case, file: &str, digest: &str| {
        let facts = if *case == control { &read } else { &none };
        ran_staged(case, facts, &digests(file, digest))
    };
    assert_eq!(staged(&control, MODEL, DIGESTS[0]), Ok(()));
    assert_eq!(staged(&replay(), MODEL, DIGESTS[1]), Ok(()));
    for (file, digest) in [(MODEL, DIGESTS[1]), ("case.qnt", DIGESTS[0])] {
        let another = "capture-replay-mutant-side-list-emptied: the log says that Quint read another model than the one staged for the case";
        assert_eq!(staged(&control, file, digest), Err(another.into()));
    }

    let replayed = "storage/capture_replay_tests.rs:1261:32";
    let passed = format!(
        "running 1 test\ncore replay: traces=4 actions=43 agreement=all\ntest {REPLAY_TEST} ... ok\n\n\
         test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8452 filtered out; finished in 3.53s\n"
    );
    let unbuilt = "error[E0425]: cannot find value `name`\nerror: could not compile `kestrike`\n";
    let twice = failed(
        compared,
        &format!("{DECLARED}\nthread 'other' (7) panicked at a.rs:1:1:\nlater"),
    );
    let printed = failed(replayed, "overflow: state 10: cursor") + DECLARED + "\n";
    let spaced = "thread 'other' (7) panicked at my crate/src/lib.rs:1:1:\nlater\n";
    let behind_a_start = format!("test {REPLAY_TEST} ... {RESULT}");
    let timed = |time: &str| (declared.replace("3.39s", time), 101);
    let others = [
        (
            failed(
                compared,
                "reuse: the committed trace differs from the model's",
            ),
            101,
        ),
        (failed(compared, &format!("{DECLARED} at state 10")), 101),
        (failed(compared, &format!("{DECLARED}\u{2028}later")), 101),
        (
            failed(compared, &format!("test {REPLAY_TEST} ... {DECLARED}")),
            101,
        ),
        (failed(replayed, "overflow: state 10: side list"), 101),
        (
            failed("bind/fixture.rs:539:9", "trace generation completed"),
            101,
        ),
        (passed.clone(), 0),
        (format!("{DECLARED}\n{passed}"), 0),
        (format!("{DECLARED}\n{passed}"), 101),
        (unbuilt.into(), 101),
        (format!("{DECLARED}\n{unbuilt}"), 101),
        (twice, 101),
        (printed, 101),
        (declared.clone(), 1),
        (declared.replace(" panicked at ", " stopped at "), 101),
        (declared.replace("test result: ", "result: "), 101),
        (format!("{declared}{RESULT}"), 101),
        (format!("{RESULT}{}", declared.replace(RESULT, "")), 101),
        (declared.replace("0 passed;", "1 passed;"), 101),
        (declared.replace("1 failed;", "1 failed; and more;"), 101),
        (format!("{declared}{spaced}"), 101),
        (format!("{spaced}{declared}"), 101),
        (format!("{declared}{behind_a_start}"), 101),
        (format!("{behind_a_start}{declared}"), 101),
        timed("..s"),
        timed("3.3.9s"),
        timed("339s"),
        timed("3.s"),
        timed("\u{663}.39s"),
    ];
    for (at, (log, code)) in others.iter().enumerate() {
        let refusal = format!(
            "capture-replay-mutant-side-list-emptied: expected the one failure '{DECLARED}' (exit {code})"
        );
        assert_eq!(
            judged(log, *code),
            Err(Refused::Mismatch(refusal)),
            "row {at}"
        );
    }

    let own = report(DIGESTS[0], "overflow");
    let unnamed = format!(
        "the log does not say ahead of '{DECLARED}' that Quint read the changed model for that trace"
    );
    let two = format!(
        "the log says that Quint read the changed models '{}' and '{}'",
        DIGESTS[0], DIGESTS[1]
    );
    let foreign = format!(
        "the log holds the panic of the thread 'a::test', and the case's test is {REPLAY_TEST}"
    );
    let earlier = [0, 1].map(|at| report(DIGESTS[at], "reuse"));
    let cut = two.replace(DIGESTS[1], "ab");
    for (log, reason) in [
        (declared.replace("quint-check: ", ""), &unnamed),
        (declared.replace(&own, ""), &unnamed),
        (declared.replace(&own, "") + &own, &unnamed),
        (
            declared.replace(&own, &format!("missing expected output: {own}")),
            &unnamed,
        ),
        (declared.replace(&earlier[0], &earlier[1]), &two),
        (declared.clone() + &report(DIGESTS[1], "overflow"), &two),
        (
            declared.clone() + "quint-check: Quint reads the changed model ab\n",
            &cut,
        ),
        (
            declared.replace(&format!("thread '{REPLAY_TEST}'"), "thread 'a::test'"),
            &foreign,
        ),
    ] {
        let refusal = format!("capture-replay-mutant-side-list-emptied: {reason}");
        assert_eq!(judged(&log, 101), Err(Refused::Mismatch(refusal)));
    }
    let shared = "capture-replay-mutant-side-list-emptied: the log holds two lines of evidence in the one line ";
    for second in [&*earlier[1], spaced, RESULT] {
        let joined = earlier[0].replace('\n', second);
        let judged = judged(&declared.replace(&earlier[0], &joined), 101);
        assert!(
            matches!(&judged, Err(Refused::Mismatch(reason)) if reason.starts_with(shared)),
            "{second}: {judged:?}"
        );
    }
    let other = declared.replace(
        &format!("test {REPLAY_TEST} ..."),
        "test storage::other ...",
    );
    assert!(matches!(judged(&other, 101), Err(Refused::Mismatch(_))));
    let quoted = quotes(DIGESTS[1]);
    let noted = format!("{quoted}{declared}{quoted}");
    assert_eq!(judged(&noted, 101).as_ref(), Ok(&read));
}

/// The run of the changed model over a test that has lost its comparison: four traces, agreement and exit status 0,
/// behind the report of the changed model. The ordinary replay refuses that log, as its control does, and passes on the
/// same log with no report. Its one result is the log's one: a second counts behind a test's start as well. A line that
/// quotes a result, a panic or a report behind other words takes nothing from the replay, and one that opens two of them
/// is refused.
#[test]
fn the_ordinary_replay_refuses_a_log_that_names_a_changed_model() {
    use crate::json::Value;
    use crate::quint_check::{Refused, SessionModel, judge};

    let judged = |case: &Case, log: &str| {
        let status = Value::Integer(Integer::from(0u64));
        let judged = judge(&DISPATCH, case, log, &status, &SessionModel::no_session());
        judged.map(|facts| crate::json::line(&Value::Object(facts)))
    };
    let ended = format!(
        "core replay: traces=4 actions=43 agreement=all\ntest {REPLAY_TEST} ... ok\n\n\
         test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8474 filtered out; finished in 3.53s\n"
    );
    let facts = r#"{"traces": 4, "actions": 43}"#;
    assert_eq!(judged(&replay(), &ended).as_deref(), Ok(facts));
    let quoted = quotes(DIGESTS[0]);
    let noted = format!("{quoted}{ended}{quoted}");
    assert_eq!(judged(&replay(), &noted).as_deref(), Ok(facts));
    let refused = |case: &Case, log: &str, reason: &str| {
        let refusal = format!("{}: {reason}", case.fields().name);
        assert_eq!(judged(case, log), Err(Refused::Mismatch(refusal)), "{log}");
    };
    let another = "the log says that Quint read a changed model, and the case changes none";
    let reports = REPLAY_TRACES.map(|(trace, _)| report(DIGESTS[0], trace));
    refused(&replay(), &(reports.concat() + &ended), another);
    refused(&replay(), &(ended.clone() + &reports[0]), another);
    let started = format!("test {REPLAY_TEST} ... {}", reports[2]);
    refused(&replay(), &(started + &ended), another);
    let joined = format!("thread 'other' (7) panicked at a.rs:1:1:{RESULT}");
    refused(
        &replay(),
        &(joined.clone() + &ended),
        &format!(
            "the log holds two lines of evidence in the one line \"{}\"",
            joined.trim_end()
        ),
    );
    refused(
        &changed(),
        &(reports.concat() + &ended),
        &format!("expected the one failure '{DECLARED}' (exit 0)"),
    );
    let unshown = "core replay failed or reported no agreement";
    for second in [format!("test {REPLAY_TEST} ... {RESULT}"), RESULT.into()] {
        refused(&replay(), &(second + &ended), unshown);
    }
    refused(&replay(), &ended.replace("3.53s", "3.5.3s"), unshown);
}

/// The declaration names the four committed traces in the order of `REPLAY_TRACES`, each with its recipe, its
/// count of steps and the family's model, 43 steps together: the recipes of the three runs and the
/// schedule of the cursor mutant.
#[test]
fn the_replay_declares_each_committed_trace_with_its_recipe_steps_and_model() {
    use crate::json::{Object, Value};

    let replay = replay();
    assert_eq!(
        DISPATCH.replay_steps(&replay).unwrap().unwrap(),
        [13usize, 9, 10, 11].map(Integer::from)
    );
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(
        (declared.directory(), declared.key()),
        (FIXTURES, "capture")
    );
    assert_eq!(declared.traces().len(), REPLAY_TRACES.len());
    for (trace, (name, recipe)) in declared.traces().iter().zip(REPLAY_TRACES) {
        let actions = recipe.iter().map(|&action| Value::String(action.into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
        assert_eq!((trace.name(), trace.model()), (name, "capture.qnt"));
        assert_eq!(trace.metadata(), &metadata, "{name}");
    }
    let names: Vec<&str> = REPLAY_TRACES.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["reuse", "boundExcluded", "overflow", "visited"]);
    let cursor = MUTANTS
        .iter()
        .find(|(name, ..)| *name == "CaptureConsistent-cursor");
    let recipes = [RUNS[0].1, RUNS[1].1, RUNS[2].1, cursor.unwrap().1];
    assert!(REPLAY_TRACES.iter().map(|(_, recipe)| *recipe).eq(recipes));
}

/// The replay's inputs stand only where the committed directory holds the declared traces and no other,
/// each with its declared recipe, its steps and the digest of the model beside it.
#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    bound(
        &replay(),
        ("reuse", FAMILY_NAME, MODEL),
        &["capture.qnt", "case.qnt"],
    );
}

#[test]
fn a_kill_counts_through_the_named_occurrence_and_refuses_a_recipe_with_fewer() {
    let recipe = ["start", "scan", "remove(0)", "scan", "scan"];
    assert_eq!(
        kill("UnitsExclusive", &recipe, "scan", 0),
        Ok(Integer::from(3usize))
    );
    assert_eq!(
        kill("UnitsExclusive", &recipe, "scan", 1),
        Ok(Integer::from(5usize))
    );
    assert_eq!(
        kill("UnitsExclusive", &recipe[..3], "scan", 1)
            .unwrap_err()
            .to_string(),
        "capture-mutant-UnitsExclusive: the recipe holds scan fewer than 2 times"
    );
}

#[test]
fn traces_come_from_each_kill_s_mutant_and_refuse_a_kill_that_names_none() {
    assert_eq!(
        traces(&KILLS, &MUTANTS),
        Ok(vec![
            ("CaptureConsistent", Integer::from(12usize)),
            ("UnitsExclusive", Integer::from(10usize)),
            ("LedgerConserved", Integer::from(6usize)),
            ("CaptureConsistent-cursor", Integer::from(6usize)),
        ])
    );
    assert_eq!(
        traces(&[("Absent", "scan", 0)], &MUTANTS)
            .unwrap_err()
            .to_string(),
        "capture: the kill Absent names no mutant"
    );
    assert_eq!(
        traces(
            &[("LedgerConserved-release-before-hook", "scan", 1)],
            &MUTANTS
        )
        .unwrap_err()
        .to_string(),
        "capture-mutant-LedgerConserved-release-before-hook: the recipe holds scan fewer than 2 times"
    );
}

#[test]
fn each_traced_capture_mutant_of_the_listing_ends_inside_its_recipe() {
    let mut early = Vec::new();
    for case in super::super::DISPATCH.cases(&checkout_quint()).unwrap() {
        let f = case.fields();
        let last = Integer::from(f.recipe.len() + 1);
        if let Some(trace) = f.trace.as_ref().filter(|t| {
            f.family == FAMILY_NAME
                && !f.mutations.is_empty()
                && !f.recipe.is_empty()
                && **t != last
        }) {
            assert!(
                Integer::from(2usize) <= *trace && *trace < last,
                "{}",
                f.name
            );
            early.push(f.name.clone());
        }
    }
    for name in [
        "capture-mutant-CaptureConsistent",
        "capture-mutant-UnitsExclusive",
        "capture-mutant-LedgerConserved",
        "capture-mutant-CaptureConsistent-cursor",
    ] {
        assert!(early.iter().any(|n| n == name), "{name}");
    }
}
