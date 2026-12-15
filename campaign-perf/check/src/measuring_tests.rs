use std::ffi::OsString;
use std::path::Path;

use crate::measuring::{Options, hold, measure_command};
use crate::samples::Saturation;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_three_options_read_in_any_order() {
    let options = Options::parse(&words("--seed 2 --limit-s 1800 --bytes 68719476736"));
    let read = Options {
        bytes: 68_719_476_736,
        seed: 2,
        limit_s: 1800,
    };
    assert_eq!(options, Ok(read));
}

#[test]
fn a_missing_repeated_unknown_or_malformed_option_is_refused() {
    for text in [
        "--bytes 1 --seed 1",
        "--bytes 1 --seed 1 --limit-s 1 --seed 2",
        "--bytes 1 --seed 1 --limit-s 1 --cycle 1",
        "--bytes 1 --seed 1 --limit-s",
        "--bytes +1 --seed 1 --limit-s 1",
        "--bytes 1 --seed -1 --limit-s 1",
        "--bytes 1 --seed 1 --limit-s 18446744073709551616",
    ] {
        assert!(Options::parse(&words(text)).is_err(), "{text}");
    }
}

#[test]
fn a_saturation_with_hits_and_no_error_row_holds() {
    let counted = Saturation {
        gets: 5,
        hits: 4,
        errors: 0,
        first_error: None,
    };
    hold("run", &counted);
}

#[test]
#[should_panic(expected = "1 of the saturation's 5 get rows read error, the first at line 9")]
fn an_error_get_row_of_the_saturation_fails_the_assertion() {
    let counted = Saturation {
        gets: 5,
        hits: 4,
        errors: 1,
        first_error: Some(9),
    };
    hold("run", &counted);
}

#[test]
#[should_panic(expected = "the saturation's 3 get rows hold no hit")]
fn a_saturation_with_no_hit_fails_the_assertion() {
    let counted = Saturation {
        gets: 3,
        hits: 0,
        errors: 0,
        first_error: None,
    };
    hold("run", &counted);
}

#[test]
fn the_measure_command_sets_the_cell_s_names_and_removes_every_inherited_one() {
    let cell = vec![
        ("KESTRIKE_CELL_RUN".to_owned(), "run".to_owned()),
        (
            "KESTRIKE_CELL_CLASS".to_owned(),
            "characterization".to_owned(),
        ),
    ];
    let inherited = ["KESTRIKE_CELL_TARGETS", "KESTRIKE_CELL_RUN", "PATH"].map(OsString::from);
    let command = measure_command(Path::new("/measure"), &cell, &[], inherited.into_iter());
    let envs: Vec<(String, Option<String>)> = command
        .get_envs()
        .map(|(name, value)| {
            let text = |text: &std::ffi::OsStr| text.to_string_lossy().into_owned();
            (text(name), value.map(text))
        })
        .collect();
    let wanted = [
        (
            "KESTRIKE_CELL_CLASS".to_owned(),
            Some("characterization".to_owned()),
        ),
        ("KESTRIKE_CELL_RUN".to_owned(), Some("run".to_owned())),
        ("KESTRIKE_CELL_TARGETS".to_owned(), None),
    ];
    assert_eq!(envs, wanted);
    let arguments: Vec<_> = command.get_args().collect();
    let case = "storage::device::spdk::hardware_tests::cell::measure::measure";
    assert_eq!(arguments, ["--ignored", "--exact", case, "--nocapture"]);
}

#[test]
fn the_measure_command_passes_the_caller_s_no_iommu_allowance_and_sets_none_unasked() {
    let name = "KESTRIKE_ALLOW_NO_IOMMU";
    let envs =
        |allowed: &[(String, OsString)], inherited: &[&str]| -> Vec<(String, Option<String>)> {
            let inherited = inherited.iter().map(OsString::from);
            let command = measure_command(Path::new("/measure"), &[], allowed, inherited);
            command
                .get_envs()
                .map(|(name, value)| {
                    let text = |text: &std::ffi::OsStr| text.to_string_lossy().into_owned();
                    (text(name), value.map(text))
                })
                .collect()
        };
    let allowed = [(name.to_owned(), OsString::from("1"))];
    assert_eq!(
        envs(&allowed, &[name]),
        [(name.to_owned(), Some("1".to_owned()))]
    );
    assert_eq!(
        envs(&allowed, &[]),
        [(name.to_owned(), Some("1".to_owned()))]
    );
    assert!(envs(&[], &[]).is_empty());
}
