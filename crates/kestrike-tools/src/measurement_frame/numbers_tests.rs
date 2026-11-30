use std::ffi::CStr;
use std::sync::LazyLock;

use super::*;
use crate::decimal::Decimal;
use crate::heap::asked;
use crate::hit_gate::Kind;
use crate::json::{self, Integer};
use crate::measurement_frame::vocabulary::FAMILY;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_numbers.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn rows(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(rows)) => rows,
        other => panic!("the recorded document holds rows of {name}, not {other:?}"),
    }
}

fn row(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

fn double(value: &Value) -> f64 {
    match value {
        Value::Float(x) => *x,
        other => panic!("a float, not {other:?}"),
    }
}

/// A recorded double: its bits as sixteen hexadecimal digits, or null for no value.
fn bits(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        Value::String(_) => Some(u64::from_str_radix(word(value), 16).expect("sixteen hex digits")),
        other => panic!("a double's bits or null, not {other:?}"),
    }
}

fn read(value: Option<f64>) -> Option<u64> {
    value.map(f64::to_bits)
}

fn absent(value: &Value) -> Option<&Value> {
    (*value != Value::Null).then_some(value)
}

fn value(text: &str) -> Value {
    json::parse(text).expect("a JSON text")
}

fn fault<T: std::fmt::Debug>(result: Result<T, Refusal>) -> Text {
    let refusal = result.expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    refusal.sentence().clone()
}

/// How a case compares a recorded value of `tolerance_of` with the value of the running host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Comparison {
    Bits,
    OneUnit,
}

pub(crate) fn comparison(first: &Value) -> Comparison {
    let recorded = object(first);
    let machine = word(recorded.get("machine").expect("the machine is recorded"));
    let library = row(recorded.get("libc").expect("the C library is recorded"));
    let [name, release] = library else {
        panic!("the C library is a name and a release, not {library:?}");
    };
    if machine == std::env::consts::ARCH && word(name) == "glibc" && running(word(release)) {
        Comparison::Bits
    } else {
        Comparison::OneUnit
    }
}

#[cfg(target_env = "gnu")]
fn release() -> Option<&'static [u8]> {
    // SAFETY: `gnu_get_libc_version` has no precondition and returns a pointer to a static
    // NUL-terminated string, which `CStr::from_ptr` may read for the process's life.
    let running = unsafe { CStr::from_ptr(libc::gnu_get_libc_version()) };
    Some(running.to_bytes())
}

#[cfg(not(target_env = "gnu"))]
fn release() -> Option<&'static [u8]> {
    None
}

fn running(release_of_record: &str) -> bool {
    release() == Some(release_of_record.as_bytes())
}

const ONE_UNIT: u64 = 1;

fn meets(expected: Option<u64>, got: Option<f64>, arm: Comparison) -> bool {
    match (expected, read(got), arm) {
        (Some(expected), Some(got), Comparison::OneUnit) => expected.abs_diff(got) <= ONE_UNIT,
        (expected, got, _) => expected == got,
    }
}

#[test]
fn each_recorded_value_gives_the_recorded_finite_bits() {
    for entry in rows("finite") {
        let [input, Value::Bool(zero), expected] = row(entry) else {
            panic!("a value, a flag and bits, not {entry:?}");
        };
        assert_eq!(read(finite(input, *zero)), bits(expected), "{entry:?}");
    }
}

#[test]
fn each_recorded_pair_gives_the_recorded_problem_or_drift_range() {
    for entry in rows("term_drift") {
        let [Value::String(name), start, end, expected] = row(entry) else {
            panic!("a name, two entries and a result, not {entry:?}");
        };
        let expected = object(expected);
        for given in [[absent(start), absent(end)], [Some(start), Some(end)]] {
            match (term_drift(name, given), expected.get("problem")) {
                (Err(problem), Some(Value::String(recorded))) => assert_eq!(&problem, recorded),
                (Ok(drift), None) => {
                    let keys: Vec<Option<&str>> =
                        drift.iter().map(|(key, _)| key.to_str()).collect();
                    assert_eq!(
                        keys,
                        [Some("start"), Some("end"), Some("drift"), Some("range")]
                    );
                    assert_eq!(drift.get("start"), Some(start));
                    assert_eq!(drift.get("end"), Some(end));
                    let got = |value: &Value| Some(double(value).to_bits());
                    assert_eq!(
                        got(drift.get("drift").unwrap()),
                        bits(expected.get("drift").unwrap())
                    );
                    let range = row(drift.get("range").unwrap());
                    let recorded = row(expected.get("range").unwrap());
                    assert_eq!(range.len(), 2);
                    for (side, recorded) in range.iter().zip(recorded) {
                        assert_eq!(got(side), bits(recorded), "{entry:?}");
                    }
                }
                (got, _) => panic!("{entry:?} gives {got:?}"),
            }
        }
    }
}

fn observed(value: Option<Observation>) -> Option<(u64, u64, u64, bool)> {
    value.map(|((low, high), x, censored)| (low.to_bits(), high.to_bits(), x.to_bits(), censored))
}

#[test]
fn each_recorded_value_gives_the_recorded_observation() {
    for entry in rows("observation") {
        let [input, direction, expected] = row(entry) else {
            panic!("a value, a direction and a result, not {entry:?}");
        };
        let expected = absent(expected).map(|expected| match row(expected) {
            [interval, x, Value::Bool(censored)] => match row(interval) {
                [low, high] => (
                    bits(low).unwrap(),
                    bits(high).unwrap(),
                    bits(x).unwrap(),
                    *censored,
                ),
                other => panic!("an interval, not {other:?}"),
            },
            other => panic!("an observation, not {other:?}"),
        });
        assert_eq!(
            observed(observation(absent(input), direction)),
            expected,
            "{entry:?}"
        );
        assert_eq!(
            observed(observation(Some(input), direction)),
            expected,
            "{entry:?}"
        );
    }
}

fn contrasted(value: Option<Contrast>) -> Option<(u64, u64, Vec<u64>, bool)> {
    value.map(|((low, high), values, censored)| {
        let values = values.into_iter().map(f64::to_bits).collect();
        (low.to_bits(), high.to_bits(), values, censored)
    })
}

#[test]
fn each_recorded_block_gives_the_recorded_contrast() {
    for entry in rows("block_contrast") {
        let [block, Value::String(member), at, direction, expected] = row(entry) else {
            panic!("a block, a member, a level, a direction and a result, not {entry:?}");
        };
        let expected = absent(expected).map(|expected| match row(expected) {
            [interval, values, Value::Bool(censored)] => match row(interval) {
                [low, high] => (
                    bits(low).unwrap(),
                    bits(high).unwrap(),
                    row(values).iter().map(|x| bits(x).unwrap()).collect(),
                    *censored,
                ),
                other => panic!("an interval, not {other:?}"),
            },
            other => panic!("a contrast, not {other:?}"),
        });
        for level in [absent(at), Some(at)] {
            let got =
                block_contrast(block, member, level, direction).expect("a block of the shape");
            assert_eq!(contrasted(got), expected, "{entry:?}");
        }
    }
}

#[test]
fn each_recorded_run_of_ranks_gives_the_first_count_of_each_rank() {
    for entry in rows("ranks") {
        let [tail, limit, firsts] = row(entry) else {
            panic!("a tail, a limit and first counts, not {entry:?}");
        };
        let (tail, limit) = (double(tail), count(limit));
        let (mut counts, mut rank, mut pairs) = (Vec::new(), 0, 0);
        for pair in ranks(tail, limit) {
            let (n, k) = pair.expect("a finite tail");
            pairs += 1;
            assert_eq!(n, pairs, "the counts run from 1 in order");
            assert!(k >= rank && k <= n, "rank {k} at {n} after {rank}");
            counts.extend(std::iter::repeat_n(n, usize::try_from(k - rank).unwrap()));
            rank = k;
        }
        assert_eq!(pairs, limit, "{tail} gives a pair at each count to {limit}");
        let recorded: Vec<u64> = row(firsts).iter().map(count).collect();
        assert_eq!(counts, recorded, "{tail} to {limit}");
        assert_eq!(order_rank(limit, tail).unwrap(), rank);
    }
}

fn intervals(value: &Value) -> Vec<(f64, f64)> {
    row(value)
        .iter()
        .map(|interval| match row(interval) {
            [low, high] => (double(low), double(high)),
            other => panic!("an interval, not {other:?}"),
        })
        .collect()
}

#[test]
fn each_recorded_list_of_intervals_gives_the_recorded_order_bound() {
    for entry in rows("order_bound") {
        let [given, tail, expected] = row(entry) else {
            panic!("intervals, a tail and a bound, not {entry:?}");
        };
        let bound = order_bound(&intervals(given), double(tail)).expect("a bound");
        let recorded: Vec<Option<u64>> = row(expected).iter().map(bits).collect();
        assert_eq!(bound.map(read).to_vec(), recorded, "{entry:?}");
    }
}

#[test]
fn each_recorded_effect_gives_the_recorded_tolerance_under_the_hosts_comparison() {
    let arm = comparison(RECORDED.get("recorded").expect("the recording is named"));
    for entry in rows("tolerance_of") {
        let [effect, center, direction, expected] = row(entry) else {
            panic!("an effect, a center, a direction and a tolerance, not {entry:?}");
        };
        let got = tolerance_of(effect, double(center), direction).expect("an effect of a number");
        assert!(
            meets(bits(expected), got, arm),
            "{entry:?} gives {:?} under the comparison {arm:?}",
            read(got).map(|bits| format!("{bits:016x}"))
        );
    }
}

fn near_log_2(x: f64) -> bool {
    (x - 2f64.ln()).abs() < 5e-8
}

fn positions(arms: &[(&str, &str)], member: &str) -> Value {
    let positions: Vec<String> = arms
        .iter()
        .map(|(arm, value)| format!(r#"{{"arm": "{arm}", "outcomes": {{"{member}": {value}}}}}"#))
        .collect();
    value(&format!(r#"{{"positions": [{}]}}"#, positions.join(", ")))
}

fn lower() -> Value {
    Value::String(Text::from("lower"))
}

fn higher() -> Value {
    Value::String(Text::from("higher"))
}

#[test]
fn censoring_bounds_only_the_side_its_censoring_keeps() {
    let rto = Text::from("rto");
    let mut arms = [
        ("A", "10"),
        ("B", r#"{"censored": 20}"#),
        ("B", "20"),
        ("A", "10"),
    ];
    let contrast = |arms: &[(&str, &str)]| {
        block_contrast(&positions(arms, "rto"), &rto, None, &lower()).unwrap()
    };
    let ((low, high), values, censored) = contrast(&arms).unwrap();
    assert_eq!(
        (high, values, censored),
        (f64::INFINITY, vec![10.0, 10.0], true)
    );
    assert!(near_log_2(low), "{low}");
    arms[0].1 = r#"{"censored": 10}"#;
    arms[1].1 = "20";
    let ((low, high), values, _) = contrast(&arms).unwrap();
    assert_eq!((low, values), (f64::NEG_INFINITY, vec![10.0]));
    assert!(near_log_2(high), "{high}");
    arms[2].1 = "0";
    assert_eq!(contrast(&arms), None);
    let goodput = Text::from("goodput");
    let mut paired = [("A", "10"), ("B", "20"), ("B", "20"), ("A", "10")];
    let contrast_of = |arms: &[(&str, &str)]| {
        block_contrast(&positions(arms, "goodput"), &goodput, None, &higher()).unwrap()
    };
    let ((low, high), _, censored) = contrast_of(&paired).unwrap();
    assert!(near_log_2(-low), "{low}");
    assert!(near_log_2(-high), "{high}");
    assert!(!censored);
    paired[1].1 = r#"{"censored": 20}"#;
    let ((low, high), _, _) = contrast_of(&paired).unwrap();
    assert!(near_log_2(-low), "{low}");
    assert_eq!(high, f64::INFINITY);
    let huge = format!("1{}", "0".repeat(400));
    for value in [huge.as_str(), "Infinity", "true"] {
        arms[2].1 = value;
        assert_eq!(contrast(&arms), None, "{value}");
    }
}

fn fewest(tail: f64) -> u64 {
    (1..4097)
        .find(|&n| (0..n).fold(1.0f64, |power, _| power / 2.0) <= tail)
        .expect("a count to 4096 serves")
}

fn whole(value: u64) -> Decimal {
    Decimal::from_integer(&Integer::from(value))
}

fn doubled(mut value: Decimal, times: u64) -> Decimal {
    for _ in 0..times {
        value = &value * 2;
    }
    value
}

/// `binomial_rank` returns the largest `k <= n` for which the sum of `C(n, i)` over `0 <= i < k` is at
/// most `level * 2^n`, comparing exact decimals with the positive `level` written as
/// `numerator / 2^scale`.
fn binomial_rank(n: u64, level: f64) -> u64 {
    let (mut numerator, mut scale) = (level, 0);
    while numerator.fract() != 0.0 {
        numerator *= 2.0;
        scale += 1;
    }
    let bound = doubled(whole(numerator as u64), n);
    let mut row = vec![whole(1)];
    for _ in 0..n {
        let mut next = vec![whole(1)];
        next.extend(row.windows(2).map(|pair| &pair[0] + &pair[1]));
        next.push(whole(1));
        row = next;
    }
    let (mut k, mut sum) = (0, whole(0));
    while k < n {
        let next = &sum + &row[usize::try_from(k).unwrap()];
        if doubled(next.clone(), scale) > bound {
            break;
        }
        sum = next;
        k += 1;
    }
    k
}

fn exact(first: Option<(f64, f64)>, count: u64, last: Option<(f64, f64)>) -> Vec<(f64, f64)> {
    let ladder = (1..=count).map(|v| (v as f64, v as f64));
    first.into_iter().chain(ladder).chain(last).collect()
}

#[test]
fn the_order_bound_is_the_binomial_order_statistic_at_the_split_bonferroni_level() {
    let tail = 0.05 / f64::from(2 * u32::try_from(FAMILY.len()).unwrap());
    assert_eq!((fewest(tail), fewest(tail / 3.0)), (9, 11));
    assert_eq!(
        order_bound(&exact(None, 8, None), tail).unwrap(),
        [None, None]
    );
    let nine = exact(None, 8, Some((9.0, 9.0)));
    assert_eq!(order_bound(&nine, tail).unwrap(), [Some(1.0), Some(9.0)]);
    let k = binomial_rank(40, tail) as f64;
    assert_eq!(
        order_bound(&exact(None, 40, None), tail).unwrap(),
        [Some(k), Some(41.0 - k)]
    );
    let censored = exact(None, 8, Some((9.0, f64::INFINITY)));
    assert_eq!(order_bound(&censored, tail).unwrap(), [Some(1.0), None]);
    let unbounded = exact(Some((f64::NEG_INFINITY, 0.5)), 8, None);
    assert_eq!(order_bound(&unbounded, tail).unwrap(), [None, Some(8.0)]);
    for level in [tail, tail / 3.0, 0.25] {
        let carried: Vec<(u64, u64)> = ranks(level, 400).map(Result::unwrap).collect();
        assert_eq!(carried.len(), 400);
        for n in [1, 9, 10, 40, 333, 400] {
            let expected = binomial_rank(n, level);
            let rank = carried[usize::try_from(n - 1).unwrap()];
            assert_eq!(
                (order_rank(n, level).unwrap(), rank),
                (expected, (n, expected)),
                "{n} at {level}"
            );
        }
        for (n, k) in carried {
            assert_eq!(order_rank(n, level).unwrap(), k, "{n} at {level}");
        }
    }
}

fn drift_of(start: &str, end: &str) -> Result<Object, Text> {
    term_drift(
        &Text::from("rate"),
        [Some(&value(start)), Some(&value(end))],
    )
}

const END: &str = r#"{"value": 11.0, "uncertainty": 0.25}"#;

#[test]
fn an_entry_without_a_positive_value_and_a_bounded_uncertainty_is_the_first_problem() {
    let problem =
        "calibration term rate lacks a positive start or end value with a non-negative uncertainty";
    for (refused, taken) in [
        (
            r#"{"value": 0.0, "uncertainty": 0.5}"#,
            r#"{"value": 10.0, "uncertainty": 0.5}"#,
        ),
        (
            r#"{"value": true, "uncertainty": 0.5}"#,
            r#"{"value": 1, "uncertainty": 0.5}"#,
        ),
        (
            r#"{"value": 10.0, "uncertainty": -0.5}"#,
            r#"{"value": 10.0, "uncertainty": -0.0}"#,
        ),
        (
            r#"{"value": 10.0, "uncertainty": 0.5, "x": 1}"#,
            r#"{"value": 10.0, "uncertainty": 0.5}"#,
        ),
        (
            r#"{"value": 10.0, "spread": 0.5}"#,
            r#"{"value": 10.0, "uncertainty": 0.5}"#,
        ),
    ] {
        assert_eq!(
            drift_of(refused, END),
            Err(Text::from(problem)),
            "{refused}"
        );
        assert!(drift_of(taken, END).is_ok(), "{taken}");
        assert!(drift_of(END, taken).is_ok(), "{taken}");
        assert_eq!(
            drift_of(END, refused),
            Err(Text::from(problem)),
            "{refused}"
        );
    }
    let missing = term_drift(&Text::from("rate"), [None, Some(&value(END))]);
    assert_eq!(missing, Err(Text::from(problem)));
}

#[test]
fn a_start_uncertainty_at_the_start_value_is_the_second_problem() {
    let problem =
        "calibration term rate's start uncertainty reaches zero, so its drift is unbounded";
    let at = r#"{"value": 0.5, "uncertainty": 0.5}"#;
    assert_eq!(drift_of(at, END), Err(Text::from(problem)));
    assert!(drift_of(r#"{"value": 0.5000000000000001, "uncertainty": 0.5}"#, END).is_ok());
    assert!(drift_of(END, at).is_ok());
}

#[test]
fn a_drift_past_the_largest_double_is_the_third_problem() {
    let problem = "calibration term rate's drift is no finite number";
    let start = r#"{"value": 5e-324, "uncertainty": 0.0}"#;
    assert_eq!(
        drift_of(start, r#"{"value": 1.0, "uncertainty": 0.0}"#),
        Err(Text::from(problem))
    );
    assert!(drift_of(start, r#"{"value": 1e-323, "uncertainty": 0.0}"#).is_ok());
}

fn contrast_of(block: &str) -> Result<Option<Contrast>, Refusal> {
    block_contrast(&value(block), &Text::from("rto"), None, &lower())
}

#[test]
fn a_block_outside_the_shape_is_a_fault_at_the_position_that_reads_it() {
    for (refused, taken, sentence) in [
        (
            r#"{"set": []}"#,
            r#"{"positions": []}"#,
            "the block holds no list of positions",
        ),
        (
            r#"{"positions": {}}"#,
            r#"{"positions": []}"#,
            "the block holds no list of positions",
        ),
        (
            r#"{"positions": [1]}"#,
            r#"{"positions": [{"arm": "A", "outcomes": {}}]}"#,
            "a position of the block is no object",
        ),
        (
            r#"{"positions": [{"arm": "A"}]}"#,
            r#"{"positions": [{"arm": "A", "outcomes": {}}]}"#,
            "a position of the block holds no object of outcomes",
        ),
        (
            r#"{"positions": [{"outcomes": {"rto": 1}}]}"#,
            r#"{"positions": [{"arm": "A", "outcomes": {"rto": 1}}]}"#,
            "a position of the block names no arm A or B",
        ),
        (
            r#"{"positions": [{"arm": "A", "outcomes": [1]}]}"#,
            r#"{"positions": [{"arm": "A", "outcomes": {}}]}"#,
            "a position of the block holds no object of outcomes",
        ),
        (
            r#"{"positions": [{"arm": "C", "outcomes": {"rto": 1}}]}"#,
            r#"{"positions": [{"arm": "B", "outcomes": {"rto": 1}}]}"#,
            "a position of the block names no arm A or B",
        ),
    ] {
        assert_eq!(fault(contrast_of(refused)), sentence, "{refused}");
        assert!(contrast_of(taken).is_ok(), "{taken}");
    }
    let unread = r#"{"positions": [{"arm": "C", "outcomes": {"rto": 0}}, {"arm": "A"}]}"#;
    assert_eq!(contrast_of(unread).unwrap(), None);
}

const UNBOUNDED: &str = "the tail of the order statistic is no finite number";

#[test]
fn a_tail_that_is_no_finite_number_is_the_first_item_of_ranks_at_any_limit() {
    for tail in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for limit in [0, 3] {
            let mut run = ranks(tail, limit);
            assert_eq!(
                fault(run.next().expect("a first item")),
                UNBOUNDED,
                "{tail} to {limit}"
            );
            assert!(run.next().is_none());
        }
        assert_eq!(fault(order_rank(0, tail)), UNBOUNDED);
        assert_eq!(fault(order_bound(&[], tail)), UNBOUNDED);
    }
    assert!(ranks(f64::MAX, 0).next().is_none());
    assert_eq!(ranks(f64::MAX, 3).map(Result::unwrap).last(), Some((3, 3)));
    assert_eq!(order_rank(0, 0.25), Ok(0));
}

#[test]
fn ranks_yields_each_pair_when_it_is_asked_for() {
    let (first, few) =
        asked(|| -> Vec<(u64, u64)> { ranks(0.25, 4096).take(3).map(Result::unwrap).collect() });
    assert_eq!(first, [(1, 0), (2, 1), (3, 1)]);
    let (last, all) = asked(|| ranks(0.25, 4096).map(Result::unwrap).last());
    assert_eq!(last.map(|(n, _)| n), Some(4096));
    assert!(
        few * 1000 < all,
        "three pairs asked for {few} bytes and every pair for {all}"
    );
}

fn recording(machine: &str, name: &str, release: &str) -> Value {
    value(&format!(
        r#"{{"machine": "{machine}", "libc": ["{name}", "{release}"]}}"#
    ))
}

#[cfg(target_env = "gnu")]
#[test]
fn the_comparison_is_by_bits_on_the_recorded_machine_and_glibc_release_alone() {
    let release = String::from_utf8(release().unwrap().to_vec()).unwrap();
    let machine = std::env::consts::ARCH;
    assert_eq!(
        comparison(&recording(machine, "glibc", &release)),
        Comparison::Bits
    );
    for (machine, name, release) in [
        ("riscv128", "glibc", release.as_str()),
        (machine, "musl", release.as_str()),
        (machine, "glibc", "0.0"),
    ] {
        let first = recording(machine, name, release);
        assert_eq!(comparison(&first), Comparison::OneUnit, "{first:?}");
    }
}

#[test]
fn a_value_one_unit_away_meets_the_one_unit_arm_alone() {
    let recorded = 0.1f64.to_bits();
    let (next, second) = (f64::from_bits(recorded + 1), f64::from_bits(recorded + 2));
    assert!(meets(
        Some(recorded),
        Some(f64::from_bits(recorded)),
        Comparison::Bits
    ));
    assert!(!meets(Some(recorded), Some(next), Comparison::Bits));
    assert!(meets(Some(recorded), Some(next), Comparison::OneUnit));
    assert!(!meets(Some(recorded), Some(second), Comparison::OneUnit));
    for arm in [Comparison::Bits, Comparison::OneUnit] {
        assert!(meets(None, None, arm));
        assert!(!meets(Some(recorded), None, arm));
        assert!(!meets(None, Some(next), arm));
    }
}

#[test]
fn a_nan_among_the_intervals_is_a_fault_at_a_rank_above_0() {
    let tail = 0.05 / 22.0;
    let mut intervals = exact(None, 8, Some((f64::NAN, 9.0)));
    let sentence = "an interval of the order bound holds a NaN";
    assert_eq!(fault(order_bound(&intervals, tail)), sentence);
    intervals[8] = (9.0, f64::NAN);
    assert_eq!(fault(order_bound(&intervals, tail)), sentence);
    intervals[8] = (9.0, 9.0);
    assert_eq!(order_bound(&intervals, tail), Ok([Some(1.0), Some(9.0)]));
    intervals[8] = (f64::NAN, f64::NAN);
    assert_eq!(order_bound(&intervals[1..], tail), Ok([None, None]));
}

#[test]
fn an_effect_of_another_kind_than_a_number_is_a_fault() {
    let sentence = "the smallest effect is no number";
    for refused in [r#""1""#, "null", "[1]", r#"{"value": 1}"#] {
        assert_eq!(
            fault(tolerance_of(&value(refused), 10.0, &lower())),
            sentence,
            "{refused}"
        );
    }
    for taken in ["1", "1.0", "true"] {
        assert!(
            tolerance_of(&value(taken), 10.0, &lower())
                .unwrap()
                .is_some(),
            "{taken}"
        );
    }
}

#[test]
fn each_input_on_which_the_script_raises_is_a_fault() {
    for entry in rows("raises") {
        let items = row(entry);
        let arguments = &items[1..items.len() - 1];
        let got = match (word(&items[0]), arguments) {
            ("ranks", [tail, limit]) => ranks(double(tail), count(limit))
                .find_map(Result::err)
                .map(Err::<(), _>),
            ("order_rank", [n, tail]) => Some(order_rank(count(n), double(tail)).map(drop)),
            ("order_bound", [given, tail]) => {
                Some(order_bound(&intervals(given), double(tail)).map(drop))
            }
            ("block_contrast", [block, Value::String(member), at, direction]) => {
                Some(block_contrast(block, member, absent(at), direction).map(drop))
            }
            ("tolerance_of", [effect, center, direction]) => {
                Some(tolerance_of(effect, double(center), direction).map(drop))
            }
            _ => panic!("a recorded call, not {entry:?}"),
        };
        fault(got.expect("a run that faults"));
    }
}
