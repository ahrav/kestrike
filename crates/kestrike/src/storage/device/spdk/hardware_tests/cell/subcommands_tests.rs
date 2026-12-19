use std::ffi::OsString;

use super::subcommands::{LISTED, Started, Subcommand, chosen, lane, list, started};
use super::units;

const WORDS: [&str; 11] = [
    "measure",
    "merge",
    "owner",
    "start",
    "stop",
    "fill",
    "check",
    "kinds-measure",
    "kinds-owner",
    "kinds-start",
    "kinds-stop",
];

fn words(given: &[&str]) -> Vec<OsString> {
    given.iter().map(OsString::from).collect()
}

#[test]
fn each_word_names_its_subcommand_and_that_subcommand_names_the_case_of_its_command() {
    let named: Vec<&str> = Subcommand::ALL.iter().map(|sub| sub.word()).collect();
    assert_eq!(named, WORDS);
    let cases = [
        "measure::measure",
        "merge::merge",
        "commands::owner",
        "commands::start",
        "commands::stop",
        "commands::fill",
        "commands::check",
        "binding::kinds::measure",
        "binding::kinds::owner",
        "binding::kinds::start",
        "binding::kinds::stop",
    ];
    for (sub, case) in Subcommand::ALL.into_iter().zip(cases) {
        assert_eq!(chosen(&words(&[sub.word()])), Ok(sub), "{}", sub.word());
        let full = format!("storage::device::spdk::hardware_tests::cell::{case}");
        assert_eq!(sub.case_name(), full, "{}", sub.word());
    }
    assert_eq!(Subcommand::Owner.case_name(), units::OWNER_CASE);
}

#[test]
fn no_word_another_word_or_a_second_word_gives_the_list_with_the_usage_status() {
    let listed = list();
    assert_eq!(
        listed,
        format!(
            "kestrike-measure: give one subcommand of {}",
            WORDS.join(", ")
        )
    );
    let refused: [&[&str]; 7] = [
        &[],
        &["measures"],
        &["Measure"],
        &["--exact"],
        &[""],
        &["measure", "measure"],
        &["owner", "--nocapture"],
    ];
    for given in refused {
        assert_eq!(chosen(&words(given)), Err(listed.clone()), "{given:?}");
    }
    assert_eq!(LISTED, 2);
}

#[test]
fn an_owner_unit_runs_the_subcommand_in_the_binary_s_form_and_the_exact_case_in_a_case_s() {
    let launch = (&[][..], &[][..]);
    for (owner, word) in [
        (units::OWNER_CASE, "owner"),
        (Subcommand::KindsOwner.case_name().as_str(), "kinds-owner"),
    ] {
        let binary = units::cased_words(
            "unit",
            1,
            launch,
            "/x/kestrike-measure",
            (owner, Started::Binary),
        );
        let at = binary
            .iter()
            .position(|said| said == "/x/kestrike-measure")
            .unwrap();
        assert_eq!(binary[at + 1..], [word.to_owned()], "{owner}");
        let case = units::cased_words(
            "unit",
            1,
            launch,
            "/x/kestrike-test",
            (owner, Started::Case),
        );
        let at = case
            .iter()
            .position(|said| said == "/x/kestrike-test")
            .unwrap();
        let libtest = [
            "--exact",
            owner,
            "--test-threads=1",
            "--ignored",
            "--nocapture",
        ];
        assert_eq!(case[at + 1..], libtest.map(str::to_owned), "{owner}");
        assert_eq!(binary[..at], case[..at], "{owner}");
    }
    let unnamed = "storage::device::spdk::hardware_tests::cell::commands::paired";
    assert_eq!(lane(unnamed, Started::Binary), [unnamed.to_owned()]);
    assert!(chosen(&words(&[unnamed])).is_err());
    assert_eq!(started(), Started::Case);
}
