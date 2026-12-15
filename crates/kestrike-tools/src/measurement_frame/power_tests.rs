use super::*;
use crate::heap::asked;
use crate::json::Value;
use crate::measurement_frame::numbers::ranks;
use crate::measurement_frame::numbers_support::{Comparison, fewest, word};
use crate::measurement_frame::power_support::{
    ABSOLUTE, Bound, PER_SCALE, RELATIVE, arm, brute_floor, count, double, hex, recording, rows,
    rule, scale, sentence, within,
};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::vocabulary::FAMILY;

const EXCEEDANCE_FAULT: &str = "the sign test's exceedance is 1 or more";
const RANK_FAULT: &str = "the sign test's rank is above its count";
const TAIL_FAULT: &str = "the tail of the order statistic is no finite number";

#[test]
fn the_recording_names_its_commit_interpreter_machine_library_and_erf() {
    let recorded = members(recording());
    let commit = word(recorded.get("commit").expect("the commit is recorded"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
        "{commit}"
    );
    assert_eq!(word(recorded.get("python").unwrap()), "3.9.25");
    assert_eq!(word(recorded.get("machine").unwrap()), "aarch64");
    let libc: Vec<&str> = items(recorded.get("libc").unwrap())
        .iter()
        .map(word)
        .collect();
    assert_eq!(libc, ["glibc", "2.34"]);
    assert_eq!(recorded.get("HAVE_ERF"), Some(&Value::Integer(1u64.into())));
}

#[cfg(target_env = "gnu")]
#[test]
fn the_recording_host_compares_bits_and_refuses_a_value_changed_in_its_last_bit() {
    let release = crate::measurement_frame::numbers_support::release();
    if std::env::consts::ARCH != "aarch64" || release != Some(b"2.34".as_slice()) {
        assert_eq!(arm(), Comparison::OneUnit);
        return;
    }
    assert_eq!(arm(), Comparison::Bits);
    let entry = rows("sign_power")
        .iter()
        .find(|entry| {
            let row = items(entry);
            let (q, expected) = (double(&row[2]), double(&row[3]));
            q > 0.0 && q < 1.0 && expected.is_normal() && expected < 1.0
        })
        .expect("a power between 0 and 1 is recorded");
    let [n, k, q, expected] = items(entry) else {
        panic!("a count, a rank, an exceedance and a power, not {entry:?}");
    };
    let got = sign_power(count(n), count(k), double(q)).unwrap();
    let changed = f64::from_bits(double(expected).to_bits() ^ 1);
    let bound = Bound::Relative(scale(count(n), count(k), double(q)));
    assert!(within(double(expected), got, bound, arm()));
    assert!(!within(changed, got, bound, arm()));
}

#[test]
fn each_recorded_integer_gives_the_recorded_log_gamma_on_every_host() {
    let recorded = rows("lgamma");
    assert_eq!(recorded.len(), 4097);
    for (at, entry) in recorded.iter().enumerate() {
        let [x, expected] = items(entry) else {
            panic!("an integer and its log-gamma, not {entry:?}");
        };
        assert_eq!(count(x), at as u64 + 1);
        let got = lgamma(count(x) as f64).expect("a whole number of 1 or more");
        assert_eq!(hex(got), hex(double(expected)), "{entry:?}");
    }
}

#[test]
fn each_recorded_quotient_gives_the_recorded_exceedance_under_the_hosts_comparison() {
    let arm = arm();
    for entry in rows("exceedance") {
        let [s, tolerance, expected] = items(entry) else {
            panic!("a deviation, a tolerance and an exceedance, not {entry:?}");
        };
        let got = exceedance(double(s), double(tolerance));
        assert!(
            within(double(expected), got, Bound::Absolute, arm),
            "{entry:?} gives {} under {}",
            hex(got),
            rule(Bound::Absolute, arm)
        );
    }
}

#[test]
fn each_recorded_count_rank_and_exceedance_gives_the_recorded_sign_power() {
    let arm = arm();
    for entry in rows("sign_power") {
        let [n, k, q, expected] = items(entry) else {
            panic!("a count, a rank, an exceedance and a power, not {entry:?}");
        };
        let got = sign_power(count(n), count(k), double(q)).expect("a recorded power");
        let bound = Bound::Relative(scale(count(n), count(k), double(q)));
        assert!(
            within(double(expected), got, bound, arm),
            "{entry:?} gives {} under {}",
            hex(got),
            rule(bound, arm)
        );
    }
}

/// Each recorded scan yields one triple per count in order from 1 through `limit`, and the recorded
/// triples end where the scan ends.
#[test]
fn each_recorded_scan_gives_the_recorded_triples() {
    let arm = arm();
    for entry in rows("floor_powers") {
        let [tail, q, limit, kind, triples] = items(entry) else {
            panic!("a tail, an exceedance, a limit, a kind and triples, not {entry:?}");
        };
        assert_eq!(kind, &Value::String("every".into()), "{entry:?}");
        let mut recorded = items(triples).iter();
        let mut taken = 0u64;
        for triple in floor_powers(double(tail), double(q), count(limit)) {
            let (n, k, p) = triple.expect("a recorded scan");
            taken += 1;
            assert_eq!(n, taken, "{tail:?} {q:?}");
            let row = recorded
                .next()
                .expect("a recorded triple for each of the scan's");
            let [rn, rk, rp] = items(row) else {
                panic!("a triple, not {row:?}");
            };
            assert_eq!((n, k), (count(rn), count(rk)), "{tail:?} {q:?}");
            let bound = Bound::Relative(scale(n, k, double(q)));
            assert!(
                within(double(rp), p, bound, arm),
                "{tail:?} {q:?} at {n} gives {} under {}",
                hex(p),
                rule(bound, arm)
            );
        }
        assert_eq!(taken, count(limit), "{tail:?} {q:?}");
        assert!(
            recorded.next().is_none(),
            "{tail:?} {q:?}: a triple past the scan"
        );
    }
}

#[test]
fn each_recorded_pilot_gives_the_recorded_floor() {
    for entry in rows("pilot_floor") {
        let [tail, wanted, s, tolerance, expected] = items(entry) else {
            panic!("a tail, a power, a deviation, a tolerance and a floor, not {entry:?}");
        };
        let floor = pilot_floor(double(tail), double(wanted), double(s), double(tolerance))
            .expect("a recorded floor");
        let expected = match expected {
            Value::Null => None,
            value => Some(count(value)),
        };
        assert_eq!(floor, expected, "{entry:?}");
    }
}

/// Each row names a function of this file or of the moments' tests, and its class is the one the script
/// raises for its operands; a row of any other name fails the case.
#[test]
fn each_input_on_which_the_script_raises_is_a_fault() {
    let mut seen = 0;
    for entry in rows("raises") {
        let [name, arguments, class] = items(entry) else {
            panic!("a function, its arguments and a class, not {entry:?}");
        };
        let ((fault, expected), raised) = match (word(name), items(arguments)) {
            ("sign_power", [n, k, q]) => (
                (
                    sentence(sign_power(count(n), count(k), double(q))),
                    if double(q) >= 1.0 {
                        EXCEEDANCE_FAULT
                    } else {
                        RANK_FAULT
                    },
                ),
                "ValueError",
            ),
            ("floor_powers", [tail, q, limit]) => {
                let mut scan = floor_powers(double(tail), double(q), count(limit));
                let fault = sentence(scan.next().expect("a first item"));
                if double(q) >= 1.0 {
                    ((fault, EXCEEDANCE_FAULT), "ValueError")
                } else if double(tail).is_infinite() {
                    ((fault, TAIL_FAULT), "OverflowError")
                } else {
                    ((fault, TAIL_FAULT), "ValueError")
                }
            }
            ("pilot_floor", [tail, wanted, s, tolerance]) => (
                (
                    sentence(pilot_floor(
                        double(tail),
                        double(wanted),
                        double(s),
                        double(tolerance),
                    )),
                    if word(s) == "0000000000000001" {
                        EXCEEDANCE_FAULT
                    } else {
                        TAIL_FAULT
                    },
                ),
                "ValueError",
            ),
            ("lgamma", [x]) => (
                (
                    sentence(lgamma(double(x))),
                    "log-gamma is past the largest double",
                ),
                "OverflowError",
            ),
            ("median" | "stdev", _) => continue,
            _ => panic!("a row of a known function, not {entry:?}"),
        };
        assert_eq!(fault, expected, "{entry:?}");
        assert_eq!(word(class), raised, "{entry:?}");
        seen += 1;
    }
    assert_eq!(seen, 15);
}

#[test]
fn each_log_gamma_argument_outside_the_whole_numbers_from_1_is_a_fault_where_the_interpreter_gives_a_value()
 {
    let mut seen = 0;
    for entry in rows("differences") {
        let [name, arguments, value] = items(entry) else {
            panic!("a function, its arguments and the interpreter's value, not {entry:?}");
        };
        let ("lgamma", [x]) = (word(name), items(arguments)) else {
            assert!(
                matches!(word(name), "median" | "stdev"),
                "a row of a known function, not {entry:?}"
            );
            continue;
        };
        assert!(double(value).is_finite(), "{entry:?}");
        assert_eq!(
            sentence(lgamma(double(x))),
            "log-gamma takes a whole number of 1 or more"
        );
        seen += 1;
    }
    assert_eq!(seen, 2);
}

#[test]
fn floor_powers_computes_no_triple_past_the_one_its_caller_takes() {
    let tail = 0.05 / 22.0;
    let (first, few) = asked(|| -> Vec<(u64, u64, f64)> {
        floor_powers(tail, 0.3, u64::MAX)
            .take(3)
            .map(Result::unwrap)
            .collect()
    });
    let (bounded, three) = asked(|| -> Vec<(u64, u64, f64)> {
        floor_powers(tail, 0.3, 3).map(Result::unwrap).collect()
    });
    assert_eq!(
        first
            .iter()
            .map(|t| (t.0, t.1, hex(t.2)))
            .collect::<Vec<_>>(),
        bounded
            .iter()
            .map(|t| (t.0, t.1, hex(t.2)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        few, three,
        "three triples of an unbounded scan ask for the bytes of a scan to 3"
    );
    let (last, all) = asked(|| floor_powers(tail, 0.3, 4096).map(Result::unwrap).last());
    assert_eq!(last.map(|t| t.0), Some(4096));
    assert!(
        few * 1000 < all,
        "three triples asked for {few} bytes and every triple for {all}"
    );
    let (floor, early) = asked(|| pilot_floor(0.25, 0.9, 0.0, 1.0));
    assert_eq!(floor.unwrap(), Some(2));
    assert!(
        early * 1000 < all,
        "a floor of 2 asked for {early} bytes and every triple for {all}"
    );
}

#[test]
fn an_exceedance_of_1_or_more_is_a_fault_of_sign_power_ahead_of_its_rank() {
    for (n, k, q) in [(5, 1, 1.0), (5, 0, 1.0), (3, 4, 1.0), (5, 1, f64::INFINITY)] {
        assert_eq!(
            sentence(sign_power(n, k, q)),
            EXCEEDANCE_FAULT,
            "{n} {k} {q}"
        );
    }
    let below = sign_power(5, 1, 0.9999999999999999).expect("an exceedance below 1");
    assert!(below.is_finite() && below >= 0.0, "{below}");
    assert_eq!(sign_power(5, 0, 0.9999999999999999).unwrap(), 0.0);
}

#[test]
fn a_rank_above_the_count_is_a_fault_of_sign_power_between_0_and_1_and_at_nan() {
    for q in [0.3, f64::NAN] {
        assert_eq!(sentence(sign_power(3, 4, q)), RANK_FAULT, "{q}");
        assert!(sign_power(3, 3, q).is_ok(), "{q}");
    }
    assert_eq!(sentence(sign_power(0, 1, 0.3)), RANK_FAULT);
    assert_eq!(sign_power(3, 4, 0.0).unwrap(), 1.0);
    assert_eq!(sign_power(0, 1, -0.0).unwrap(), 1.0);
}

#[test]
fn sign_power_at_a_nan_exceedance_is_0_at_a_rank_of_0_and_nan_above() {
    assert_eq!(hex(sign_power(5, 0, f64::NAN).unwrap()), hex(0.0));
    assert!(sign_power(5, 1, f64::NAN).unwrap().is_nan());
}

#[test]
fn an_exceedance_of_1_or_more_is_the_first_item_of_floor_powers_at_any_limit_and_ahead_of_the_tail()
{
    let tail = 0.05 / 22.0;
    for (tail, q, limit) in [(tail, 1.0, 0), (tail, 1.5, 10), (f64::INFINITY, 1.0, 0)] {
        let mut scan = floor_powers(tail, q, limit);
        assert_eq!(
            sentence(scan.next().expect("a first item")),
            EXCEEDANCE_FAULT
        );
        assert!(scan.next().is_none(), "the fault is the last item");
    }
    let mut taken = floor_powers(tail, 0.3, 10);
    assert!(matches!(taken.next(), Some(Ok(_))));
    assert!(matches!(taken.next(), Some(Ok(_))));
    assert!(floor_powers(tail, 0.9999999999999999, 0).next().is_none());
    for (q, limit) in [(0.3, 0), (0.0, 3)] {
        for bad in [f64::INFINITY, f64::NAN] {
            let mut scan = floor_powers(bad, q, limit);
            assert_eq!(sentence(scan.next().expect("a first item")), TAIL_FAULT);
            assert!(scan.next().is_none());
        }
        let mut taken = floor_powers(tail, q, limit.max(2));
        assert!(matches!(taken.next(), Some(Ok(_))));
        assert!(matches!(taken.next(), Some(Ok(_))));
    }
}

#[test]
fn an_exponential_past_the_largest_double_is_a_fault() {
    let at = |x: f64| exp(std::hint::black_box(x));
    assert_eq!(
        sentence(at(709.79)),
        "the exponential of a power's term is past the largest double"
    );
    assert!(at(709.78).unwrap().is_finite());
    assert_eq!(at(f64::INFINITY).unwrap(), f64::INFINITY);
    assert!(at(f64::NAN).unwrap().is_nan());
    assert_eq!(at(-800.0).unwrap(), 0.0);
}

#[test]
fn log_gamma_outside_the_whole_numbers_from_1_is_a_fault() {
    for x in [0.0, 0.5, 1.5, 2.5, -1.0, f64::INFINITY, f64::NAN] {
        assert_eq!(
            sentence(lgamma(x)),
            "log-gamma takes a whole number of 1 or more",
            "{x}"
        );
    }
    assert_eq!(lgamma(1.0).unwrap(), 0.0);
    assert_eq!(lgamma(2.0).unwrap(), 0.0);
    assert_eq!(
        sentence(lgamma(1e306)),
        "log-gamma is past the largest double"
    );
    assert!(lgamma(1e305).unwrap().is_finite());
}

#[test]
fn the_pilot_floor_is_none_ahead_of_the_scan_at_an_exceedance_of_one_half_and_a_power_above_the_tail()
 {
    let tail = 0.05 / 22.0;
    let one = f64::from_bits(1);
    assert_eq!(exceedance(one, -1.0), 1.0);
    assert_eq!(pilot_floor(tail, 0.9, one, -1.0).unwrap(), None);
    assert_eq!(
        sentence(pilot_floor(tail, 0.0, one, -1.0)),
        EXCEEDANCE_FAULT
    );
    assert_eq!(pilot_floor(tail, 0.9, 1.0, 0.0).unwrap(), None);
    assert_eq!(pilot_floor(tail, tail, 1.0, 0.0).unwrap(), None);
    assert_eq!(sentence(pilot_floor(f64::NAN, 0.9, 1.0, 1.0)), TAIL_FAULT);
}

#[test]
fn the_pilot_floor_sizes_the_order_bound_it_feeds() {
    let tail = 0.05 / (2 * FAMILY.len()) as f64;
    assert_eq!(pilot_floor(tail, 0.9, 1.0, 1.0).unwrap(), Some(34));
    assert_eq!(brute_floor(tail, 0.9, 1.0, 1.0), Some(34));
    for (s, tolerance, power) in [
        (0.5, 1.0, 0.9),
        (2.0, 1.0, 0.8),
        (1.0, 3.0, 0.99),
        (1.0, 0.4, 0.9),
    ] {
        assert_eq!(
            pilot_floor(tail, power, s, tolerance).unwrap(),
            brute_floor(tail, power, s, tolerance),
            "s={s} tolerance={tolerance} power={power}"
        );
    }
    assert_eq!(
        pilot_floor(tail, 0.9, 0.0, 1.0).unwrap(),
        Some(fewest(tail))
    );
    assert_eq!(pilot_floor(tail, 0.9, 1.0, 1e-9).unwrap(), None);
}

fn almost(first: f64, second: f64, delta: f64) -> bool {
    first == second || (first - second).abs() <= delta
}

/// The floor scan carries `P(Binomial(n, q) < k)` from each `n` to the next at the order rank `k`. At each
/// `n` through 400, the carried power is within 1e-12 of [`sign_power`], and the scan's `(n, k)` pairs
/// match [`ranks`].
#[test]
fn the_floor_scan_carries_each_horizons_power_and_agrees_with_the_direct_sum() {
    let tail = 0.05 / (2 * FAMILY.len()) as f64 / 12.0;
    for q in [0.0, 1e-6, 0.1, 0.3, 0.46, 0.4999] {
        let scan: Vec<(u64, u64, f64)> = floor_powers(tail, q, 400).map(Result::unwrap).collect();
        let pairs: Vec<(u64, u64)> = ranks(tail, 400).map(Result::unwrap).collect();
        assert_eq!(
            scan.iter().map(|&(n, k, _)| (n, k)).collect::<Vec<_>>(),
            pairs,
            "{q}"
        );
        for &(n, k, p) in &scan {
            let direct = sign_power(n, k, q).unwrap();
            assert!(
                almost(p, direct, 1e-12),
                "q={q} n={n}: {p} against {direct}"
            );
        }
    }
    let scan: Vec<(u64, u64, f64)> = floor_powers(tail, 0.48, MAX_CELLS)
        .map(Result::unwrap)
        .collect();
    assert_eq!(scan.len() as u64, MAX_CELLS);
    for &(n, k, p) in scan.iter().skip(999).step_by(1024) {
        let direct = sign_power(n, k, 0.48).unwrap();
        assert!(almost(p, direct, 1e-9), "n={n}: {p} against {direct}");
    }
    assert_eq!(pilot_floor(tail, 0.9, 1.0, 0.05).unwrap(), None);
}

#[test]
fn a_value_changed_in_its_last_bit_fails_the_bit_comparison_and_meets_the_bounds() {
    for x in [0.3, 1.0 - 1e-9, 1e-300, f64::from_bits(5)] {
        let changed = f64::from_bits(x.to_bits() ^ 1);
        for bound in [Bound::Absolute, Bound::Relative(0.0)] {
            assert!(
                !within(x, changed, bound, Comparison::Bits),
                "{x} {bound:?}"
            );
            assert!(
                within(x, changed, bound, Comparison::OneUnit),
                "{x} {bound:?}"
            );
        }
    }
    let negative = f64::from_bits(f64::NAN.to_bits() | 1 << 63);
    for arm in [Comparison::Bits, Comparison::OneUnit] {
        assert!(within(f64::NAN, negative, Bound::Relative(0.0), arm));
        assert!(!within(f64::NAN, 1.0, Bound::Relative(0.0), arm));
        assert!(!within(1.0, negative, Bound::Relative(0.0), arm));
    }
    assert!(!within(
        0.5,
        0.5 + 2.0 * ABSOLUTE,
        Bound::Absolute,
        Comparison::OneUnit
    ));
    assert!(!within(
        1.0,
        1.0 + 2.0 * RELATIVE,
        Bound::Relative(0.0),
        Comparison::OneUnit
    ));
    assert!(!within(
        1e-310,
        1e-310 + 3.0 * f64::MIN_POSITIVE,
        Bound::Relative(0.0),
        Comparison::OneUnit
    ));
    assert!(!within(
        1.0,
        f64::INFINITY,
        Bound::Relative(0.0),
        Comparison::OneUnit
    ));
}

#[test]
fn the_bounds_are_2_to_the_minus_53_and_2_to_the_minus_40_and_hold_at_their_edges_exactly() {
    assert_eq!(ABSOLUTE.to_bits(), 0x3ca0_0000_0000_0000);
    assert_eq!(RELATIVE.to_bits(), 0x3d70_0000_0000_0000);
    let unit = Comparison::OneUnit;
    let half = f64::from_bits(0x3ca0_0000_0000_0000);
    let below_half = f64::from_bits(0x3c9f_ffff_ffff_ffff);
    let epsilon = f64::from_bits(0x3cb0_0000_0000_0000);
    assert!(within(epsilon, half, Bound::Absolute, unit));
    assert!(!within(epsilon, below_half, Bound::Absolute, unit));
    assert!(!within(below_half, epsilon, Bound::Absolute, unit));
    let expected = f64::from_bits(0x016f_ffff_ffff_fa69);
    assert!(within(
        expected,
        f64::from_bits(0x016f_ffff_ffff_da6a),
        Bound::Relative(0.0),
        unit
    ));
    assert!(!within(
        expected,
        f64::from_bits(0x016f_ffff_ffff_da69),
        Bound::Relative(0.0),
        unit
    ));
    assert!(within(1.0, 1.0 + RELATIVE, Bound::Relative(0.0), unit));
    assert!(!within(
        f64::MAX,
        f64::MAX / 2.0,
        Bound::Relative(0.0),
        unit
    ));
}

#[test]
fn a_carried_power_above_1_is_1_below_0_is_0_and_nan_stays_nan() {
    let q = 0.3;
    for (below, expected) in [(2.0, 1.0), (0.5, 0.5), (-1.0, 0.0)] {
        let mut carried = Carried {
            q,
            log_q: q.ln(),
            log_p: (-q).ln_1p(),
            below,
            k: 0,
        };
        assert_eq!(hex(carried.step(1, 0).unwrap()), hex(expected), "{below}");
    }
    let mut carried = Carried {
        q,
        log_q: q.ln(),
        log_p: (-q).ln_1p(),
        below: f64::NAN,
        k: 0,
    };
    assert!(carried.step(1, 0).unwrap().is_nan());
}

#[test]
fn the_pilot_floor_returns_none_ahead_of_the_scan_at_an_exceedance_of_exactly_one_half_and_scans_at_a_power_equal_to_the_tail()
 {
    assert_eq!(exceedance(1.0, 0.0), 0.5);
    assert_eq!(pilot_floor(f64::NEG_INFINITY, 0.9, 1.0, 0.0).unwrap(), None);
    assert!(exceedance(1.0, 1e-9) < 0.5);
    assert_eq!(
        sentence(pilot_floor(f64::NEG_INFINITY, 0.9, 1.0, 1e-9)),
        TAIL_FAULT
    );
    let tail = 0.05 / 22.0;
    let one = f64::from_bits(1);
    assert_eq!(
        sentence(pilot_floor(tail, tail, one, -1.0)),
        EXCEEDANCE_FAULT
    );
    assert_eq!(
        pilot_floor(tail, tail * 1.0000001, one, -1.0).unwrap(),
        None
    );
}

#[test]
fn the_pilot_floor_asks_for_the_bytes_of_a_scan_that_stops_at_its_floor() {
    let tail = 0.05 / (2 * FAMILY.len()) as f64;
    let q = exceedance(1.0, 1.0);
    let (floor, pilot) = asked(|| pilot_floor(tail, 0.9, 1.0, 1.0));
    assert_eq!(floor.unwrap(), Some(34));
    let scan = |limit: u64| asked(|| floor_powers(tail, q, limit).map(Result::unwrap).last()).1;
    assert_eq!(pilot, scan(34));
    assert_ne!(pilot, scan(35), "one more triple asks for more bytes");
}

#[test]
fn the_relative_bound_grows_with_the_rows_exponent_magnitude() {
    let mut largest = (0.0, 0.0);
    for entry in rows("sign_power") {
        let row = items(entry);
        let value = double(&row[3]);
        let row_scale = scale(count(&row[0]), count(&row[1]), double(&row[2]));
        if value.is_normal() && row_scale > largest.0 {
            largest = (row_scale, value);
        }
    }
    for entry in rows("floor_powers") {
        let row = items(entry);
        let q = double(&row[1]);
        for triple in items(&row[4]) {
            let triple = items(triple);
            let value = double(&triple[2]);
            let row_scale = scale(count(&triple[0]), count(&triple[1]), q);
            if value.is_normal() && row_scale > largest.0 {
                largest = (row_scale, value);
            }
        }
    }
    let (row_scale, value) = largest;
    assert!(row_scale * PER_SCALE > RELATIVE, "{row_scale}");
    let bound = Bound::Relative(row_scale);
    let modelled = value * (1.0 + row_scale * PER_SCALE / 2.0);
    assert!(
        within(value, modelled, bound, Comparison::OneUnit),
        "{row_scale}"
    );
    let past = value * (1.0 + 4.0 * row_scale * PER_SCALE);
    assert!(
        !within(value, past, bound, Comparison::OneUnit),
        "{row_scale}"
    );
    assert!(!within(value, modelled, bound, Comparison::Bits));
}

/// A difference equal to the rounded product `scale * PER_SCALE * expected` fails the scaled bound and
/// the next double toward `expected` meets it. At 0.5 + 2⁻⁵³ and a scale of 4096 − 2⁻⁴⁰ the exact
/// tolerance is 2⁻⁴⁰ − 2⁻¹⁴⁴ and rounds to 2⁻⁴⁰; at 0.5 and a scale of 4096 it is 2⁻⁴⁰ itself.
#[test]
fn the_scaled_bound_refuses_a_difference_equal_to_its_rounded_tolerance_and_meets_the_next_double()
{
    for (expected, row_scale) in [(0.5 + ABSOLUTE, 4096.0 - RELATIVE), (0.5, 4096.0)] {
        assert!(row_scale * PER_SCALE > RELATIVE, "{row_scale}");
        assert_eq!(
            hex(row_scale * PER_SCALE * expected),
            hex(RELATIVE),
            "{expected} {row_scale}"
        );
        let bound = Bound::Relative(row_scale);
        let at = expected - RELATIVE;
        assert_eq!(hex(expected - at), hex(RELATIVE), "{expected}");
        assert!(
            !within(expected, at, bound, Comparison::OneUnit),
            "{expected} {row_scale}"
        );
        let closer = f64::from_bits(at.to_bits() + 1);
        assert!(at < closer && closer < expected, "{expected}");
        assert!(
            within(expected, closer, bound, Comparison::OneUnit),
            "{expected} {row_scale}"
        );
    }
}
