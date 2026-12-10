//! The decision fault's form depends on whether the judge read the ledger row. Each group
//! pairs limited starts of the validity judge with one frozen case that records the fault at
//! that stage. Only the expected result comes from the witness. The command, evidence,
//! planting and stream dispositions come from each start. A second case compares a limited
//! and an unlimited run to the recorded completion on the same evidence.

use kestrike_tools::json::{self, Object, Value};

use super::super::judges::now;
use super::super::limits::{AddressSpace, compare, eligible, environment};
use super::super::support::{COMMIT, Document, PYTHON, document, object, text_of};
use super::{CASES, NAME, TEMPLATE, listed, row};

const PREFIX: &str = "cluster-stale-read.ks-cluster-link-faults.0001-sound.";

const FORMS: &[(&str, &[&str])] = &[
    (
        "judge-2/case-limit-256000.json",
        &[
            "judge-1/case-limit-258000-archive.json",
            "judge-2/case-limit-258000.json",
            "judge-3/case-limit-258000.json",
        ],
    ),
    (
        "judge-2/case-limit-258000.json",
        &[
            "address-space-228000",
            "address-space-236000",
            "address-space-238000",
        ],
    ),
    (
        "judge-2/case-limit-284000.json",
        &[
            "lc_all-c.address-space-286900",
            "lc_all-c.address-space-286900.stderr-broken",
            "lc_all-c.address-space-286900.stderr-full",
            "lc_all-c.address-space-286900.stderr-closed",
        ],
    ),
];

fn named(doc: &Document, start: &str) -> Object {
    let corpus = |id: &str| doc.rows().find(|r| text_of(r, "id") == id).unwrap();
    if start.starts_with("judge-") {
        let &(file, planting) = CASES.iter().find(|(file, _)| *file == start).unwrap();
        row(corpus(TEMPLATE), file, planting)
    } else {
        corpus(&format!("{PREFIX}{start}")).clone()
    }
}

fn same_evidence(input: &Object, witness: &Object) {
    for name in ["tool", "base", "edits", "args", "cwd"] {
        assert_eq!(input.get(name), witness.get(name), "{name}");
    }
    assert_eq!(environment(input), environment(witness));
    let left = input.get("start").and_then(object).unwrap();
    let right = witness.get("start").and_then(object).unwrap();
    for name in ["integers", "named", "sources", "stdout"] {
        assert_eq!(left.get(name), right.get(name), "{name}");
    }
}

#[test]
fn the_decision_fault_matches_the_recording_for_the_stage_reached() {
    listed();
    let (doc, _) = document(NAME);
    let archive = named(&doc, "address-space-256000");
    let since = now();
    let mut faults = Vec::new();
    for &(form, starts) in FORMS {
        let witness = named(&doc, form);
        for &start in starts {
            let input = named(&doc, start);
            same_evidence(&input, &witness);
            if environment(&input)
                .get(std::ffi::OsStr::new("LC_ALL"))
                .unwrap()
                == "C.UTF-8"
                && !eligible(&archive, &[])
            {
                continue;
            }
            let differences = compare(&doc, &input, &witness, &since, AddressSpace::Recorded);
            if !differences.is_empty() {
                faults.push(format!("{start} vs {form}: {}", differences.join("; ")));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn the_built_validity_judge_files_the_recorded_retry_receipt_under_the_script_limit() {
    let (doc, _) = document(NAME);
    let mut row = named(&doc, "judge-3/case-c3-decision-memoryerror.json");
    let Value::Object(oracle) = json::parse_unique(include_str!(
        "../../src/chaos_judges/core/retry_recorded.json"
    ))
    .unwrap() else {
        panic!("the recording is an object")
    };
    assert_eq!(text_of(&oracle, "commit"), COMMIT);
    assert_eq!(text_of(&oracle, "python"), PYTHON);
    assert_eq!(oracle.get("script"), row.get("tool"));
    assert_eq!(
        oracle.get("limit_bytes"),
        Some(&super::integer(409_600_000))
    );
    assert_eq!(
        super::member(&row, &["start", "address_space"]),
        &super::integer(400_000)
    );
    let Some(Value::Array(edits)) = row.get_mut("edits") else {
        panic!("the row holds edits")
    };
    let mut late = Object::new();
    late.insert(
        "path",
        Value::String("chaos/runs/cluster-stale-read/unread.txt".into()),
    );
    late.insert("text", Value::String("digest pass\n".into()));
    edits.push(Value::Object(late));
    let Some(Value::Array(written)) = row.get_mut("written") else {
        panic!("one receipt")
    };
    let [Value::Object(file)] = &mut written[..] else {
        panic!("one receipt")
    };
    file.insert(
        "text",
        Value::String(super::masked(text_of(&oracle, "receipt")).into()),
    );
    for key in ["stdout", "stderr", "exit"] {
        row.insert(key, oracle.get(key).unwrap().clone());
    }
    let differences = compare(&doc, &row, &row, &now(), AddressSpace::Recorded);
    assert!(differences.is_empty(), "{}", differences.join("; "));
}

#[test]
fn both_large_records_give_the_recorded_completion_with_and_without_the_limit() {
    listed();
    let (doc, _) = document(NAME);
    let completed = named(&doc, "judge-2/case-large-list-480000.json");
    let since = now();
    for start in [
        "lc_all-c.integers-20000000.address-space-380000",
        "judge-2/case-large-list-380000.json",
    ] {
        let input = named(&doc, start);
        same_evidence(&input, &completed);
        for limit in [AddressSpace::Recorded, AddressSpace::Unlimited] {
            let differences = compare(&doc, &input, &completed, &since, limit);
            assert!(
                differences.is_empty(),
                "{start}: {}",
                differences.join("; ")
            );
        }
    }
}
