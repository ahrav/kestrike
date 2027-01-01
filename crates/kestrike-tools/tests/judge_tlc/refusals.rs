//! `judge` refuses a run whose identity record, recorded command, exit, results header or per-case
//! result breaks a rule, with the code of the rule's verdict and a reason that names the broken
//! property. Every row edits one field of the healthy fixture.

use std::fs::{self, DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::Path;

use kestrike_tools::json::{self, Integer, Value};
use kestrike_tools::judge_tlc::READ_BOUND;
use kestrike_tools::python::hexdigest;

use super::fixture::{
    Fixture, REVISION, Row, checkout, member, member_mut, object, parsed, put, refused_rows, text,
    texts,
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
    let runner = |fixture: &mut Fixture| {
        put(
            member_mut(&mut fixture.identity, "models"),
            "tla_check",
            text(ZEROS),
        );
    };
    let legacy = |fixture: &mut Fixture| {
        put(
            member_mut(&mut fixture.identity, "models"),
            "check.py",
            text(ZEROS),
        );
    };
    let rows: [Row<'_>; 7] = [
        ("another jar", &sha, 2, "the jar".into()),
        ("another jar version", &version, 2, "the jar".into()),
        ("another Java", &java, 2, "java reports".into()),
        (
            "another JDK tree",
            &tree,
            2,
            "the JDK install tree is neither of the declared ones: sha256 ".into(),
        ),
        (
            "a model changed since the identity",
            &models,
            2,
            "the models changed since the identity was taken".into(),
        ),
        (
            "another runner source digest",
            &runner,
            2,
            "the models changed since the identity was taken".into(),
        ),
        (
            "an identity binding the retired script",
            &legacy,
            2,
            "the models changed since the identity was taken".into(),
        ),
    ];
    refused_rows(&rows);
}

/// Another worker count, a command without its tier, another interpreter and a missing `tlc.argv` are
/// each a tool failure, and `judge` gives a `tlc.argv` that is not UTF-8 the missing command's reason.
/// `judge` reports an unresolved output path when a link in the path points to itself.
#[test]
fn the_recorded_command_is_held_to_the_lane_s_command() {
    let workers = |fixture: &mut Fixture| word(fixture, "--workers", "1");
    let untiered = |fixture: &mut Fixture| {
        let argv = fixture.argv.as_mut().expect("a command");
        argv.retain(|word| word != "--tier" && word != "pr");
    };
    let shell = |fixture: &mut Fixture| {
        fixture.argv.as_mut().expect("a command")[0] = "sh".to_owned();
    };
    let old = |fixture: &mut Fixture| {
        let argv = fixture.argv.as_mut().expect("a command");
        argv.splice(
            ..3,
            ["/usr/bin/python3".to_owned(), "tla/check.py".to_owned()],
        );
    };
    let tool = |fixture: &mut Fixture| {
        fixture.argv.as_mut().expect("a command")[2] = "judge-tlc".to_owned();
    };
    let launcher = |fixture: &mut Fixture| {
        fixture.argv.as_mut().expect("a command")[1] = "tool.sh".to_owned();
    };
    let missing = |fixture: &mut Fixture| fixture.argv = None;
    let rows: [Row<'_>; 7] = [
        ("another worker count", &workers, 2, "the lane ran".into()),
        (
            "a command without its tier",
            &untiered,
            2,
            "the lane ran".into(),
        ),
        ("another interpreter", &shell, 2, "the lane ran".into()),
        ("the retired command", &old, 2, "the lane ran".into()),
        ("another tool", &tool, 2, "the lane ran".into()),
        ("another launcher", &launcher, 2, "the lane ran".into()),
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
    let judged = fixture.refused(2, "names a path that does not resolve: ");
    let reason = judged.reason();
    assert!(reason.starts_with("the lane's command ["), "{reason}");
    let resolve = format!("names a path that does not resolve: symlink loop from {output}");
    assert!(reason.ends_with(&resolve), "{reason}");
}

/// A record's jar path that holds a lone surrogate behind a link loop is malformed evidence, code 2,
/// because the lookup of the whole path encodes every component. The same loop ahead of an encodable
/// name is a path that does not resolve.
#[test]
fn a_link_loop_ahead_of_a_lone_surrogate_in_the_record_s_jar_is_malformed_evidence() {
    let mut fixture = Fixture::new();
    let looped = fixture.scratch("loop");
    symlink(&looped, &looped).expect("the loop is made");
    let spelled = json::line(&text(looped.to_str().expect("UTF-8")));
    let mut jar = |tail: &str| {
        let path = parsed(format!("{}/{tail}\"", spelled.trim_end_matches('"')).as_bytes());
        *member_mut(member_mut(&mut fixture.identity, "jar"), "path") = path;
        fixture.refused(2, "").reason()
    };
    let malformed = jar(r"\ud800");
    assert!(malformed.starts_with("malformed evidence: "), "{malformed}");
    let unresolved = jar("x");
    assert!(
        unresolved.contains("names a path that does not resolve: "),
        "{unresolved}"
    );
}

/// The runner's exit 124, 130 or 143 is an interrupted run, incomplete with the completion `timeout`;
/// another nonzero exit but 120 is an outcome mismatch.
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

/// The runner's exit 120 says that a write to one of its streams failed, which is no outcome of a
/// case: a tool failure with the completion `tool failure`, whatever `results.json` holds. The
/// runner's last such write is its closing line, behind a whole `results.json`, so the fixture's
/// results name each case of the profile as passed. A judge that reads the exit as a refused case
/// ends at code 1, and one that takes whole results in the place of the exit credits the run.
#[test]
fn a_failed_stream_write_of_the_runner_is_a_tool_failure_whatever_its_results_hold() {
    let mut fixture = Fixture::new();
    fixture.exit = 120;
    let failed = "the runner exited 120: a write to one of its streams failed, which is no outcome of a case";
    let judged = fixture.refused(2, failed);
    assert_eq!(member(&judged.receipt, "completion"), &text("tool failure"));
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
    let simulated = |fixture: &mut Fixture| {
        let words = command(fixture, "put");
        let at = words.len() - 3;
        words.insert(at, text("-simulate"));
    };
    let another_jar = |fixture: &mut Fixture| command(fixture, "put")[4] = text("/opt/other.jar");
    let coverage =
        |fixture: &mut Fixture| set(fixture, "put", "coverage", Value::Array(Vec::new()));
    let tier = |fixture: &mut Fixture| {
        fixture.scheduled();
        set(fixture, "put", "tier", text("scheduled"));
    };
    let rows: [Row<'_>; 11] = [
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
            "a random simulation",
            &simulated,
            2,
            "put ran ['java', ".into(),
        ),
        (
            "a run of another jar",
            &another_jar,
            2,
            "put ran ['java', ".into(),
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

fn made_dir(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A `pins.txt` that is not UTF-8 or is a directory makes an otherwise credited run a tool failure
/// that credits no case. For an already refused run, the judge appends the receipt input's error to
/// the reason behind `; `.
#[test]
fn an_unreadable_receipt_input_is_a_tool_failure_with_no_case() {
    let mut fixture = Fixture::new();
    let rows: [(&str, i64, bool, &str); 3] = [
        ("bytes that are not UTF-8", 0, false, ""),
        ("a directory", 0, true, ""),
        (
            "an interrupted run",
            124,
            false,
            "the run was interrupted (exit 124); ",
        ),
    ];
    for (label, exit, directory, lead) in rows {
        eprintln!("row: {label}");
        fixture.exit = exit;
        fixture.write();
        let pins = fixture.evidence.join("pins.txt");
        fs::remove_file(&pins).expect("pins.txt is removed");
        let tail = if directory {
            made_dir(&pins);
            format!("[Errno 21] Is a directory: '{}'", pins.display())
        } else {
            fs::write(&pins, b"\xff\n").expect("pins.txt writes");
            "pins.txt is not UTF-8 from byte 0".to_owned()
        };
        let judged = fixture.judged();
        let reason = format!("{lead}a receipt input is unreadable: {tail}");
        judged.refused(2, &reason);
        assert_eq!(judged.reason(), reason);
        assert_eq!(member(&judged.report, "cases"), &object(Vec::new()));
        let bounds = member(&judged.receipt, "bounds");
        assert_eq!(member(bounds, "cases"), &object(Vec::new()));
        assert_eq!(member(&judged.receipt, "completion"), &text("tool failure"));
    }
}

#[test]
fn a_commit_record_is_bound_by_its_digest_and_one_of_another_commit_credits_no_case() {
    let mut fixture = Fixture::new();
    fixture.write();
    let record = fixture.evidence.join("commit.txt");
    let bound = |judged: &super::fixture::Judged, digest: &str| {
        let inputs = member(&judged.receipt, "inputs");
        assert_eq!(member(inputs, "commit.txt"), &text(digest));
    };
    fs::write(&record, format!("{REVISION}\n")).expect("the lane's record");
    let judged = fixture.judged();
    assert_eq!(member(&judged.report, "credited"), &Value::Bool(true));
    assert_eq!(member(&judged.receipt, "completion"), &text("completed"));
    bound(
        &judged,
        "3ef4d655ed1629fe130e2db4fc2f8c81db29f4d724bcb84859139844e76e0df2",
    );
    let ran = "0123456789abcdef0123456789abcdef01234567";
    for moved in [
        format!("{ran}\n"),
        REVISION.to_owned(),
        String::new(),
        format!("{REVISION}\n\n"),
    ] {
        fs::write(&record, &moved).expect("another record");
        let judged = fixture.judged();
        let reason = format!(
            "commit.txt holds \"{}\", and the receipt's revision is '{REVISION}': the lane ran on another commit than the receipt would name",
            moved.escape_default()
        );
        judged.refused(2, &reason);
        assert_eq!(judged.reason(), reason);
        assert_eq!(member(&judged.report, "cases"), &object(Vec::new()));
        assert_eq!(member(&judged.receipt, "completion"), &text("tool failure"));
        bound(&judged, &hexdigest(moved.as_bytes()));
    }
    let elsewhere = fixture.scratch("record");
    fs::write(&elsewhere, format!("{REVISION}\n")).expect("the link's target");
    fs::remove_file(&record).expect("the record leaves");
    symlink(&elsewhere, &record).expect("the record is a link");
    let judged = fixture.judged();
    judged.refused(
        2,
        "a receipt input is unreadable: commit.txt is a symbolic link",
    );
    let inputs = member(&judged.receipt, "inputs");
    assert!(matches!(inputs, Value::Object(inputs) if inputs.get("commit.txt").is_none()));
}

/// `planted` replaces the evidence file `below` with a link to a copy of its bytes, a directory, or a
/// sparse file one byte past [`READ_BOUND`].
fn planted(fixture: &Fixture, below: &str, kind: &str) {
    let path = fixture.evidence.join(below);
    let copy = fixture.scratch("copy");
    fs::copy(&path, &copy).expect("the file is copied");
    fs::remove_file(&path).expect("the file is removed");
    match kind {
        "link" => symlink(&copy, &path).expect("the link is made"),
        "directory" => made_dir(&path),
        _ => {
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .expect("the file is made");
            file.set_len(READ_BOUND + 1).expect("the file grows");
        }
    }
}

/// The evidence reader refuses a link, a directory and a file past [`READ_BOUND`] at `tlc.argv` and at
/// a case's `tlc.log`; the reason is the reader's caller's prefix followed by the read error. A link's
/// target holds the bytes the evidence records, so only the reader's refusal fails the run.
#[test]
fn an_evidence_input_that_is_no_regular_file_within_the_bound_is_refused() {
    let larger = format!("larger than {READ_BOUND} bytes");
    for (below, lead) in [
        ("tlc.argv", "the lane recorded no runner command or exit: "),
        ("tlc/put/tlc.log", "put has no tlc.log: "),
    ] {
        for kind in ["link", "directory", "sparse"] {
            eprintln!("row: {below} {kind}");
            let mut fixture = Fixture::new();
            fixture.write();
            planted(&fixture, below, kind);
            let path = fixture.evidence.join(below);
            let tail = match kind {
                "link" => format!("{below} is a symbolic link"),
                "directory" => format!("[Errno 21] Is a directory: '{}'", path.display()),
                _ => larger.clone(),
            };
            fixture.judged().refused(2, &format!("{lead}{tail}"));
        }
    }
}
