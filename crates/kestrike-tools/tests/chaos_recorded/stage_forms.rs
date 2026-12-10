//! The decision fault's form depends on whether the judge read the ledger row. Each group
//! pairs limited starts of the validity judge with one frozen case that records the fault at
//! that stage. Only the expected result comes from the witness. The command, evidence,
//! planting, limit and stream dispositions come from each start.

use kestrike_tools::json::Object;

use super::super::judges::now;
use super::super::limits::{compare, eligible, environment};
use super::super::support::{document, object, text_of};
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
    (
        "judge-2/case-large-list-284000.json",
        &[
            "lc_all-c.integers-20000000.address-space-292000",
            "lc_all-c.integers-20000000.address-space-292000.stderr-broken",
            "lc_all-c.integers-20000000.address-space-292000.stderr-full",
            "lc_all-c.integers-20000000.address-space-292000.stderr-closed",
            "lc_all-c.integers-20000000.address-space-380000",
            "judge-2/case-large-list-292000.json",
            "judge-2/case-large-list-380000.json",
        ],
    ),
];

fn same_evidence(input: &Object, witness: &Object) {
    for name in ["tool", "base", "edits", "args", "cwd"] {
        assert_eq!(input.get(name), witness.get(name), "{name}");
    }
    assert_eq!(environment(input), environment(witness));
    let start = |r: &Object| r.get("start").and_then(object).unwrap().clone();
    let (left, right) = (start(input), start(witness));
    for name in ["integers", "named", "sources", "stdout"] {
        assert_eq!(left.get(name), right.get(name), "{name}");
    }
}

#[test]
fn the_decision_fault_matches_the_recording_for_the_stage_reached() {
    listed();
    let (doc, _) = document(NAME);
    let corpus = |id: &str| doc.rows().find(|r| text_of(r, "id") == id).unwrap();
    let case = |file: &str| {
        let &(name, planting) = CASES.iter().find(|(name, _)| *name == file).unwrap();
        row(corpus(TEMPLATE), name, planting)
    };
    let archive = corpus(&format!("{PREFIX}address-space-256000"));
    let since = now();
    let mut faults = Vec::new();
    for &(form, starts) in FORMS {
        let witness = case(form);
        for &start in starts {
            let input = if start.starts_with("judge-") {
                case(start)
            } else {
                corpus(&format!("{PREFIX}{start}")).clone()
            };
            same_evidence(&input, &witness);
            if environment(&input)
                .get(std::ffi::OsStr::new("LC_ALL"))
                .unwrap()
                == "C.UTF-8"
                && !eligible(archive, &[])
            {
                continue;
            }
            let differences = compare(&doc, &input, &witness, &since);
            if !differences.is_empty() {
                faults.push(format!("{start} vs {form}: {}", differences.join("; ")));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
