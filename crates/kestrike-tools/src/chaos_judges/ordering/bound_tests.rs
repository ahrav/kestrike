use super::{ceiling, floored, lgamma, lower_bound, percent, tail, written};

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
        assert_eq!(
            tail(caught, runs, rate).to_bits(),
            f64::to_bits(value),
            "{caught} of {runs}"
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
        assert_eq!(
            bound.to_bits(),
            f64::to_bits(value),
            "{caught} of {runs} at {confidence}"
        );
        assert!(bound <= caught as f64 / runs as f64);
    }
}

#[test]
fn a_proportion_is_written_to_nine_fraction_digits_or_nine_significant_digits_below_0_0001() {
    let values = [
        (0.95, true, 0.95),
        (0.123456789012, false, 0.123456789),
        (0.1234567895, false, 0.12345679),
        (0.1234567885, false, 0.123456788),
        (0.1234567895, true, 0.123456789),
        (1.234567891234e-05, false, 1.23456789e-05),
        (1.234567895e-05, true, 1.23456789e-05),
        (0.9999999999, false, 1.0),
        (0.9999999999, true, 0.999999999),
        (1.0, false, 1.0),
        (0.0, false, 0.0),
        (-1.0, true, 0.0),
        (0.3333333333333333, false, 0.333333333),
        (0.6666666666666666, true, 0.666666666),
        (0.0001, false, 0.0001),
        (9.999999999e-05, true, 9.99999999e-05),
        (5e-324, false, 5e-324),
        (1.5e-10, true, 1.5e-10),
    ];
    for (value, down, held) in values {
        assert_eq!(
            written(value, down).to_bits(),
            f64::to_bits(held),
            "{value} {down}"
        );
    }
    assert_eq!(written(f64::NAN, false), 0.0);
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
        assert_eq!(percent(confidence), printed);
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
        assert_eq!(floored(bound), printed, "{bound}");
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
        assert_eq!(ceiling(confidence), printed);
    }
}
