use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

/// Each row gives a case, its invariant, the action its command steps under, and the SHA-256 of its `case.qnt`.
#[rustfmt::skip]
const CASES: [(&str, &str, &str, &str); 6] = [
    ("tenure-mark-safety", "markSafety", "markStep",
     "55e09485e5c23939bec9adbce16955b94bc16496ed152c5dea803dfe37d22a8c"),
    ("tenure-reach-witnessMarkLandsOverRelisting", "unreached", "markStep",
     "652e2a5ec37a36410c177f9141c8d87772eeaae8a4af8bce1ed709f3ca2d7848"),
    ("tenure-reach-witnessMarkSettled", "unreached", "markStep",
     "95ec78439edece29be6f2c6d60562c2b8e1c0e2a001431bffc3d11661e1cb1bf"),
    ("tenure-run-markInDoubtSettlesAheadOfTheLoopsNextStep", "runSafety", "recipe",
     "03f465895a8f047f1be2b8921ba132824c3730c088cc70ebc290c52d25db8bba"),
    ("tenure-run-lateLastMarkOverARelistingMeetsTheTakeoversPreempt", "runSafety", "recipe",
     "bd8f8fea4337bef436b801473316969fe533317df283fec1cc1791c81b0de493"),
    ("tenure-run-markInDoubtSettlesAheadOfTheLoopsNextStep-goes-on-with-no-write-back", "SettledMarkNeverLands", "recipe",
     "fa624e31db44a97411a087e689189d001854b05597bb95a7aed7fd6ee5593707"),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_added_rows_place_the_cases_of_a_mark_in_doubt_directly_ahead_of_the_cases_of_a_held_listing()
{
    let built = doubt_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let behind = held_cases().unwrap().len() + asked_cases().unwrap().len() + 1;
    let ahead = &family[..family.len() - behind];
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let (next, rows) = (rows[rows.len() - behind], &rows[..rows.len() - behind]);
    assert_eq!(
        (next.name.as_str(), next.after.as_str()),
        ("tenure-list-safety", names[5])
    );
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-run-activationWriteStandsAheadOfTheTenure-commands-at-the-boundary";
    assert_eq!(after, [&[ahead][..], &names[..5]].concat());
}

#[test]
fn each_case_of_a_mark_in_doubt_starts_at_the_reclaim_root_and_gives_its_argv_and_its_recorded_case_text()
 {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, invariant, step, digest)) in doubt_cases().unwrap().iter().zip(CASES) {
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
fn the_control_of_a_mark_in_doubt_replaces_one_val_of_the_model_and_lands_behind_the_settle() {
    let built = doubt_cases().unwrap();
    let model = |case: &Case| {
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[0].0, "tenure.qnt");
        inputs[0].1.clone()
    };
    let (plain, edited) = (model(&built[3]), model(&built[5]));
    let (old, new) = GOES_ON_WITH_NO_WRITE_BACK;
    let counts = |text: &str| (text.matches(old).count(), text.matches(new).count());
    assert_eq!((counts(&plain), counts(&edited)), ((1, 0), (0, 1)));
    let run = &built[3].fields().recipe;
    let control = &built[5].fields().recipe;
    assert_eq!(control[..8], run[..8]);
    assert_eq!(control[8..], ["markLand"]);
}
