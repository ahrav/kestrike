use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::selector::serve;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn served_at(top: &Path, args: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(top, &args, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 streams");
    (code, text(out), text(err))
}

fn document(args: &[&str]) -> Value {
    let (code, out, err) = served_at(&top(), args);
    assert_eq!((code, err.as_str()), (0, ""), "{args:?}");
    assert!(
        out.ends_with('\n') && out.matches('\n').count() == 1,
        "{out:?}"
    );
    json::parse(out.trim_end()).expect("the document is JSON")
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is no object"),
    }
}

#[test]
fn the_inventory_document_is_the_declared_inventory_with_its_ignores() {
    let inventory = document(&["inventory"]);
    let Value::String(baseline) = member(&inventory, "baseline") else {
        panic!("a baseline");
    };
    assert_eq!(baseline.len(), 40);
    assert!(matches!(
        member(member(&inventory, "miri"), "ignored"),
        Value::Array(_)
    ));
}

#[test]
fn the_registry_document_keys_each_gap_by_its_row() {
    let registry = document(&["registry", "--today", "9999-01-01"]);
    let Value::Array(rows) = member(&registry, "rows") else {
        panic!("the rows");
    };
    assert!(!rows.is_empty());
    let Value::Array(gaps) = member(&registry, "policy_gaps") else {
        panic!("the gaps");
    };
    let quarantined = rows
        .iter()
        .filter(|row| matches!(member(row, "class"), Value::String(class) if *class == "flaky-quarantine"))
        .count();
    assert_eq!(
        gaps.len(),
        quarantined,
        "every quarantine row has expired by 9999"
    );
    for gap in gaps {
        for key in ["cfg", "target", "id", "gap"] {
            assert!(matches!(member(gap, key), Value::String(_)), "{key}");
        }
    }
    let (code, out, err) = served_at(&top(), &["registry", "--today", "9999-1-1"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: unexpected ValueError: Invalid isoformat string: '9999-1-1'\n"
    );
}

#[test]
fn the_summaries_document_holds_each_target_s_counts_and_names() {
    let scratch = Scratch::new("selector-documents");
    let run = scratch.0.join("run.txt");
    let text = concat!(
        "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123abcd)\n",
        "test a::one ... ok\n",
        "test a::two ... ignored\n",
        "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    );
    fs::write(&run, text).expect("the run is written");
    let output = run.to_str().expect("UTF-8");
    let summaries = document(&["summaries", "--output", output]);
    let target = member(&summaries, "kestrike");
    assert_eq!(
        json::line(target),
        r#"{"lines": 1, "passed": 1, "failed": 0, "ignored": 1, "filtered": 0, "ok": ["a::one"], "FAILED": [], "ignored_names": ["a::two"]}"#
    );
    fs::write(&run, "test result: nonsense\n").expect("the run is written");
    let (code, out, err) = served_at(&top(), &["summaries", "--output", output]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: malformed summary in <listing>: 'test result: nonsense'\n"
    );
}

#[test]
fn the_harness_document_names_a_lane_s_harness_and_refuses_another_lane() {
    let inventory = document(&["inventory"]);
    let Value::Object(lanes) = member(&inventory, "qualified") else {
        panic!("the qualified map");
    };
    let mut kinds = Vec::new();
    for (name, lane) in lanes.iter() {
        let Value::Object(lane) = lane else { continue };
        if lane.get("target").is_none() {
            continue;
        }
        let harness = document(&["harness", "--module", name.to_str().expect("UTF-8")]);
        kinds.push(json::line(member(&harness, "harness")));
    }
    assert!(kinds.iter().any(|kind| kind == "\"libtest\""), "{kinds:?}");
    for (lane, kind) in [
        ("campaigns", "custom"),
        ("search", "libtest"),
        ("isa-x86-64", "libtest"),
    ] {
        let harness = document(&["harness", "--module", lane]);
        assert_eq!(
            member(&harness, "harness"),
            &Value::String(kind.into()),
            "{lane}"
        );
    }
    assert!(
        kinds
            .iter()
            .all(|kind| kind == "\"libtest\"" || kind == "\"custom\""),
        "{kinds:?}"
    );
    let (code, out, err) = served_at(&top(), &["harness", "--module", "nowhere"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: the qualified cfg needs --module naming a test lane; 'nowhere' is not one\n"
    );
}

#[test]
fn the_judged_document_exits_0_whatever_the_report_s_code() {
    let scratch = Scratch::new("selector-judged");
    let absent = scratch.0.join("absent.txt");
    let absent = absent.to_str().expect("UTF-8");
    let (code, out, err) = served_at(
        &top(),
        &[
            "judged",
            "--cfg",
            "loom",
            "--module",
            "credit_model",
            "--list",
            absent,
            "--ignored",
            absent,
            "--output",
            absent,
            "--exit",
            "0",
        ],
    );
    assert_eq!((code, err.as_str()), (0, ""));
    let judged = json::parse(out.trim_end()).expect("JSON");
    assert_eq!(json::line(member(member(&judged, "report"), "code")), "2");
    assert_eq!(member(&judged, "summaries"), &Value::Null);
}
