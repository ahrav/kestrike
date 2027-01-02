use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

/// Each row gives a case, its invariant, the action its command steps under, and the SHA-256 of its `case.qnt`.
#[rustfmt::skip]
const CASES: [(&str, &str, &str, &str); 4] = [
    ("tenure-ask-safety", "reclaimSafety", "askStep",
     "a0e45fc04b48b89993cfdc6c8a8e89749b2986b826bbb60b38f24b27a09a0d6f"),
    ("tenure-reach-witnessAskedBehindDetach", "unreached", "askStep",
     "7454fbd2c3bf17feea17fa4c4985d735f41eac3409f30dce355edbc16a105c9c"),
    ("tenure-run-goneWaitsForTheAttachAskedAgain", "runSafety", "recipe",
     "fbfdadb30eafe4f9690adacb9b86a2689460e520db2c518f8b58518df87e4236"),
    ("tenure-run-goneWaitsForTheAttachAskedAgain-gone-does-not-wait", "EndedAttachNeverRetires", "recipe",
     "dc114482af8ef7b91bce2285027ad0033216414ee52e2d9c767417e4aa54caca"),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_added_rows_place_the_cases_of_a_second_attach_request_directly_ahead_of_the_handoff_replay()
{
    let built = asked_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let (last, ahead) = family.split_last().unwrap();
    assert_eq!(last.fields().name, "tenure-handoff-replay");
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let (last, rows) = rows.split_last().unwrap();
    assert_eq!(
        (last.name.as_str(), last.after.as_str()),
        ("tenure-handoff-replay", names[3])
    );
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-run-goneWaitsForTheHeldListing-gone-asks-the-view-alone";
    assert_eq!(after, [&[ahead][..], &names[..3]].concat());
}

#[test]
fn each_case_of_a_second_attach_request_starts_at_the_reclaim_root_and_gives_its_argv_and_its_recorded_case_text()
 {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, invariant, step, digest)) in asked_cases().unwrap().iter().zip(CASES) {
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
fn the_control_of_a_second_attach_request_replaces_one_def_of_the_model_and_marks_gone_ahead_of_its_landing()
 {
    let built = asked_cases().unwrap();
    let model = |case: &Case| {
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[0].0, "tenure.qnt");
        inputs[0].1.clone()
    };
    let (plain, edited) = (model(&built[2]), model(&built[3]));
    let (old, new) = GONE_DOES_NOT_WAIT;
    let counts = |text: &str| (text.matches(old).count(), text.matches(new).count());
    assert_eq!((counts(&plain), counts(&edited)), ((1, 0), (0, 1)));
    let run = &built[2].fields().recipe;
    let control = &built[3].fields().recipe;
    assert_eq!(control[..9], run[..9]);
    #[rustfmt::skip]
    assert_eq!(control[9..], ["markGone(2)", "askLands(2)", "readListing", "pollEntries"]);
    #[rustfmt::skip]
    assert_eq!(run[9..], [
        "askLands(2)", "detachAgain(2)", "detachDone(2)", "markGone(2)", "readListing", "pollEntries",
    ]);
}
