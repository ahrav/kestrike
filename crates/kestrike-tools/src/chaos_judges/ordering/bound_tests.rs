#![cfg(target_os = "linux")]

use super::super::figure::{MOST_CONFIDENCE, MOST_RUNS};
use super::{
    Rounding, ceiling, floored, lgamma, lower_bound, percent, shortest, tail, written, yardstick,
};
use crate::measurement_frame::numbers_support::release;

/// The greatest relative distance of a tail or a bound from its recorded value on a host other than
/// the recording one, whose exponential, logarithms and power may differ from the recorded host's in
/// their last bit. It is a hundredth of the figure's slack.
const NEAR: f64 = 1e-9;

/// Whether this host is the one the values of `tail` and `lower_bound` were recorded on: aarch64 under
/// glibc 2.34.
fn recording_host() -> bool {
    std::env::consts::ARCH == "aarch64" && release() == Some(b"2.34".as_slice())
}

fn agrees(recorded: f64, got: f64, recording_host: bool) -> bool {
    if recording_host || recorded == 0.0 {
        return recorded.to_bits() == got.to_bits();
    }
    (recorded - got).abs() <= recorded.abs() * NEAR
}

#[test]
fn a_recorded_value_compares_bit_for_bit_on_the_recording_host_and_within_1e_9_elsewhere() {
    let recorded = 0.473_517_731_235_692_63_f64;
    let changed = f64::from_bits(recorded.to_bits() ^ 1);
    assert!(agrees(recorded, recorded, true));
    assert!(!agrees(recorded, changed, true));
    assert!(agrees(recorded, changed, false));
    assert!(!agrees(recorded, recorded * (1.0 + 2e-9), false));
    assert!(!agrees(0.0, f64::MIN_POSITIVE, false));
}

#[test]
fn log_gamma_is_zero_at_1_and_2_and_lanczos_sum_above_them() {
    let values = [
        (1.0, 0.0),
        (2.0, 0.0),
        (4.0, 1.7917594692280554),
        (5.0, 3.178053830347945),
        (6.0, 4.787491742782047),
        (171.0, 706.5730622457874),
        (1000.0, 5905.220423209181),
        (1000001.0, 12815518.384658169),
        (10000001.0, 151180965.48756957),
    ];
    for (x, value) in values {
        assert_eq!(lgamma(x).to_bits(), f64::to_bits(value), "{x}");
    }
}

#[test]
fn the_binomial_tail_sums_from_the_caught_count_up() {
    let values = [
        (1, 1000, 0.0005, 0.3935451771599719),
        (500, 1000, 0.45, 0.0008465492166191443),
        (3, 2999, 1e-06, 4.4809262889522835e-09),
        (7, 9, 0.5, 0.08984374999999985),
    ];
    for (caught, runs, rate, value) in values {
        let got = tail(caught, runs, rate);
        assert!(
            agrees(value, got, recording_host()),
            "{caught} of {runs}: {got:e}"
        );
    }
}

#[test]
fn the_lower_bound_is_0_without_a_catch_a_root_with_every_run_caught_and_a_bisection_between() {
    let values = [
        (0, 100, 0.95, 0.0),
        (100, 100, 0.95, 0.9704869503929601),
        (1, 1, 0.5, 0.5),
        (1, 1000, 0.95, 5.1291978909013346e-05),
        (500, 1000, 0.95, 0.47351773123569263),
        (999, 1000, 0.99, 0.9933803316043512),
        (3, 2999, 0.9999999, 2.8192635743355005e-06),
        (1, 10_000_000, 0.95, 5.129329345537935e-09),
        (5_000_000, 10_000_000, 0.975, 0.49969005252216403),
        (9_999_999, 10_000_000, 0.5, 0.9999998321653042),
        (2, 3, 0.8413447460685429, 0.2521319603817425),
    ];
    for (caught, runs, confidence, value) in values {
        let bound = lower_bound(caught, runs, confidence);
        assert!(
            agrees(value, bound, recording_host()),
            "{caught} of {runs} at {confidence}: {bound:e}"
        );
        assert!(bound <= caught as f64 / runs as f64);
    }
}

#[test]
fn the_lower_bound_lies_within_a_relative_1e_7_of_the_exact_bound_at_the_figure_s_limits() {
    // One catch has the closed form 1 - confidence^(1 / runs); each other exact bound is a bisection of
    // the binomial sum in decimals of 60 digits.
    let one = -(0.95_f64.ln() / MOST_RUNS as f64).exp_m1();
    let values = [
        (1, MOST_RUNS, 0.95, one),
        (5, MOST_RUNS, 0.95, 1.9701497680150176e-07),
        (1_234_567, MOST_RUNS, 0.95, 0.12328562212365882),
        (3, 2999, MOST_CONFIDENCE, 2.8192635748294605e-06),
        (5, 85_653, MOST_CONFIDENCE, 1.2323498021101772e-06),
    ];
    for (caught, runs, confidence, exact) in values {
        let bound = lower_bound(caught, runs, confidence);
        assert!(
            (bound / exact - 1.0).abs() <= 1e-7,
            "{caught} of {runs} at {confidence}: {bound:e} against {exact:e}"
        );
    }
}

#[test]
fn the_shortest_digits_of_a_value_between_two_equally_close_decimals_end_in_the_even_one() {
    let tie = f64::from_bits(0x3fe7_b210_0000_0000);
    assert_eq!(shortest(tie).unwrap(), ("7404861450195312".to_owned(), -1));
    assert_eq!(shortest(0.0001234).unwrap(), ("1234".to_owned(), -4));
    assert_eq!(shortest(1e16).unwrap(), ("1".to_owned(), 16));
    assert_eq!(shortest(5e-324).unwrap(), ("5".to_owned(), -324));
    assert_eq!(shortest(53.0).unwrap(), ("53".to_owned(), 1));
}

#[test]
fn a_proportion_is_written_to_nine_fraction_digits_or_nine_significant_digits_below_0_0001() {
    let (down, nearest) = (Rounding::Down, Rounding::Nearest);
    let values = [
        (0.95, down, 0.95),
        (0.123456789012, nearest, 0.123456789),
        (0.1234567895, nearest, 0.12345679),
        (0.1234567885, nearest, 0.123456788),
        (0.12345678851, nearest, 0.123456789),
        (0.1234567895, down, 0.123456789),
        (1.234567891234e-05, nearest, 1.23456789e-05),
        (1.234567895e-05, down, 1.23456789e-05),
        (0.9999999999, nearest, 1.0),
        (0.9999999999, down, 0.999999999),
        (1.0, nearest, 1.0),
        (0.0, nearest, 0.0),
        (-1.0, down, 0.0),
        (0.3333333333333333, nearest, 0.333333333),
        (0.6666666666666666, down, 0.666666666),
        (0.0001, nearest, 0.0001),
        (9.999999999e-05, down, 9.99999999e-05),
        (5e-324, nearest, 5e-324),
        (1.5e-10, down, 1.5e-10),
    ];
    for (value, rounding, held) in values {
        assert_eq!(
            written(value, rounding).unwrap().to_bits(),
            f64::to_bits(held),
            "{value} {rounding:?}"
        );
    }
}

#[test]
fn a_nan_is_written_as_itself_and_printed_by_its_name() {
    assert!(written(f64::NAN, Rounding::Nearest).unwrap().is_nan());
    assert!(written(f64::NAN, Rounding::Down).unwrap().is_nan());
    assert_eq!(percent(f64::NAN).unwrap(), "NaN%");
    assert_eq!(floored(f64::NAN).unwrap(), "NaN");
}

#[test]
fn a_confidence_below_1_prints_below_100_percent() {
    let values = [
        (0.5, "50%"),
        (0.95, "95%"),
        (0.975, "97.5%"),
        (0.999, "99.9%"),
        (0.9999999, "99.99999%"),
        (0.6180339887, "61.8033988%"),
        (0.8413447460685429, "84.1344746%"),
        (0.99999999999, "99.9999999%"),
    ];
    for (confidence, printed) in values {
        assert_eq!(percent(confidence).unwrap(), printed);
    }
}

#[test]
fn a_printed_bound_is_cut_down_to_four_significant_digits() {
    let values = [
        (0.0, "0"),
        (0.5, "0.5000"),
        (0.123456, "0.1234"),
        (0.99999, "0.9999"),
        (0.000123456, "0.0001234"),
        (9.99999e-05, "9.999e-5"),
        (1.28060917e-05, "1.280e-5"),
        (3e-10, "2.999e-10"),
        (1.0, "1.000"),
        (12345.678, "12340"),
        (0.1, "0.1000"),
    ];
    for (bound, printed) in values {
        assert_eq!(floored(bound).unwrap(), printed, "{bound}");
    }
}

#[test]
fn the_ceiling_of_a_rate_without_a_catch_is_rounded_up_to_one_decimal() {
    for (confidence, printed) in [
        (0.5, "0.7"),
        (0.95, "3"),
        (0.99, "4.7"),
        (0.9999999, "16.2"),
    ] {
        assert_eq!(ceiling(confidence).unwrap(), printed);
    }
}

/// The decimal digits of 2 to the power `exponent`.
fn power_of_two(exponent: u32) -> String {
    let mut digits = vec![1_u8];
    for _ in 0..exponent {
        let mut carry = 0;
        for digit in &mut digits {
            let doubled = *digit * 2 + carry;
            (*digit, carry) = (doubled % 10, doubled / 10);
        }
        if carry > 0 {
            digits.push(carry);
        }
    }
    digits
        .iter()
        .rev()
        .map(|digit| char::from(b'0' + digit))
        .collect()
}

/// Python 3.9.25 gave each row's quotient for `1 / (n * k ** (depth - 1))`, the expression of
/// `measured` in `chaos/judges/ordering/figure.py`.
#[test]
fn the_yardstick_is_the_quotient_python_gives_for_a_product_of_any_size() {
    let two = power_of_two;
    let ending = |digit: char| {
        let mut digits = two(1075);
        assert_eq!(digits.pop(), Some('8'));
        digits.push(digit);
        digits
    };
    let (ten_160, ten_400) = (
        format!("1{}", "0".repeat(160)),
        format!("1{}", "0".repeat(400)),
    );
    let nines = "9".repeat(4300);
    let rows: [(&str, &str, u64, f64); 29] = [
        ("20", "12", 1, 0.05),
        ("20", "12", 2, 0.004166666666666667),
        ("26", "20000", 3, 9.615384615384615e-11),
        ("1", "1", 3, 1.0),
        (&two(53), "12", 2, 9.25185853854297e-18),
        ("9007199254740993", "1", 1, 1.1102230246251564e-16),
        ("9007199254740993", "3", 2, 3.700743415417188e-17),
        (&two(64), "12", 1, 5.421010862427522e-20),
        ("20", &two(64), 2, 2.7105054312137612e-21),
        ("1152921504606859321", "1", 1, 8.673617379883943e-19),
        ("7", &ten_160, 2, 1.4285714285714287e-161),
        ("3", &two(537), 2, 7.409195831616925e-163),
        (&two(1074), "1", 1, 5e-324),
        (&two(58), &two(508), 3, 5e-324),
        (&ending('7'), "1", 1, 5e-324),
        (&two(1075), "1", 1, 0.0),
        (&ending('9'), "1", 1, 0.0),
        (&ten_400, "1", 1, 0.0),
        (&nines, &nines, 3, 0.0),
        ("2", &nines, 1, 0.5),
        (&two(543), &two(545), 2, 0.0),
        (&two(576), &two(544), 2, 0.0),
        ("3", &two(1020), 2, 2.9667651446762683e-308),
        ("3", &two(1021), 2, 1.4833825723381344e-308),
        ("7", &two(1021), 2, 6.35735388144915e-309),
        ("5", &two(1040), 2, 1.697596633e-314),
        ("18014398509481986", &two(968), 2, 2.2250738585072014e-308),
        ("18014398509481987", &two(968), 2, 2.225073858507201e-308),
        ("3", &two(1073), 2, 5e-324),
    ];
    for (at, (n, k, depth, quotient)) in rows.into_iter().enumerate() {
        let gave = yardstick(n, k, depth);
        assert_eq!(gave.to_bits(), quotient.to_bits(), "row {at}: {gave:e}");
    }
}
