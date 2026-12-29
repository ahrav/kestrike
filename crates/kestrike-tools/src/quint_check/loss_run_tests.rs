//! The loss replay checks native cases against the recording.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;

use super::super::{Evidence, changed, compare_end, compare_evidence, read_rows_with_count, top};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{fields, object, text};
use crate::quint_check::recorded_tests;
use crate::quint_check::{Case, DISPATCH, End, LoadedCases};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("loss_run_recorded.json");
const CASES: usize = 159;
const ROWS: usize = CASES + CONTROL_LABELS.len();
const CONTROL_LABELS: &[&str] = &[
    "self-test-76-loss-replay",
    "self-test-77-loss-replay",
    "self-test-78-loss-replay",
    "self-test-79-loss-replay",
    "self-test-80-loss-replay",
    "self-test-116-loss-replay",
    "self-test-117-loss-replay",
    "self-test-118-loss-replay",
    "self-test-119-loss-replay",
    "self-test-120-loss-replay",
    "self-test-121-loss-replay",
    "self-test-236-loss-mutant-host-loss-flips",
    "self-test-237-loss-mutant-token-omits-shard",
    "typecheck-error-text",
    "typecheck-exit-one",
    "typecheck-setting",
    "replay-setting",
    "unknown-setting",
    "mutation-target-missing",
    "mutation-target-repeated",
    "checked-exit-one",
    "checked-no-ok-marker",
    "checked-two-terminals",
    "checked-no-states",
    "checked-zero-distinct",
    "checked-queued-states",
    "checked-wrong-depth",
    "recipe-wrong-depth",
    "violation-zero-exit",
    "violation-no-marker",
    "violation-wrong-terminal",
    "violation-initial-state",
    "violation-misordered-states",
    "violation-at-prefix-end",
    "violation-beyond-bound",
    "violation-short-recipe",
    "child-incomplete-exit",
];
/// The runner refuses these rows before it starts a child and reports a null child status; the
/// recording holds status 0 for each.
const UNSTARTED: &[&str] = &[
    "typecheck-setting",
    "replay-setting",
    "unknown-setting",
    "mutation-target-missing",
    "mutation-target-repeated",
];
const MODEL: (&str, &str) = ("quint/loss.qnt", "5f3e877efa59bdb0665177218468ee5906710bfe");
const BASE: &str = "adfcc54988a85e8ee29c842a6f4edcae1a692f75";
const PINS: &[(&str, &str)] = &[
    ("quint/check.py", "8747df080ea10438b2836b802fe1524cc37038d0"),
    (
        "quint/loss_check.py",
        "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
    ),
    (
        "quint/loss_fixtures.py",
        "6090775aae059e5aebc25f1fd39c11fddb252a50",
    ),
    MODEL,
    (
        "crates/kestrike/src/failover/loss_replay_fixtures",
        "8a6f72835452616a84d5cee96d20926509b0cb52",
    ),
    ("judge_recorded", "969952eb696fb1dce854043dbdac268e125daf13"),
    ("run_recorded", "5edd6a6ef2344811dd49d5088162e3f5a0a1f322"),
];

fn string<'a>(document: &'a Object, key: &str) -> Option<&'a str> {
    match document.get(key) {
        Some(Value::String(value)) => value.to_str(),
        _ => None,
    }
}

fn check_provenance(document: &Object) -> Result<(), String> {
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("missing recorded head".into());
    };
    if string(head, "commit") != Some(BASE)
        || string(head, "python") != Some("3.9.25")
        || string(head, "blob") != Some(PINS[0].1)
    {
        return Err("loss recording revision, interpreter or runner differs".into());
    }
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("missing loss recording inputs".into());
    };
    if blobs.len() != PINS.len() {
        return Err("loss recording input count differs".into());
    }
    for &(name, pinned) in PINS {
        if string(blobs, name) != Some(pinned) {
            return Err(format!("loss recording input differs: {name}"));
        }
    }
    Ok(())
}

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the opened file is no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `replay_at` counts a row when `execute` calls `start` exactly once and returns `Some`.
fn replay_at(
    root: &Path,
    input: &str,
    mut execute: impl FnMut(&Case, &mut dyn FnMut() -> (End, Evidence)) -> Option<(End, Evidence)>,
) -> Result<(usize, usize, usize), String> {
    let value = json::parse_unique(input).map_err(|error| error.to_string())?;
    let Value::Object(document) = value else {
        return Err("the loss recording must be an object".into());
    };
    check_provenance(&document)?;
    let rows = read_rows_with_count(input, ROWS)?;
    if !rows[CASES..]
        .iter()
        .map(|row| string(object(row), "label").unwrap())
        .eq(CONTROL_LABELS.iter().copied())
    {
        return Err("loss control labels differ".into());
    }
    for value in &rows {
        let row = object(value);
        let case = object(row.get("case").unwrap());
        if !string(case, "name")
            .is_some_and(|name| crate::paths::single(std::ffi::OsStr::new(name)))
        {
            return Err(format!(
                "{}: recorded case name is not a file name",
                text(row.get("label").unwrap())
            ));
        }
    }
    let model = regular(&root.join(MODEL.0)).map_err(|error| format!("{}: {error}", MODEL.0))?;
    let actual = blob_id::<sha1::Sha1>(&model);
    if actual != MODEL.1 {
        return Err(format!(
            "{} is blob {actual}, recorded {}: the loss recording is the frozen Python record, and the model differs from it",
            MODEL.0, MODEL.1
        ));
    }
    let source = root.join("quint");
    let loaded = DISPATCH.load_cases(&source).map_err(|e| e.to_string())?;
    let lineup: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|case| case.fields().family == "loss")
        .filter(|case| !crate::quint_check::names_tests::added(&case.fields().name))
        .collect();
    if lineup.len() != CASES {
        return Err(format!("expected {CASES} loss cases, got {}", lineup.len()));
    }
    let (mut executed, mut accepted, mut refused) = (0, 0, 0);
    for (index, value) in rows.iter().enumerate() {
        let row = object(value);
        let label = text(row.get("label").unwrap());
        let recorded = Case::try_from(fields(row.get("case").unwrap()))
            .map_err(|error| format!("{label}: {error}"))?;
        let case = match lineup.get(index) {
            Some(case) => {
                recorded_tests::departs(case.fields(), recorded.fields())?;
                if case.fields().name != label {
                    return Err(format!("{label}: differs from the loss roster at {index}"));
                }
                case
            }
            None if recorded.fields().family == "loss" => &recorded,
            None => return Err(format!("{label}: refused a case outside the loss family")),
        };
        let mut starts = 0usize;
        let mut start = || {
            starts += 1;
            isolated_native(&document, row, case, &loaded, &source)
        };
        let returned = execute(case, &mut start);
        let (end, evidence) = match (starts, returned) {
            (0, None) => continue,
            (1, Some(found)) => found,
            (0, Some(_)) => return Err(format!("{label}: evidence returned without a start")),
            (1, None) => return Err(format!("{label}: started and returned no evidence")),
            (count, _) => return Err(format!("{label}: started {count} times")),
        };
        executed += 1;
        match &end {
            End::Passed(_) => accepted += 1,
            _ => refused += 1,
        }
        let status = if UNSTARTED.contains(&label) {
            if evidence.status != Value::Null {
                return Err(format!(
                    "{label}: a child started ahead of the recorded refusal"
                ));
            }
            Value::Integer(0u64.into())
        } else {
            evidence.status.clone()
        };
        compare_end(row, end, &status)
            .and_then(|()| compare_evidence(row, evidence))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    if executed != rows.len() {
        return Err(format!("executed {executed} of {} loss rows", rows.len()));
    }
    Ok((executed, accepted, refused))
}

fn isolated_native(
    document: &Object,
    row: &Object,
    case: &Case,
    loaded: &LoadedCases<'_>,
    source: &Path,
) -> (End, Evidence) {
    let root = Scratch::new("loss-replay-root");
    let model_source = root.0.join("quint");
    symlink(source, &model_source).unwrap();
    symlink(source.with_file_name("crates"), root.0.join("crates")).unwrap();
    if string(row, "label") == Some("self-test-119-loss-replay") {
        fs::create_dir(root.0.join("_apalache-out")).unwrap();
    }
    super::native(document, row, case, loaded, &model_source)
}

fn isolated(name: &str) -> bool {
    super::isolated_in(module_path!(), name)
}

fn replay(
    input: &str,
    execute: impl FnMut(&Case, &mut dyn FnMut() -> (End, Evidence)) -> Option<(End, Evidence)>,
) -> Result<(usize, usize, usize), String> {
    replay_at(&top(), input, execute)
}

#[test]
fn loss_replay_rejects_a_missing_row_wrong_provenance_and_zero_calls() {
    let omitted = changed(DOCUMENT, |_, rows| {
        rows.pop().unwrap();
    });
    let substituted = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[CASES] else {
            panic!("expected a control")
        };
        row.insert("label", Value::String("different-control".into()));
    });
    let missing_log = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[0] else {
            panic!("expected a case")
        };
        let Some(Value::Object(files)) = row.get_mut("files") else {
            panic!("expected recorded files")
        };
        files.remove("quint.log").unwrap();
    });
    let wrong = changed(DOCUMENT, |doc, _| {
        let Some(Value::Object(head)) = doc.get_mut("recorded") else {
            panic!("expected a recording header");
        };
        let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
            panic!("expected recorded input identities");
        };
        blobs.insert("quint/loss_check.py", Value::String("0".repeat(40).into()));
    });
    let invalid_name = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[CASES] else {
            panic!("expected a control");
        };
        let Some(Value::Object(case)) = row.get_mut("case") else {
            panic!("expected a case");
        };
        case.insert("name", Value::String("../not-a-case-leaf".into()));
    });
    let nul_name = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[CASES] else {
            panic!("expected a control");
        };
        let Some(Value::Object(case)) = row.get_mut("case") else {
            panic!("expected a case");
        };
        case.insert("name", Value::String("not\0a-case-leaf".into()));
    });
    let other_case = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[0] else {
            panic!("expected a case")
        };
        let Some(Value::Object(case)) = row.get_mut("case") else {
            panic!("expected a case");
        };
        case.insert("extra", Value::String("changed".into()));
    });
    let faulted = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[0] else {
            panic!("expected a case")
        };
        row.insert("fault", Value::String("planted".into()));
    });
    let relabelled = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[0] else {
            panic!("expected a case")
        };
        row.insert("label", Value::String("different-case".into()));
    });
    fn unstarted(_: &Case, _: &mut dyn FnMut() -> (End, Evidence)) -> Option<(End, Evidence)> {
        panic!("invalid corpus started a case");
    }
    let refused = replay(&other_case, unstarted).unwrap_err();
    let named = format!("loss-typecheck{}", recorded_tests::DIFFERS);
    assert!(refused.starts_with(&named), "{refused}");
    assert_eq!(
        replay(&faulted, unstarted),
        Err("loss-typecheck: the row records a fault".into())
    );
    assert_eq!(
        replay(&relabelled, unstarted),
        Err("different-case: differs from the loss roster at 0".into())
    );
    assert_eq!(
        replay(&omitted, unstarted),
        Err("expected 196 rows, got 195".into())
    );
    assert_eq!(
        replay(&substituted, unstarted),
        Err("loss control labels differ".into())
    );
    assert_eq!(
        replay(&missing_log, unstarted),
        Err("loss-typecheck: recorded quint.log missing".into())
    );
    assert_eq!(
        replay(&wrong, unstarted),
        Err("loss recording input differs: quint/loss_check.py".into())
    );
    assert_eq!(
        replay(&invalid_name, unstarted),
        Err("self-test-76-loss-replay: recorded case name is not a file name".into())
    );
    assert_eq!(
        replay(&nul_name, unstarted),
        Err("self-test-76-loss-replay: recorded case name is not a file name".into())
    );
    assert_eq!(
        replay(DOCUMENT, |_, _| None),
        Err("executed 0 of 196 loss rows".into())
    );
}

#[test]
fn a_failed_run_differs_from_a_row_of_an_incomplete_or_a_stopped_one() {
    let compared = |class: &str| {
        let row = r#"{"status": 1, "code": 1, "result": null, "refusal": ["CLASS", "no"]}"#;
        let row = json::parse_unique(&row.replace("CLASS", class)).unwrap();
        let status = Value::Integer(1u64.into());
        compare_end(object(&row), End::Failed("no".into()), &status)
    };
    assert_eq!(compared("RuntimeError"), Ok(()));
    for class in ["Incomplete", "SystemExit"] {
        let differs = Err("failure refusal differs".into());
        assert_eq!(compared(class), differs, "{class}");
    }
}

#[test]
fn loss_replay_refuses_a_changed_live_model_before_starting_a_case() {
    let root = Scratch::new("loss-replay-model");
    let model = b"module loss {}\n";
    fs::create_dir(root.0.join("quint")).unwrap();
    fs::write(root.0.join(MODEL.0), model).unwrap();
    let actual = blob_id::<sha1::Sha1>(model);
    assert_eq!(
        replay_at(&root.0, DOCUMENT, |_, _| panic!(
            "model drift started a case"
        )),
        Err(format!(
            "{} is blob {actual}, recorded {}: the loss recording is the frozen Python record, and the model differs from it",
            MODEL.0, MODEL.1
        ))
    );
}

#[test]
fn loss_replay_refuses_a_linked_live_model_before_starting_a_case() {
    let root = Scratch::new("loss-replay-linked-model");
    fs::create_dir(root.0.join("quint")).unwrap();
    symlink(top().join(MODEL.0), root.0.join(MODEL.0)).unwrap();
    let refused = io::Error::from_raw_os_error(libc::ELOOP);
    assert_eq!(
        replay_at(&root.0, DOCUMENT, |_, _| panic!(
            "a linked model started a case"
        )),
        Err(format!("{}: {refused}", MODEL.0))
    );
}

#[test]
fn loss_replay_counts_a_row_by_its_one_start() {
    if !isolated("loss_replay_counts_a_row_by_its_one_start") {
        return;
    }
    let twice = replay(DOCUMENT, |_, start| {
        start();
        Some(start())
    });
    assert_eq!(twice, Err("loss-typecheck: started 2 times".into()));
    let unstarted = replay(DOCUMENT, |_, _| {
        let evidence = Evidence {
            status: Value::Null,
            stdout: String::new(),
            stderr: String::new(),
            made: false,
            files: Object::new(),
        };
        Some((End::Stopped(0), evidence))
    });
    assert_eq!(
        unstarted,
        Err("loss-typecheck: evidence returned without a start".into())
    );
    let dropped = replay(DOCUMENT, |_, start| {
        start();
        None
    });
    assert_eq!(
        dropped,
        Err("loss-typecheck: started and returned no evidence".into())
    );
}

#[test]
fn loss_replay_compares_the_child_status_of_a_started_row_and_of_an_unstarted_row() {
    if !isolated("loss_replay_compares_the_child_status_of_a_started_row_and_of_an_unstarted_row") {
        return;
    }
    let dropped = replay(DOCUMENT, |_, start| {
        let (end, mut found) = start();
        found.status = Value::Null;
        Some((end, found))
    });
    assert_eq!(
        dropped,
        Err("loss-typecheck: child status differs: recorded 0, observed null".into())
    );
    let rows = read_rows_with_count(DOCUMENT, ROWS).unwrap();
    let unstarted = rows
        .iter()
        .position(|row| UNSTARTED.contains(&text(object(row).get("label").unwrap())))
        .unwrap();
    let mut index = 0;
    let started = replay(DOCUMENT, |_, start| {
        let (end, mut found) = start();
        if index == unstarted {
            assert_eq!(found.status, Value::Null);
            found.status = Value::Integer(0u64.into());
        }
        index += 1;
        Some((end, found))
    });
    assert_eq!(
        started,
        Err("typecheck-setting: a child started ahead of the recorded refusal".into())
    );
}

#[test]
fn a_line_on_the_runner_s_standard_error_is_captured_and_refused() {
    if !isolated("a_line_on_the_runner_s_standard_error_is_captured_and_refused") {
        return;
    }
    let loud = changed(DOCUMENT, |doc, _| {
        let quint = text(doc.get("quint").unwrap());
        let quint = format!("{quint}echo 'a line' >> /proc/$PPID/fd/2\n");
        doc.insert("quint", Value::String(quint.into()));
    });
    let mut stderr = String::new();
    let refused = replay(&loud, |_, start| {
        let (end, found) = start();
        stderr.clone_from(&found.stderr);
        Some((end, found))
    });
    assert_eq!(stderr, "a line\n");
    assert_eq!(refused, Err("loss-typecheck: stderr differs".into()));
}

#[test]
fn loss_replay_detects_a_missing_native_output() {
    if !isolated("loss_replay_detects_a_missing_native_output") {
        return;
    }
    let result = replay(DOCUMENT, |case, start| {
        let (end, mut found) = start();
        assert_eq!(case.fields().name, "loss-typecheck");
        found
            .files
            .remove("quint.log")
            .expect("the native runner wrote the log");
        Some((end, found))
    });
    assert_eq!(
        result,
        Err("loss-typecheck: output quint.log missing".into())
    );
}

#[test]
fn loss_replay_detects_a_changed_expected_verdict_after_native_execution() {
    if !isolated("loss_replay_detects_a_changed_expected_verdict_after_native_execution") {
        return;
    }
    let unchanged = changed(DOCUMENT, |_, _| {});
    assert_eq!(
        json::parse_unique(&unchanged).unwrap(),
        json::parse_unique(DOCUMENT).unwrap()
    );
    let changed = changed(DOCUMENT, |_, rows| {
        let Value::Object(row) = &mut rows[0] else {
            panic!("expected a row")
        };
        let Some(Value::Object(result)) = row.get_mut("result") else {
            panic!("expected a passing result")
        };
        result.insert("returncode", Value::Integer(1u64.into()));
    });
    assert_eq!(
        replay(&changed, |_, start| Some(start())),
        Err("loss-typecheck: result differs".into())
    );
}

#[test]
fn loss_native_cases_match_frozen_python_verdicts_and_files() {
    if !isolated("loss_native_cases_match_frozen_python_verdicts_and_files") {
        return;
    }
    assert_eq!(
        replay(DOCUMENT, |_, start| Some(start())),
        Ok((ROWS, 160, 36))
    );
}
