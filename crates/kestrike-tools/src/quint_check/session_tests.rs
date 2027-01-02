use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::case_tests::{array, object, text};
use super::*;
use crate::json::{Integer, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;
use crate::text::newlines;

const DOCUMENT: &str = include_str!("session_recorded.json");

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}
fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).get(k).unwrap()
}
fn fields(row: &Value) -> CaseFields {
    assert_eq!(object(row).len(), 16);
    super::case_tests::fields(row)
}
fn session_dispatch() -> Dispatch {
    let entry = DISPATCH
        .0
        .iter()
        .find(|(name, _)| *name == "session")
        .unwrap();
    Dispatch(std::slice::from_ref(entry))
}
fn recorded_argv(v: &Value) -> Vec<OsString> {
    array(v).iter().map(|s| text(s).into()).collect()
}
fn session_case(name: &str) -> Case {
    DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .find(|c| c.fields().name == name)
        .unwrap()
}

/// The witnesses the family holds a least trace for, in the table's order.
fn witnesses() -> Vec<&'static str> {
    let name = |(witness, _): &(&'static str, u64)| *witness;
    session_cases::LEAST.iter().map(name).collect()
}

/// A made model text that declares each of [`witnesses`] once, each line ended by `end`. The family
/// lists its cases for a model that declares these witnesses and no other.
fn witnessed(end: &str) -> String {
    let line = |witness: &str| format!("  val {witness} = true{end}");
    witnesses().into_iter().map(line).collect()
}

fn declarations(expected: &[Value], actual: &[Case], same: bool) -> bool {
    let held = expected
        .iter()
        .map(fields)
        .filter(|f| same || !f.name.starts_with("reach-"));
    actual
        .iter()
        .map(Case::fields)
        .filter(|f| same || !f.name.starts_with("reach-"))
        .cloned()
        .eq(held)
}

fn compare(model: &[u8], say: &dyn Fn(&str)) {
    let dir = Scratch::new("session-rows");
    let src = &dir.0;
    let ids: std::collections::BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(ids.len(), 2);
    let same = blob_id::<sha1::Sha1>(model) == ids["quint/session.qnt"];
    let replay = crate::quint_check::sweep_tests::read_bytes(&source(), "replay.qnt").unwrap();
    assert_eq!(
        blob_id::<sha1::Sha1>(&replay),
        ids["quint/replay.qnt"],
        "record quint/replay.qnt again"
    );
    fs::write(src.join("replay.qnt"), replay).unwrap();
    fs::write(src.join("session.qnt"), model).unwrap();
    let cases = rows("cases");
    let inputs = rows("inputs");
    assert_eq!((cases.len(), inputs.len()), (43, 43));
    let session = session_dispatch();
    let loaded = session.load_cases(src).unwrap();
    assert!(declarations(&cases, loaded.cases(), same));
    if !same {
        let targets: Vec<_> = cases
            .iter()
            .map(fields)
            .flat_map(|f| f.mutations.into_iter().map(|(old, _)| old))
            .collect();
        fs::write(src.join("session.qnt"), targets.join("\n")).unwrap();
    }
    for (row, input) in cases.iter().zip(inputs) {
        let case = Case::try_from(fields(row)).unwrap();
        let f = case.fields();
        let name = &f.name;
        assert_eq!(name, text(get(&input, "name")));
        let argv = recorded_argv(get(&input, "argv"));
        assert!(!argv.is_empty());
        if same || f.command != Command::Simulate {
            assert_eq!(
                loaded
                    .command(
                        &case,
                        OsStr::new("quint"),
                        Path::new("/evidence"),
                        Some(9999)
                    )
                    .unwrap(),
                argv,
                "{name}"
            );
        } else {
            say(&format!("{name}: skipped simulation argv"));
        }
        let expected = array(get(&input, "texts"));
        assert_eq!(expected.len(), 2);
        if !same {
            if name.starts_with("reach-") {
                say(&format!("{name}: skipped reach declaration"));
            }
            say(&format!("{name}: skipped session.qnt digest"));
        }
        let actual = DISPATCH.inputs(&case, src).unwrap();
        assert_eq!(actual.len(), 2);
        for (i, ((file, body), pair)) in actual.iter().zip(expected).enumerate() {
            let [n, digest] = array(pair) else {
                panic!("{name}: input pair")
            };
            assert_eq!(file, text(n), "{name}");
            let digest = text(digest);
            assert_eq!(digest.len(), 64);
            assert!(
                digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
            if same || i != 0 {
                assert_eq!(hexdigest(body.as_bytes()), digest, "{name}: {file}");
            }
        }
    }
}

#[test]
fn recorded_cases_argv_and_texts_skip_only_witness_rows_simulation_argv_and_model_digests_on_model_change()
 {
    compare(
        &crate::quint_check::sweep_tests::read_bytes(&source(), "session.qnt").unwrap(),
        &recorded_tests::noticed,
    );
    let notices = RefCell::new(Vec::new());
    let made = format!(
        "{}  action step = any {{\r\n    a,\r\n  }}\r\n",
        witnessed("\r\n")
    );
    compare(made.as_bytes(), &|line| {
        notices.borrow_mut().push(line.to_owned())
    });
    let mut expected = Vec::new();
    for f in rows("cases").iter().map(fields) {
        if f.name == "simulation" {
            expected.push(format!("{}: skipped simulation argv", f.name));
        }
        if f.name.starts_with("reach-") {
            expected.push(format!("{}: skipped reach declaration", f.name));
        }
        expected.push(format!("{}: skipped session.qnt digest", f.name));
    }
    assert_eq!(notices.into_inner(), expected);
}

fn selected(op: &str, n: usize) -> Vec<Value> {
    let all = rows("refusals");
    assert_eq!(all.len(), 29);
    let group: Vec<_> = all
        .into_iter()
        .filter(|v| text(get(v, "op")) == op)
        .collect();
    assert_eq!(group.len(), n);
    group
}

#[test]
fn a_mutation_target_absent_or_repeated_refuses() {
    let mut refused = Vec::new();
    for row in selected("mutation", 6) {
        let mut f = CaseFields::new("stray");
        f.invariant = Some("safety".into());
        f.mutations
            .push((text(get(&row, "old")).into(), "b".into()));
        let got =
            session::apply_mutations(&Case::try_from(f).unwrap(), text(get(&row, "model")).into());
        match text(get(&row, "result")) {
            "ok" => assert_eq!(got.unwrap(), text(get(&row, "output"))),
            reason => {
                assert_eq!(got.unwrap_err().to_string(), reason);
                refused.push((text(get(&row, "model")).to_owned(), reason.to_owned()));
            }
        }
    }
    assert_eq!(
        refused,
        [
            (
                "".into(),
                "stray: mutation target count is 0, expected 1".into()
            ),
            (
                "a a".into(),
                "stray: mutation target count is 2, expected 1".into()
            ),
            (
                "é".into(),
                "stray: mutation target count is 2, expected 1".into()
            ),
        ]
    );
}

#[test]
fn later_session_mutations_count_targets_in_the_edited_model() {
    for row in selected("chain", 3) {
        let mut f = CaseFields::new("stray");
        f.invariant = Some("safety".into());
        for edit in array(get(&row, "edits")) {
            let [old, new] = array(edit) else {
                panic!("expected mutation pair")
            };
            f.mutations.push((text(old).into(), text(new).into()));
        }
        let got =
            session::apply_mutations(&Case::try_from(f).unwrap(), text(get(&row, "model")).into());
        match text(get(&row, "result")) {
            "ok" => assert_eq!(got.unwrap(), text(get(&row, "output"))),
            reason => assert_eq!(got.unwrap_err().to_string(), reason),
        }
    }
}

fn settings_refusals(commands: &[Command]) {
    let mut seen = Vec::new();
    for row in selected("settings", 3) {
        let case = Case::try_from(fields(get(&row, "fields"))).unwrap();
        let cmd = case.fields().command;
        if commands.contains(&cmd) {
            assert_eq!(
                DISPATCH.inputs(&case, &source()).unwrap_err().to_string(),
                text(get(&row, "result"))
            );
            seen.push(cmd);
        }
    }
    assert_eq!(seen, commands);
}
#[test]
fn a_setting_that_names_no_constant_of_its_family_refuses() {
    settings_refusals(&[Command::Tlc]);
}
#[test]
fn a_setting_on_a_typecheck_or_replay_refuses() {
    settings_refusals(&[Command::Typecheck, Command::Replay]);
}

/// `inputs` (with or without a model file), `command` and the judge on all four logs report the same refusal for each
/// row: a setting, a mutation, extra text, a declared violation, depth or lasso, a named invariant or temporal
/// property, or an empty step. The invariant and temporal-property rows also cover empty names. The judge takes the
/// clean replay's facts from two of the four logs. Refusal precedence is: setting, mutation or extra text, declared
/// outcome, then named property or step. `Case` refuses a nonempty step of the session family, so the step row is the
/// empty one.
#[test]
fn an_altered_session_replay_is_refused_by_its_inputs_by_its_command_and_by_the_judge() {
    let clean = session_case("connect-replay");
    let command =
        |case: &Case| DISPATCH.command(case, OsStr::new("quint"), Path::new("/run"), None, None);
    assert_eq!(DISPATCH.inputs(&clean, &source()).map(drop), Ok(()));
    assert_eq!(command(&clean).map(drop), Ok(()));
    let model = crate::quint_check::sweep_tests::source_text(&source(), "session.qnt");
    let (path, normalized) = (source().join(session::MODEL), newlines(model.clone()));
    let listed = SessionModel::new(&normalized, &path).unwrap();
    let counts = model_actions(&normalized, &path).unwrap();
    let counts: Vec<_> = counts.iter().map(|action| format!("{action}:3")).collect();
    let report = format!(
        "q1 connect replay: traces={REPLAY_TRACES} actions=2050 longest=41 per_action={} agreement=all\ntest result: ok. 1 passed;\n",
        counts.join(",")
    );
    let own = "net::q1_replay_tests::connect_replays_generated_q1_traces";
    let other = "net::q1_replay_tests::committed_q1_traces_replay";
    let logs = [
        ("the report alone", report.clone()),
        (
            "the report and the line of its test",
            format!("{report}test {own} ... ok\n"),
        ),
        (
            "the report and the line of another test",
            format!("{report}test {other} ... ok\n"),
        ),
        (
            "the report under libtest's count line",
            format!("running 1 test\n{report}"),
        ),
    ];
    let zero = Value::Integer(Integer::from(0u64));
    let judged = |case: &Case, log: &str| judge(&DISPATCH, case, log, &zero, &listed);
    let facts = judged(&clean, &logs[0].1).unwrap();
    for (member, count) in [
        ("traces", REPLAY_TRACES),
        ("actions", 2050),
        ("longest", 41),
    ] {
        let count = Value::Integer(Integer::from(count));
        assert_eq!(facts.get(member), Some(&count), "{member}");
    }
    assert_eq!(judged(&clean, &logs[1].1), Ok(facts));
    let mismatch = |reason: String| Err(Refused::Mismatch(format!("connect-replay: {reason}")));
    assert_eq!(
        judged(&clean, &logs[2].1),
        mismatch(format!(
            "the log holds the line of the test '{other}', and the case's test is {own}"
        ))
    );
    assert_eq!(
        judged(&clean, &logs[3].1),
        mismatch(format!(
            "the log holds libtest's line 'running 1 test' and no line that names the case's test {own}"
        ))
    );
    let empty = Scratch::new("session-altered-replay");
    let unread = DISPATCH.inputs(&clean, &empty.0).unwrap_err().to_string();
    let missing = format!("{}: ", empty.0.join(session::MODEL).display());
    assert!(unread.starts_with(&missing), "{unread}");

    let (old, new) = (
        "          reboot(peer), reopen(peer) },",
        "          reopen(peer) },",
    );
    // The target stands once in the model, so the mutation count admits the replacement.
    assert_eq!(model.matches(old).count(), 1);
    let clean = clean.fields().clone();
    let mutated = CaseFields {
        mutations: vec![(old.into(), new.into())],
        ..clean.clone()
    };
    let extended = CaseFields {
        extra: "  val more = true\n".into(),
        ..clean.clone()
    };
    let both = CaseFields {
        extra: extended.extra.clone(),
        ..mutated.clone()
    };
    // The family binds `FAULTS` to 2, so 3 is a setting of its own constant at another value.
    assert!(session::CONSTANTS.contains(&("FAULTS", "2")));
    let mut settings = clean.settings.clone();
    settings.insert("FAULTS".into(), "3".into());
    let set = CaseFields {
        settings,
        ..clean.clone()
    };
    let violation = CaseFields {
        expected: Expected::Violation,
        ..clean.clone()
    };
    let traced = CaseFields {
        trace: Some(Integer::from(5u64)),
        ..violation.clone()
    };
    let deep = CaseFields {
        depth: Some(Depth::from(Integer::from(9u64))),
        ..clean.clone()
    };
    let lasso = CaseFields {
        lasso: true,
        ..clean.clone()
    };
    let invariant = CaseFields {
        invariant: Some("safety".into()),
        ..clean.clone()
    };
    let temporal = CaseFields {
        temporal: Some("live".into()),
        ..clean.clone()
    };
    let unnamed_invariant = CaseFields {
        invariant: Some(String::new()),
        ..clean.clone()
    };
    let unnamed_temporal = CaseFields {
        temporal: Some(String::new()),
        ..clean.clone()
    };
    let unnamed_step = CaseFields {
        step: Some(String::new()),
        ..clean
    };
    let violated_invariant = CaseFields {
        invariant: invariant.invariant.clone(),
        ..violation.clone()
    };
    let set_mutated = CaseFields {
        mutations: mutated.mutations.clone(),
        ..set.clone()
    };
    let mutated_violation = CaseFields {
        expected: Expected::Violation,
        ..mutated.clone()
    };
    let setting = Refusal("connect-replay: a replay applies no settings".into());
    let edited = Refusal(
        "connect-replay: the session replay's test reads the staged pair, which holds the model with no alteration, so the replay applies no mutation and no extra text"
            .into(),
    );
    let outcome = Refusal(
        "connect-replay: the session replay's verdict is the agreement of its traces, which shows no violation, depth or lasso"
            .into(),
    );
    let property = Refusal(
        "connect-replay: the session replay's verdict is the agreement of its traces, which checks no invariant, temporal property or step"
            .into(),
    );
    for (row, altered, refused) in [
        ("a mutation", mutated, &edited),
        ("extra text", extended, &edited),
        ("a mutation and extra text", both, &edited),
        ("a setting", set, &setting),
        ("a violation", violation, &outcome),
        ("a violation with a trace length", traced, &outcome),
        ("a depth", deep, &outcome),
        ("a lasso", lasso, &outcome),
        ("an invariant", invariant, &property),
        ("a temporal property", temporal, &property),
        ("an empty invariant", unnamed_invariant, &property),
        ("an empty temporal property", unnamed_temporal, &property),
        ("an empty step", unnamed_step, &property),
        ("a setting and a mutation", set_mutated, &setting),
        ("a mutation and a violation", mutated_violation, &edited),
        ("a violation and an invariant", violated_invariant, &outcome),
    ] {
        let case = Case::try_from(altered).unwrap();
        let inputs = DISPATCH.inputs(&case, &source()).map(drop);
        assert_eq!(inputs, Err(refused.clone()), "{row}: inputs");
        let argv = command(&case).map(drop);
        assert_eq!(argv, Err(refused.clone()), "{row}: command");
        for (log, written) in &logs {
            let answer = judged(&case, written);
            let value = Refused::Value(refused.to_string());
            assert_eq!(answer, Err(value), "{row}: the judge on {log}");
        }
        let unread = DISPATCH.inputs(&case, &empty.0).map(drop);
        assert_eq!(unread, Err(refused.clone()), "{row}: inputs, no model file");
        assert_eq!(DISPATCH.replay_traces(&case), Ok(None), "{row}");
        assert_eq!(DISPATCH.replay_steps(&case), Ok(None), "{row}");
    }
}

#[test]
fn the_replay_instance_binds_the_runner_constants() {
    let case = session_case("connect-replay");
    let replay = crate::quint_check::sweep_tests::source_text(&source(), "replay.qnt");
    let inputs = DISPATCH.inputs(&case, &source()).unwrap();
    assert_eq!(
        inputs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["session.qnt", "replay.qnt"]
    );
    assert_eq!(inputs[1].1, newlines(replay.clone()));
    assert_eq!(replay.matches("FAULTS = 2").count(), 1);
    let copy = Scratch::new("session-bindings");
    crate::quint_check::sweep_tests::staged(&source(), "session.qnt", &copy.0).unwrap();
    let mut changed_faults_refused = false;
    for row in selected("bindings", 9) {
        fs::write(
            copy.0.join("replay.qnt"),
            replay.replace(text(get(&row, "old")), text(get(&row, "replacement"))),
        )
        .unwrap();
        let got = DISPATCH.inputs(&case, &copy.0);
        match text(get(&row, "result")) {
            "ok" => assert_eq!(
                hexdigest(got.unwrap()[1].1.as_bytes()),
                text(get(&row, "output"))
            ),
            reason => {
                let message = got.unwrap_err().to_string();
                assert_eq!(message, reason);
                if text(get(&row, "replacement")) == "FAULTS = 3" {
                    assert!(message.starts_with("replay.qnt binds ['FAULTS'] other than"));
                    changed_faults_refused = true;
                }
            }
        }
    }
    assert!(changed_faults_refused);
}

#[test]
fn each_mutation_names_one_unique_text_of_the_model() {
    let src = source();
    let model = newlines(crate::quint_check::sweep_tests::source_text(
        &src,
        "session.qnt",
    ));
    let cases = DISPATCH.cases(&src).unwrap();
    let mut n = 0;
    for case in cases
        .iter()
        .filter(|c| c.fields().family == "session" && !c.fields().mutations.is_empty())
    {
        let f = case.fields();
        assert_eq!(model.matches(&f.mutations[0].0).count(), 1, "{}", f.name);
        let texts = DISPATCH.inputs(case, &src).unwrap();
        assert_eq!(texts[0].0, "session.qnt");
        assert_ne!(texts[0].1, model, "{}", f.name);
        n += 1;
    }
    assert_eq!(n, 8);
}

#[test]
fn an_unset_port_is_an_endpoint_and_an_unset_simulation_invariant_refuses() {
    let mut seen = Vec::new();
    let model: String = rows("cases")
        .iter()
        .map(fields)
        .filter_map(|f| {
            f.name
                .strip_prefix("reach-")
                .map(|w| format!("  val {w} = true\n"))
        })
        .collect();
    for row in selected("command", 4) {
        let c = Case::try_from(fields(get(&row, "fields"))).unwrap();
        assert_eq!(text(get(&row, "result")), "ok");
        let got = DISPATCH.command(
            &c,
            OsStr::new("quint"),
            Path::new("/evidence"),
            None,
            Some(&model),
        );
        if let Some(diff) = object(&row).get("difference") {
            assert_eq!(text(diff), "no invariant for simulate");
            let output = array(get(&row, "output"));
            let mut valid = c.fields().clone();
            valid.invariant = Some("safety".into());
            let control = DISPATCH
                .command(
                    &Case::try_from(valid).unwrap(),
                    OsStr::new("quint"),
                    Path::new("/evidence"),
                    None,
                    Some(&model),
                )
                .unwrap();
            assert_eq!(output.len(), control.len());
            for (i, (value, arg)) in output.iter().zip(&control).enumerate() {
                if i > 0 && control[i - 1] == "--invariant" {
                    assert_eq!(value, &Value::Null);
                    assert_eq!(arg, "safety");
                } else {
                    assert_eq!(arg, text(value));
                }
            }
            assert_eq!(
                got.unwrap_err().to_string(),
                "stray: simulate needs an invariant"
            );
        } else {
            assert_eq!(got.unwrap(), recorded_argv(get(&row, "output")));
        }
        seen.push(c.fields().command);
    }
    assert_eq!(
        seen,
        [
            Command::Tlc,
            Command::Simulate,
            Command::Tlc,
            Command::Simulate
        ]
    );
}

#[test]
fn tlc_config_argument_uses_the_lexical_directory() {
    let case = session_case("safety");
    for (directory, expected) in [
        ("a/./b", "a/b/tlc.json"),
        ("a//b", "a/b/tlc.json"),
        ("//a/b", "//a/b/tlc.json"),
    ] {
        let argv = DISPATCH
            .command(
                &case,
                OsStr::new("other quint"),
                Path::new(directory),
                Some(4321),
                None,
            )
            .unwrap();
        assert_eq!(argv[0], "other quint");
        assert_eq!(&argv[7..9], ["--server-endpoint", "127.0.0.1:4321"]);
        assert_eq!(&argv[9..11], ["--tlc-config", expected], "{directory}");
    }
}

#[test]
fn a_different_recorded_row_fails_the_comparison() {
    let mut expected = rows("cases");
    let model = newlines(crate::quint_check::sweep_tests::source_text(
        &source(),
        "session.qnt",
    ));
    let cases = DISPATCH
        .family_cases(&session_case("typecheck"), Some(&model))
        .unwrap();
    let reference: Vec<_> = expected
        .iter()
        .map(|r| Case::try_from(fields(r)).unwrap())
        .collect();
    assert!(declarations(&expected, &reference, true));
    let mut changed_reach = expected.clone();
    let row = changed_reach
        .iter_mut()
        .find(|r| text(get(r, "name")).starts_with("reach-"))
        .unwrap();
    let Value::Object(row) = row else {
        panic!("reach row")
    };
    row.insert("extra", Value::String("changed".into()));
    assert!(!declarations(&changed_reach, &reference, true));
    assert!(declarations(&changed_reach, &reference, false));
    assert!(declarations(&expected, &cases, false));
    let Value::Object(row) = &mut expected[0] else {
        panic!("declaration")
    };
    row.insert("extra", Value::String("changed".into()));
    assert!(!declarations(&expected, &cases, false));
}

#[test]
fn simulation_uses_the_generation_text_while_inputs_read_the_current_copy() {
    let dir = Scratch::new("session-witness");
    let path = dir.0.join("session.qnt");
    let names = witnesses();
    let ends = ["\r\n", "\r", "\n"];
    let declared = names.iter().zip(ends.iter().cycle());
    let declared: String = declared
        .map(|(witness, end)| format!("  val {witness} = 1{end}"))
        .collect();
    let raw = format!(
        "{declared}  val witness = 2\r   val witnessExtra = 3\n  val witness\u{870} = 4\n  action step = any {{\n    a,\n  }}\n"
    );
    fs::write(&path, raw).unwrap();
    let family = session_dispatch();
    let loaded = family.load_cases(&dir.0).unwrap();
    let generated = loaded.cases();
    assert_eq!(
        generated
            .iter()
            .map(Case::fields)
            .filter_map(|f| f.name.strip_prefix("reach-"))
            .collect::<Vec<_>>(),
        names
    );
    let sim = generated
        .iter()
        .find(|c| c.fields().command == Command::Simulate)
        .unwrap();
    assert_eq!(
        DISPATCH.family_cases(sim, None).unwrap_err().to_string(),
        "session.qnt: witness model is required"
    );
    fs::write(path, "new\rtext\r\n").unwrap();
    assert_eq!(DISPATCH.inputs(sim, &dir.0).unwrap()[0].1, "new\ntext\n");
    let mut named = vec![OsString::from("--witnesses")];
    named.extend(names.iter().map(OsString::from));
    assert!(
        loaded
            .command(sim, OsStr::new("quint"), Path::new("/evidence"), None)
            .unwrap()
            .ends_with(&named)
    );
    assert_eq!(
        DISPATCH
            .command(sim, OsStr::new("quint"), Path::new("/evidence"), None, None)
            .unwrap_err()
            .to_string(),
        "session.qnt: witness model is required"
    );
}

/// A session model with no `step` action lists no case, by each of the three entry points, whatever it
/// declares: the model of one witness and the model of every recorded witness are both refused by the
/// sentence of the missing step, so the loader looks for the step ahead of its comparison of the
/// declarations with the table. With a step, the model of every recorded witness lists its cases, and the
/// model of one witness is refused by the name of the first recorded witness that it lacks.
#[test]
fn a_session_model_without_a_step_block_lists_no_case() {
    let dir = Scratch::new("session-step");
    let path = dir.0.join("session.qnt");
    let one = "  val witnessHello = 1\n".to_owned();
    let session = session_dispatch();
    let sentence = "the model has no `step` action";
    let step = "  action step = any {\n    a,\n  }\n";
    let refusals = |expected: &str, row: &str| {
        let listed = session.cases(&dir.0).unwrap_err().to_string();
        assert_eq!(listed, expected, "{row}: the list");
        let loaded = session.load_cases(&dir.0).err().unwrap().to_string();
        assert_eq!(loaded, expected, "{row}: the load");
        let named = session.load_chosen(&dir.0, &["typecheck"]).err();
        let named = named.map(|refusal| refusal.to_string());
        assert_eq!(
            named.as_deref(),
            Some(expected),
            "{row}: the load of a named case"
        );
    };
    for (row, witnesses) in [("one witness", &one), ("every witness", &witnessed("\n"))] {
        fs::write(&path, witnesses).unwrap();
        refusals(sentence, row);
    }
    fs::write(&path, format!("{one}{step}")).unwrap();
    refusals(
        "session.qnt: the least trace of witnessStaleHello names no witness of the model",
        "one witness and a step",
    );
    fs::write(&path, format!("{}{step}", witnessed("\n"))).unwrap();
    assert!(!session.cases(&dir.0).unwrap().is_empty());
}

#[test]
fn missing_and_invalid_model_or_replay_text_names_the_unreadable_file() {
    let c = session_case("connect-replay");
    let mut seen = Vec::new();
    for row in selected("read", 4) {
        let dir = Scratch::new("session-unreadable");
        let name = text(get(&row, "name"));
        assert!(crate::paths::single(name.as_ref()), "{row:?}");
        let state = text(get(&row, "state"));
        let path = dir.0.join(name);
        assert_eq!(text(get(&row, "difference")), "file read error");
        for other in ["session.qnt", "replay.qnt"]
            .into_iter()
            .filter(|&s| s != name)
        {
            crate::quint_check::sweep_tests::staged(&source(), other, &dir.0).unwrap();
        }
        match (state, text(get(&row, "result"))) {
            ("missing", "FileNotFoundError") => (),
            ("invalid", "UnicodeDecodeError") => fs::write(&path, [0xff]).unwrap(),
            pair => panic!("unknown read result {pair:?}"),
        }
        let prefix = format!("{}: ", path.display());
        assert!(
            DISPATCH
                .inputs(&c, &dir.0)
                .unwrap_err()
                .to_string()
                .starts_with(&prefix)
        );
        if name == "session.qnt" {
            assert!(
                DISPATCH
                    .cases(&dir.0)
                    .unwrap_err()
                    .to_string()
                    .starts_with(&prefix)
            );
        }
        crate::quint_check::sweep_tests::restaged(&source(), name, &dir.0).unwrap();
        assert_eq!(DISPATCH.inputs(&c, &dir.0).unwrap().len(), 2);
        seen.push((name.to_owned(), state.to_owned()));
    }
    assert_eq!(
        seen.len(),
        seen.iter().collect::<std::collections::BTreeSet<_>>().len()
    );
}
