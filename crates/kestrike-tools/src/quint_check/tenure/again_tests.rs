use std::path::{Path, PathBuf};

use super::*;
use crate::quint_check::names_tests::ADDED;
use crate::quint_check::{Case, DISPATCH};

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_added_rows_place_the_cases_of_a_further_ask_directly_ahead_of_the_cases_of_a_pause() {
    let built = again_cases().unwrap();
    let names: Vec<&str> = built.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(
        names,
        [
            "tenure-run-againCommitsAheadOfTheFirstAsk",
            "tenure-run-againRefusesBehindItsOwnFirstAsk",
            "tenure-run-againRefusesBesideAPausedTwin",
            "tenure-run-againRefusesBesideAPausedTwin-goes-on-by-a-read",
        ]
    );
    let family = super::cases::family_cases().unwrap();
    let behind = pause_cases().unwrap().len()
        + doubt_cases().unwrap().len()
        + held_cases().unwrap().len()
        + asked_cases().unwrap().len()
        + 1;
    let ahead = &family[..family.len() - behind];
    assert_eq!(ahead[ahead.len() - built.len()..], built);
    assert_eq!(
        family[family.len() - behind].fields().name,
        "tenure-pause-safety"
    );
    let rows: Vec<_> = ADDED.iter().filter(|row| row.family == "tenure").collect();
    let (first, rows) = (rows[rows.len() - behind], &rows[..rows.len() - behind]);
    assert_eq!(
        (first.name.as_str(), first.after.as_str()),
        ("tenure-pause-safety", names[3])
    );
    let rows = &rows[rows.len() - names.len()..];
    let added: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(added, names);
    let after: Vec<&str> = rows.iter().map(|row| row.after.as_str()).collect();
    let ahead = "tenure-run-settleRefusesBehindASecondHostsBoundary";
    assert_eq!(after, [&[ahead][..], &names[..3]].concat());
}

#[test]
fn the_control_of_a_further_ask_replaces_one_val_of_the_model() {
    let built = again_cases().unwrap();
    let model = |case: &Case| {
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        assert_eq!(inputs[0].0, "tenure.qnt");
        inputs[0].1.clone()
    };
    let (plain, edited) = (model(&built[2]), model(&built[3]));
    let (old, new) = AGAIN_GOES_ON;
    let counts = |text: &str| (text.matches(old).count(), text.matches(new).count());
    assert_eq!((counts(&plain), counts(&edited)), ((1, 0), (0, 1)));
}
