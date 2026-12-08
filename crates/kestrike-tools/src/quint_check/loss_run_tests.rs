//! The loss replay checks native cases against the recording.

use std::path::Path;

use super::super::{Evidence, changed, compare_end, compare_evidence, read_rows_with_count, top};
use super::native;
use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::quint_check::case_tests::{fields, object, text};
use crate::quint_check::{Case, DISPATCH, End, LoadedCases};

const DOCUMENT: &str = include_str!("loss_run_recorded.json");
const CASES: usize = 158;
const ROWS: usize = 195;
const CONTROL_LABELS_SHA256: &str =
    "16a1b1d785693a53ccb79452efa236c51ff75ada35ef1f7690e722ab2b553368";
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
    ("quint/loss.qnt", "e053180de18c8f7d23685331719eb6c6ba670652"),
    (
        "crates/kestrike/src/failover/loss_replay_fixtures",
        "2afd50f344762b4a3b8d90e72b23df1a4d8ce806",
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

fn replay(
    input: &str,
    mut execute: impl FnMut(&Object, &Object, &Case, &LoadedCases<'_>, &Path) -> Option<(End, Evidence)>,
) -> Result<(usize, usize, usize), String> {
    let value = json::parse_unique(input).map_err(|error| error.to_string())?;
    let Value::Object(document) = value else {
        return Err("the loss recording must be an object".into());
    };
    check_provenance(&document)?;
    let rows = read_rows_with_count(input, ROWS)?;
    let labels: String = rows[CASES..]
        .iter()
        .map(|row| string(object(row), "label").unwrap())
        .flat_map(|label| [label, "\n"])
        .collect();
    if hexdigest(labels.as_bytes()) != CONTROL_LABELS_SHA256 {
        return Err("loss control labels differ".into());
    }
    let source = top().join("quint");
    let loaded = DISPATCH.load_cases(&source).map_err(|e| e.to_string())?;
    let lineup: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|case| case.fields().family == "loss")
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
            Some(case) if **case != recorded || case.fields().name != label => {
                return Err(format!("{label}: differs from the loss roster at {index}"));
            }
            Some(case) => case,
            None if recorded.fields().family == "loss" => &recorded,
            None => return Err(format!("{label}: refused a case outside the loss family")),
        };
        let Some((end, evidence)) = execute(&document, row, case, &loaded, &source) else {
            continue;
        };
        executed += 1;
        match &end {
            End::Passed(_) => accepted += 1,
            _ => refused += 1,
        }
        compare_end(row, end)
            .and_then(|()| compare_evidence(row, evidence))
            .map_err(|error| format!("{label}: {error}"))?;
    }
    if executed != rows.len() {
        return Err(format!("executed {executed} of {} loss rows", rows.len()));
    }
    Ok((executed, accepted, refused))
}

fn run(
    document: &Object,
    row: &Object,
    case: &Case,
    loaded: &LoadedCases<'_>,
    source: &Path,
) -> Option<(End, Evidence)> {
    Some(native(document, row, case, loaded, source))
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
    let unstarted = |_: &Object, _: &Object, _: &Case, _: &LoadedCases<'_>, _: &Path| {
        panic!("invalid corpus started a case");
    };
    assert_eq!(
        replay(&omitted, unstarted),
        Err("expected 195 rows, got 194".into())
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
        replay(DOCUMENT, |_, _, _, _, _| None),
        Err("executed 0 of 195 loss rows".into())
    );
}

#[test]
fn loss_replay_detects_a_missing_native_output() {
    let result = replay(DOCUMENT, |doc, row, case, loaded, source| {
        let (end, mut found) = native(doc, row, case, loaded, source);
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
        replay(&changed, run),
        Err("loss-typecheck: result differs".into())
    );
}

#[test]
fn loss_native_cases_match_frozen_python_through_the_fixture_binding_boundary() {
    let (mut passed, mut refused) = (0, 0);
    let result = replay(DOCUMENT, |doc, row, case, loaded, source| {
        let (end, evidence) = native(doc, row, case, loaded, source);
        if case.fields().name == "loss-replay" && string(row, "label") != Some("replay-setting") {
            assert_eq!(
                end,
                End::Failed("loss-replay: the loss replay requires committed traces".into())
            );
            assert!(evidence.made && evidence.files.is_empty());
            assert!(evidence.stdout.is_empty() && evidence.stderr.is_empty());
            return None;
        }
        match end {
            End::Passed(_) => passed += 1,
            _ => refused += 1,
        }
        Some((end, evidence))
    });
    assert_eq!(result, Err("executed 183 of 195 loss rows".into()));
    assert_eq!((passed, refused), (157, 26));
}
