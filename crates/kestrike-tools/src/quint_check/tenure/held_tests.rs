use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

/// Each row gives a case, its invariant, the action its command steps under, and the SHA-256 of its `case.qnt`.
#[rustfmt::skip]
const CASES: [(&str, &str, &str, &str); 4] = [
    ("tenure-list-safety", "reclaimSafety", "listStep",
     "09b5f118369d89679306a2316fb125505c3b5e078392e3bceea9d42a08625e1d"),
    ("tenure-reach-witnessTwoListingsHeld", "unreached", "listStep",
     "34696664eca5111db365930126d329b171f6b3e13f476bc763da99778e6b63b6"),
    ("tenure-run-goneWaitsForTheHeldListing", "runSafety", "recipe",
     "8145ae807f605c54bc4b758f26e8a4fc71460a113e3efd6f514d436f304cab67"),
    ("tenure-run-goneWaitsForTheHeldListing-gone-asks-the-view-alone", "EndedAttachNeverRetires", "recipe",
     "cfa67df9a2c4c57681f57ab9be4e0471a20047227a9a69e54e80b9a1e3672a6d"),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_added_rows_place_the_cases_of_a_held_listing_directly_ahead_of_the_cases_of_a_second_attach_request()
 {
    let built = held_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let behind = asked_cases().unwrap().len() + 1;
    let ahead = &family[..family.len() - behind];
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let (next, rows) = (rows[rows.len() - behind], &rows[..rows.len() - behind]);
    assert_eq!(
        (next.name.as_str(), next.after.as_str()),
        ("tenure-ask-safety", names[3])
    );
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-run-markInDoubtSettlesAheadOfTheLoopsNextStep-goes-on-with-no-write-back";
    assert_eq!(after, [&[ahead][..], &names[..3]].concat());
}

#[test]
fn each_case_of_a_held_listing_starts_at_the_reclaim_root_and_gives_its_argv_and_its_recorded_case_text()
 {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, invariant, step, digest)) in held_cases().unwrap().iter().zip(CASES) {
        let argv = DISPATCH.command(case, quint, evidence, Some(1), None);
        let argv: Vec<String> = argv
            .unwrap()
            .iter()
            .map(|arg| arg.to_str().unwrap().into())
            .collect();
        #[rustfmt::skip]
        let expected = [
            "quint", "verify", "case.qnt", "--main", "coreCase", "--server-endpoint", "127.0.0.1:1", "--backend",
            "tlc", "--tlc-config", "evidence/tlc.json", "--invariant", invariant, "--init", "caseInit", "--step", step,
        ];
        assert_eq!(argv, expected, "{name}");
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[1].0, "case.qnt", "{name}");
        assert!(inputs[1].1.contains(RECLAIM_INIT), "{name}");
        assert_eq!(hex(inputs[1].1.as_bytes()), digest, "{name}");
    }
}

#[test]
fn the_control_of_a_held_listing_replaces_one_def_of_the_model_and_marks_gone_ahead_of_the_second_view()
 {
    let built = held_cases().unwrap();
    let model = |case: &Case| {
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[0].0, "tenure.qnt");
        inputs[0].1.clone()
    };
    let (plain, edited) = (model(&built[2]), model(&built[3]));
    let (old, new) = GONE_ASKS_THE_VIEW_ALONE;
    let counts = |text: &str| (text.matches(old).count(), text.matches(new).count());
    assert_eq!((counts(&plain), counts(&edited)), ((1, 0), (0, 1)));
    let run = &built[2].fields().recipe;
    let control = &built[3].fields().recipe;
    assert_eq!(control[..9], run[..9]);
    assert_eq!(control[9..], ["markGone(3)", "viewNext", "pollEntries"]);
    assert_eq!(run[9..], ["viewNext", "pollEntries", "markGone(3)"]);
}
