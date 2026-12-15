use crate::measuring::{Options, hold};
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
