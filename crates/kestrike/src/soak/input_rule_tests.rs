//! The text of a refused operator input: the input's name, then the values its check admits.

use super::bound::{OperatorInputError, operator_reservations, rule};

#[test]
fn an_invalid_input_s_line_states_the_values_its_check_admits() {
    for (name, admitted) in [
        ("KESTRIKE_N_REG", "a count from 1 to 32766"),
        ("KESTRIKE_N_RESV", "2"),
        ("KESTRIKE_T_REPORT", "a count of microseconds above zero"),
        ("KESTRIKE_T_PA", "a count of microseconds above zero"),
        (
            "KESTRIKE_T_REPORT or KESTRIKE_T_PA",
            "each a count of microseconds above zero",
        ),
        ("KESTRIKE_N_RETRY", "a count above zero, up to 4294967295"),
        (
            "KESTRIKE_SERVING_WINDOW_US",
            "a count of microseconds above KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT and KESTRIKE_CLOCK_ERROR_US together",
        ),
        (
            "KESTRIKE_REPORT_PERIOD_US",
            "a count of microseconds above zero",
        ),
        (
            "KESTRIKE_CLOCK_ERROR_US",
            "a count of microseconds, zero included",
        ),
        (
            "KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT or KESTRIKE_CLOCK_ERROR_US",
            "counts of microseconds whose sum stays below 18446744073709551616",
        ),
    ] {
        assert_eq!(rule(name), admitted, "{name}");
        assert_eq!(
            OperatorInputError::Invalid(name).to_string(),
            format!("invalid {name}: {admitted}")
        );
    }
    assert_eq!(
        OperatorInputError::Missing("KESTRIKE_N_REG").to_string(),
        "missing KESTRIKE_N_REG"
    );
}

#[test]
fn the_registrant_rule_s_range_is_the_range_the_reservation_check_admits() {
    let with = |registrants: &'static str| {
        operator_reservations(move |name| {
            Ok(match name {
                "KESTRIKE_N_REG" => registrants,
                "KESTRIKE_N_RESV" => "2",
                _ => "1",
            }
            .to_owned())
        })
    };
    assert!(with("1").is_ok() && with("32766").is_ok());
    for outside in ["0", "32767"] {
        assert_eq!(
            with(outside),
            Err(OperatorInputError::Invalid("KESTRIKE_N_REG")),
            "{outside}"
        );
    }
}
