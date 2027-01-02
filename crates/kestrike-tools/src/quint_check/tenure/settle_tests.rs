use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::*;
use crate::measure::sha256::hex;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

#[rustfmt::skip]
const CASES: [(&str, &str, &str, &str); 6] = [
    ("tenure-mutant-settle-adopts-record", "NoEpochReuse", "restartStep", "94f27cbaba7227e18c7028e61117bd4feac81ad43a6be8a8f38e2e06dc535263"),
    ("tenure-run-settleReachesFbAheadOfTheLateCopy", "runSafety", "recipe", "b4aeea99954ca432b9351094e0b9d20cb326dca40fc074614e37134376a82e80"),
    ("tenure-run-settleRefusesBehindTheLateCopy", "runSafety", "recipe", "c3c8271d4a029ce2cad22b99169accaa013536bd65166eb62528719183aaeee6"),
    ("tenure-run-settleRefusesBesideAPausedTwin", "runSafety", "recipe", "4617d1217428fe1a1f9406ee097e933b4aa84e44af50129e5e61fee013111b24"),
    ("tenure-run-settleEndsForTheResumeOfALandedBump", "runSafety", "recipe", "fb0bf254e39a61b86e9bd9cefefa3ca01815698049448e9eb7e95fbff39de346"),
    ("tenure-run-settleRefusesBehindASecondHostsBoundary", "runSafety", "recipe", "e95c65e3ca76a899f63b2f8c3130bb87e62a1cdfff4081929219551496f343b4"),
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_added_rows_place_the_settlement_s_cases_directly_ahead_of_the_further_ask() {
    let built = settle_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, CASES.map(|row| row.0));
    let family = super::cases::family_cases().unwrap();
    let behind = again_cases().unwrap().len()
        + pause_cases().unwrap().len()
        + doubt_cases().unwrap().len()
        + held_cases().unwrap().len()
        + asked_cases().unwrap().len()
        + 1;
    let ahead = &family[..family.len() - behind];
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let rows = &rows[..rows.len() - behind];
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-mutant-reclaim-fenced-without-mark";
    assert_eq!(after, [&[ahead][..], &names[..5]].concat());
}

#[test]
fn each_case_of_the_settlement_gives_its_argv_and_its_recorded_case_text() {
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for (case, (name, invariant, step, digest)) in settle_cases().unwrap().iter().zip(CASES) {
        let argv = DISPATCH.command(case, quint, evidence, Some(1), None);
        let argv: Vec<String> = argv
            .unwrap()
            .iter()
            .map(|arg| arg.to_str().unwrap().into())
            .collect();
        #[rustfmt::skip]
        let expected = [
            "quint", "verify", "case.qnt", "--main", "coreCase", "--server-endpoint", "127.0.0.1:1", "--backend",
            "tlc", "--tlc-config", "evidence/tlc.json", "--invariant", invariant, "--step", step,
        ];
        assert_eq!(argv, expected, "{name}");
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[1].0, "case.qnt", "{name}");
        assert_eq!(hex(inputs[1].1.as_bytes()), digest, "{name}");
    }
}

#[test]
fn the_settlement_s_edit_replaces_one_val_of_the_model() {
    let built = settle_cases().unwrap();
    let model = |case: &Case| {
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[0].0, "tenure.qnt");
        inputs[0].1.clone()
    };
    let (edited, plain) = (model(&built[0]), model(&built[1]));
    let (old, new) = SETTLE_ADOPTS;
    let counts = |text: &str| (text.matches(old).count(), text.matches(new).count());
    assert_eq!((counts(&plain), counts(&edited)), ((1, 0), (0, 1)));
}
