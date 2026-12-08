//! `judge` refuses a run whose identity record, recorded command, exit, results header or per-case
//! result breaks a rule, with the code of the rule's verdict and a reason that names the broken
//! property. Every row edits one field of the healthy fixture.

use std::fs;
use std::os::unix::fs::symlink;

use kestrike_tools::json::{Integer, Value};
use kestrike_tools::python::hexdigest;

use super::fixture::{
    Fixture, Row, checkout, member, member_mut, object, put, refused_rows, text, texts,
};

const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn word(fixture: &mut Fixture, flag: &str, value: &str) {
    let argv = fixture
        .argv
        .as_mut()
        .expect("the fixture records a command");
    let at = argv.iter().position(|word| word == flag).expect("the flag");
    argv[at + 1] = value.to_owned();
}

/// The jar's digest and version, the Java version, the JDK tree's digest and the models' digests of the
/// identity record must match the registry and the committed models; `judge` refuses a mismatch as
/// drift with code 2.
#[test]
fn the_identity_record_is_held_to_the_registry_and_the_committed_models() {
    let jar = |key: &'static str| {
        move |fixture: &mut Fixture| {
            put(member_mut(&mut fixture.identity, "jar"), key, text(ZEROS));
        }
    };
    let (sha, version) = (jar("sha256"), jar("version"));
    let java = |fixture: &mut Fixture| {
        let reported = text("openjdk version \"17.0.2\" 2022-01-18");
        put(
            member_mut(&mut fixture.identity, "java"),
            "version",
            reported,
        );
    };
    let tree = |fixture: &mut Fixture| {
        let java = member_mut(&mut fixture.identity, "java");
        put(member_mut(java, "install"), "sha256", text(ZEROS));
    };
    let models = |fixture: &mut Fixture| {
        let models = member_mut(&mut fixture.identity, "models");
        put(models, "Lifecycle.tla", text(ZEROS));
    };
    let rows: [Row<'_>; 5] = [
        ("another jar", &sha, 2, "the jar".into()),
        ("another jar version", &version, 2, "the jar".into()),
        ("another Java", &java, 2, "java reports".into()),
        (
            "another JDK tree",
            &tree,
            2,
            "the JDK install tree differs".into(),
        ),
        (
            "a model changed since the identity",
            &models,
            2,
            "the models changed since the identity was taken".into(),
        ),
    ];
    refused_rows(&rows);
}

/// Another worker count, a command without its tier, another interpreter and a missing `tlc.argv` are
/// each a tool failure, and `judge` gives a `tlc.argv` that is not UTF-8 the missing command's reason.
/// For an output path through a link to itself, the test accepts either reason: a path that does not
/// resolve or a command that differs from the lane's.
#[test]
fn the_recorded_command_is_held_to_the_lane_s_command() {
    let workers = |fixture: &mut Fixture| word(fixture, "--workers", "1");
    let untiered = |fixture: &mut Fixture| {
        let argv = fixture.argv.as_mut().expect("a command");
        argv.retain(|word| word != "--tier" && word != "pr");
    };
    let python2 = |fixture: &mut Fixture| {
        fixture.argv.as_mut().expect("a command")[0] = "/usr/bin/python2".to_owned();
    };
    let missing = |fixture: &mut Fixture| fixture.argv = None;
    let rows: [Row<'_>; 4] = [
        ("another worker count", &workers, 2, "the lane ran".into()),
        (
            "a command without its tier",
            &untiered,
            2,
            "the lane ran".into(),
        ),
        ("another interpreter", &python2, 2, "the lane ran".into()),
        (
            "no tlc.argv",
            &missing,
            2,
            "the lane recorded no runner command or exit:".into(),
        ),
    ];
    refused_rows(&rows);
    let mut fixture = Fixture::new();
    fixture.write();
    fs::write(fixture.evidence.join("tlc.argv"), b"\xff\xfe\n").expect("tlc.argv writes");
    fixture
        .judged()
        .refused(2, "the lane recorded no runner command or exit:");
    let looped = fixture.scratch("loop");
    symlink(&looped, &looped).expect("the loop is made");
    let output = looped.join("tlc").to_str().expect("UTF-8").to_owned();
    word(&mut fixture, "--output", &output);
    let judged = fixture.refused(2, "the lane");
    let reason = judged.reason();
    assert!(
        reason.contains("names a path that does not resolve") || reason.contains("the lane ran"),
        "{reason}"
    );
}

/// The runner's exit 124, 130 or 143 is an interrupted run, incomplete with the completion `timeout`;
/// another nonzero exit is an outcome mismatch.
#[test]
fn an_interrupted_run_is_incomplete_and_another_failed_run_a_mismatch() {
    let mut fixture = Fixture::new();
    for exit in [124, 130, 143] {
        fixture.exit = exit;
        let judged = fixture.refused(3, &format!("the run was interrupted (exit {exit})"));
        assert_eq!(member(&judged.receipt, "completion"), &text("timeout"));
    }
    for exit in [1, 2] {
        fixture.exit = exit;
        let judged = fixture.refused(1, &format!("the runner exited {exit}: it refused a case"));
        assert_eq!(member(&judged.receipt, "completion"), &text("completed"));
    }
}

/// The runner's Java version and jar digest in `results.json` must match the registry, and the results
/// must name each case of the profile once: a missing case, an added one, a repeated one and a result
/// that is no object are each a tool failure.
#[test]
fn the_results_header_is_held_to_the_registry_and_the_profile() {
    let runtime = |fixture: &mut Fixture| {
        fixture.runtime = text("openjdk version \"17.0.2\" 2022-01-18\n");
    };
    let jar = |fixture: &mut Fixture| fixture.jar_sha = text(ZEROS);
    let missing = |fixture: &mut Fixture| fixture.remove_result("put");
    let added = |fixture: &mut Fixture| {
        let mut stray = fixture.result("put").clone();
        put(&mut stray, "case", text("stray"));
        fixture.results.push(("stray".to_owned(), stray));
    };
    let repeated = |fixture: &mut Fixture| {
        let twin = fixture.result("put").clone();
        fixture.results.push(("twin".to_owned(), twin));
    };
    let unshaped = |fixture: &mut Fixture| {
        fixture.results = vec![("put".to_owned(), text("put"))];
    };
    let rows: [Row<'_>; 6] = [
        (
            "another runtime",
            &runtime,
            2,
            "the runner ran under".into(),
        ),
        (
            "another jar",
            &jar,
            2,
            "the runner ran under a jar other than the declared one".into(),
        ),
        ("a missing result", &missing, 2, "miss ['put']".into()),
        ("an added result", &added, 2, "add ['stray']".into()),
        ("a repeated result", &repeated, 2, "repeat a case".into()),
        (
            "a result that is no object",
            &unshaped,
            2,
            "malformed evidence".into(),
        ),
    ];
    refused_rows(&rows);
}

fn set(fixture: &mut Fixture, name: &str, key: &str, value: Value) {
    put(fixture.result(name), key, value);
}

fn command<'f>(fixture: &'f mut Fixture, name: &str) -> &'f mut Vec<Value> {
    match member_mut(fixture.result(name), "command") {
        Value::Array(words) => words,
        other => panic!("{other:?} is a list"),
    }
}

/// A result's outcome and exit must be the declared ones, only a liveness case runs `-lncheck final`,
/// and each result's coverage and tier must match the runner's case. An outcome or exit other than the
/// declared one is a mismatch, and a breach of the other rules is a tool failure.
#[test]
fn each_result_is_held_to_the_runner_s_case() {
    let put_expected = checkout().case("put").expected.clone();
    let outcome = move |fixture: &mut Fixture| {
        set(fixture, "NoPublication", "expected", text(&put_expected));
    };
    let code = |name: &'static str, code: u64| {
        move |fixture: &mut Fixture| set(fixture, name, "returncode", super::fixture::int(code))
    };
    let failed = code("duplicate-credit", 255);
    let declared_then_failed = |fixture: &mut Fixture| {
        set(
            fixture,
            "duplicate-credit",
            "returncode",
            super::fixture::int(12),
        );
        set(
            fixture,
            "stalled-supplier",
            "returncode",
            super::fixture::int(12),
        );
    };
    let (violation_zero, control_zero) = (code("duplicate-credit", 0), code("stalled-supplier", 0));
    let lacks = |fixture: &mut Fixture| {
        command(fixture, "live-drain").retain(|word| word != &text("-lncheck"));
    };
    let adds = |fixture: &mut Fixture| {
        let words = command(fixture, "put");
        let at = words.len() - 3;
        words.splice(at..at, [text("-lncheck"), text("final")]);
    };
    let coverage =
        |fixture: &mut Fixture| set(fixture, "put", "coverage", Value::Array(Vec::new()));
    let tier = |fixture: &mut Fixture| {
        fixture.scheduled();
        set(fixture, "put", "tier", text("scheduled"));
    };
    let rows: [Row<'_>; 9] = [
        (
            "another outcome",
            &outcome,
            1,
            "NoPublication exited".into(),
        ),
        (
            "a violation's failure exit",
            &failed,
            1,
            "duplicate-credit exited 255".into(),
        ),
        (
            "a liveness control under a violation's exit",
            &declared_then_failed,
            1,
            "stalled-supplier exited 12".into(),
        ),
        (
            "a violation's zero exit",
            &violation_zero,
            1,
            "duplicate-credit exited 0".into(),
        ),
        (
            "a liveness control's zero exit",
            &control_zero,
            1,
            "stalled-supplier exited 0".into(),
        ),
        (
            "a liveness case without the final check",
            &lacks,
            2,
            "live-drain lacks -lncheck final".into(),
        ),
        (
            "a safety case with the final check",
            &adds,
            2,
            "put adds -lncheck final".into(),
        ),
        (
            "other coverage",
            &coverage,
            2,
            "put records coverage or a tier other than the runner's case".into(),
        ),
        (
            "another tier",
            &tier,
            2,
            "put records coverage or a tier other than the runner's case".into(),
        ),
    ];
    refused_rows(&rows);
}

/// A result's input digests must be those of the committed models and the generated configuration, and
/// each case's directory must retain the expected bytes, the target with the case's mutation applied
/// among them: a missing input, other bytes and a mutation case that retains its committed target are
/// each a tool failure naming the file.
#[test]
fn each_case_credits_only_from_its_own_retained_inputs() {
    let mutated = "publish-missing-range";
    let target = checkout().case(mutated).target.clone();
    let digest = |name: &'static str, file: &'static str, value: String| {
        move |fixture: &mut Fixture| {
            put(
                member_mut(fixture.result(name), "inputs"),
                file,
                text(&value),
            );
        }
    };
    let model = digest("publish-revoked", "Lifecycle.tla", ZEROS.to_owned());
    let configuration = hexdigest(b"CONSTANTS Frags = {1}\nSPECIFICATION Spec\n");
    let configuration = digest("put", "model.cfg", configuration);
    let retained = |file: &'static str, bytes: Option<&'static [u8]>| {
        move |fixture: &mut Fixture| {
            let files = fixture.inputs.get_mut("put").expect("put retains inputs");
            match bytes {
                Some(bytes) => files.insert(file.to_owned(), bytes.to_vec()),
                None => files.remove(file),
            };
        }
    };
    let (no_module, no_cfg) = (retained("Recovery.tla", None), retained("model.cfg", None));
    let other_module = retained("Recovery.tla", Some(b"---- MODULE Recovery ----\n====\n"));
    let other_cfg = retained("model.cfg", Some(b"SPECIFICATION Spec\n"));
    let committed = checkout().committed[&target].clone();
    assert_ne!(checkout().retained(mutated)[&target], committed);
    let unmutated = {
        let target = target.clone();
        move |fixture: &mut Fixture| {
            let files = fixture.inputs.get_mut(mutated).expect("retained inputs");
            files.insert(target.clone(), committed.clone());
        }
    };
    let rows: [Row<'_>; 7] = [
        (
            "an edited model",
            &model,
            2,
            "publish-revoked checked models or a configuration other than the committed ones"
                .into(),
        ),
        (
            "another configuration",
            &configuration,
            2,
            "put checked models or a configuration other than the committed ones".into(),
        ),
        (
            "a deleted module",
            &no_module,
            2,
            "put retains no Recovery.tla".into(),
        ),
        (
            "a deleted configuration",
            &no_cfg,
            2,
            "put retains no model.cfg".into(),
        ),
        (
            "a substituted module",
            &other_module,
            2,
            "put's retained Recovery.tla differs from the committed model".into(),
        ),
        (
            "a substituted configuration",
            &other_cfg,
            2,
            "put's retained model.cfg differs from the configuration the runner generates".into(),
        ),
        (
            "a mutation case retaining its committed target",
            &unmutated,
            2,
            format!(
                "{mutated}'s retained {target} differs from the committed model with the case's \
                 mutation applied"
            ),
        ),
    ];
    refused_rows(&rows);
}

/// A result's states must be two decimal counts: no states, or a log and a result that report zero
/// distinct states, is no explored state, a mismatch; another shape is malformed evidence.
#[test]
fn a_result_s_states_are_two_decimal_counts_of_an_explored_state() {
    let none = |fixture: &mut Fixture| set(fixture, "put", "states", Value::Null);
    let zero = |fixture: &mut Fixture| {
        fixture.rewrite("NoPublication", "tlc.log", |log| {
            log.replace("7 distinct", "0 distinct")
        });
        set(fixture, "NoPublication", "states", texts(&["10", "0"]));
    };
    let rows: [Row<'_>; 2] = [
        (
            "no states",
            &none,
            1,
            "put records no explored state".into(),
        ),
        (
            "zero distinct states",
            &zero,
            1,
            "NoPublication records no explored state".into(),
        ),
    ];
    refused_rows(&rows);
    let integer = |number: u64| Value::Integer(Integer::from(number));
    let shapes = [
        texts(&["x", "y"]),
        texts(&["5"]),
        Value::Array(vec![integer(10), integer(7)]),
        text("107"),
        texts(&["10", "-7"]),
        texts(&["10", "7.0"]),
        Value::Array(Vec::new()),
        integer(0),
        Value::Bool(false),
        text(""),
        object(Vec::new()),
    ];
    let mut fixture = Fixture::new();
    for states in shapes {
        eprintln!("states: {states:?}");
        set(&mut fixture, "put", "states", states);
        fixture.refused(2, "malformed evidence: put records the states");
    }
}

#[test]
fn a_recorded_time_other_than_a_finite_count_of_seconds_is_malformed_evidence() {
    let past = Integer::from_digits(false, &format!("1{}", "0".repeat(400))).expect("an integer");
    let times = [
        Value::Float(f64::INFINITY),
        Value::Float(f64::NAN),
        Value::Float(-1.0),
        text("1.0"),
        Value::Null,
        Value::Bool(true),
        Value::Integer(past),
    ];
    let mut fixture = Fixture::new();
    for seconds in times {
        eprintln!("seconds: {seconds:?}");
        set(&mut fixture, "put", "seconds", seconds);
        fixture.refused(2, "malformed evidence: put records");
    }
}
