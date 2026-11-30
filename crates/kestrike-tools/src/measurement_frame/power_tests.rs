use super::*;
use crate::heap::asked;
use crate::json::Value;
use crate::measurement_frame::numbers::ranks;
use crate::measurement_frame::numbers_support::{Comparison, fewest, word};
use crate::measurement_frame::power_support::{
    ABSOLUTE, Bound, RELATIVE, arm, brute_floor, count, double, hex, recording, rows, sentence,
    within,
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
    assert!(within(double(expected), got, Bound::Relative, arm()));
    assert!(!within(changed, got, Bound::Relative, arm()));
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
            "{entry:?} gives {} under the comparison {arm:?}",
            hex(got)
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
        assert!(
            within(double(expected), got, Bound::Relative, arm),
            "{entry:?} gives {} under the comparison {arm:?}",
            hex(got)
        );
    }
}

/// A scan recorded `every` holds each triple to its limit; one recorded `steps` holds each triple whose
/// rank differs from the preceding rank (initially zero), plus the final triple.
#[test]
fn each_recorded_scan_gives_the_recorded_triples() {
    let arm = arm();
    for entry in rows("floor_powers") {
        let [tail, q, limit, kind, triples] = items(entry) else {
            panic!("a tail, an exceedance, a limit, a kind and triples, not {entry:?}");
        };
        let scan: Vec<(u64, u64, f64)> = floor_powers(double(tail), double(q), count(limit))
            .collect::<Result<_, _>>()
            .expect("a recorded scan");
        assert_eq!(scan.len() as u64, count(limit), "{tail:?} {q:?}");
        let kept: Vec<&(u64, u64, f64)> = match kind {
            Value::String(word) if *word == "every" => scan.iter().collect(),
            Value::String(word) if *word == "steps" => scan
                .iter()
                .enumerate()
                .filter(|&(at, triple)| {
                    at + 1 == scan.len() || triple.1 != if at == 0 { 0 } else { scan[at - 1].1 }
                })
                .map(|(_, triple)| triple)
                .collect(),
            other => panic!("a scan of every triple or of the steps, not {other:?}"),
        };
        let recorded = items(triples);
        assert_eq!(kept.len(), recorded.len(), "{tail:?} {q:?} {kind:?}");
        for (&&(n, k, p), row) in kept.iter().zip(recorded) {
            let [rn, rk, rp] = items(row) else {
                panic!("a triple, not {row:?}");
            };
            assert_eq!((n, k), (count(rn), count(rk)), "{tail:?} {q:?}");
            assert!(
                within(double(rp), p, Bound::Relative, arm),
                "{tail:?} {q:?} at {n} gives {} under the comparison {arm:?}",
                hex(p)
            );
        }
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

#[test]
fn each_input_on_which_the_script_raises_is_a_fault() {
    let mut seen = 0;
    for entry in rows("raises") {
        let [name, arguments, _class] = items(entry) else {
            panic!("a function, its arguments and a class, not {entry:?}");
        };
        let (fault, expected) = match (word(name), items(arguments)) {
            ("sign_power", [n, k, q]) => (
                sentence(sign_power(count(n), count(k), double(q))),
                if double(q) >= 1.0 {
                    EXCEEDANCE_FAULT
                } else {
                    RANK_FAULT
                },
            ),
            ("floor_powers", [tail, q, limit]) => {
                let mut scan = floor_powers(double(tail), double(q), count(limit));
                let fault = sentence(scan.next().expect("a first item"));
                let expected = if double(q) >= 1.0 {
                    EXCEEDANCE_FAULT
                } else {
                    TAIL_FAULT
                };
                (fault, expected)
            }
            ("pilot_floor", [tail, wanted, s, tolerance]) => (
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
            ("lgamma", [x]) => (
                sentence(lgamma(double(x))),
                "log-gamma is past the largest double",
            ),
            _ => continue,
        };
        assert_eq!(fault, expected, "{entry:?}");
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
        for bound in [Bound::Absolute, Bound::Relative] {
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
        assert!(within(f64::NAN, negative, Bound::Relative, arm));
        assert!(!within(f64::NAN, 1.0, Bound::Relative, arm));
        assert!(!within(1.0, negative, Bound::Relative, arm));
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
        Bound::Relative,
        Comparison::OneUnit
    ));
    assert!(!within(
        1e-310,
        1e-310 + 3.0 * f64::MIN_POSITIVE,
        Bound::Relative,
        Comparison::OneUnit
    ));
    assert!(!within(
        1.0,
        f64::INFINITY,
        Bound::Relative,
        Comparison::OneUnit
    ));
}
