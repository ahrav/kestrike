use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::LazyLock;

use super::*;
use crate::decimal::Decimal;
use crate::heap::asked;
use crate::hit_gate::Kind;
use crate::json::{self, Integer};
#[cfg(target_env = "gnu")]
use crate::measurement_frame::numbers_support::release;
use crate::measurement_frame::numbers_support::{Comparison, comparison, fewest, meets, word};
use crate::measurement_frame::test_support::{items as row, members as object};
use crate::measurement_frame::vocabulary::FAMILY;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_numbers.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn section<'a>(document: &'a Object, name: &str) -> &'a [Value] {
    match document.get(name) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {name}, not {other:?}"),
    }
}

fn rows(name: &str) -> &'static [Value] {
    section(&RECORDED, name)
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

const MAX_CELLS: u64 = 4096;

fn bounded(value: &Value) -> u64 {
    let limit = count(value);
    assert!(
        limit <= MAX_CELLS,
        "a recorded count of at most {MAX_CELLS}, not {limit}"
    );
    limit
}

fn double(value: &Value) -> f64 {
    match value {
        Value::Float(x) => *x,
        other => panic!("a float, not {other:?}"),
    }
}

/// The recorded document writes a double's bits as sixteen lowercase hexadecimal digits and writes null
/// for no value.
fn bits(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        Value::String(_) => {
            let digits = word(value);
            assert!(
                digits.len() == 16
                    && digits
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "sixteen lowercase hex digits, not {digits}"
            );
            Some(u64::from_str_radix(digits, 16).expect("sixteen hex digits"))
        }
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

fn panics(run: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(run)).is_err()
}

#[test]
fn an_empty_or_missing_section_of_the_recorded_document_is_refused() {
    let document = value(r#"{"ranks": [], "finite": [[1, false, null]], "order_bound": {}}"#);
    let document = object(&document);
    assert_eq!(section(document, "finite").len(), 1);
    for name in ["ranks", "order_bound", "tolerance_of"] {
        assert!(
            panics(|| {
                let _ = section(document, name);
            }),
            "{name}"
        );
    }
}

/// `identical` compares floats by their bits, so `-0.0` and `0.0` differ; `Value` equality counts them
/// equal.
fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| identical(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|((j, x), (k, y))| j == k && identical(x, y))
        }
        _ => a == b,
    }
}

#[test]
fn identical_values_agree_in_kind_order_and_the_sign_of_a_zero() {
    let start = value(r#"{"value": 10.0, "uncertainty": -0.0}"#);
    assert!(identical(&start, &start.clone()));
    for other in [
        r#"{"value": 10.0, "uncertainty": 0.0}"#,
        r#"{"value": 10, "uncertainty": -0.0}"#,
        r#"{"uncertainty": -0.0, "value": 10.0}"#,
    ] {
        assert!(!identical(&start, &value(other)), "{other}");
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
                    assert!(identical(drift.get("start").unwrap(), start), "{entry:?}");
                    assert!(identical(drift.get("end").unwrap(), end), "{entry:?}");
                    let got = |value: &Value| Some(double(value).to_bits());
                    assert_eq!(
                        got(drift.get("drift").unwrap()),
                        bits(expected.get("drift").unwrap())
                    );
                    let range = row(drift.get("range").unwrap());
                    let recorded = row(expected.get("range").unwrap());
                    assert_eq!((range.len(), recorded.len()), (2, 2), "{entry:?}");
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
        let (tail, limit) = (double(tail), bounded(limit));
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

fn whole(value: u64) -> Decimal {
    Decimal::from_integer(&Integer::from(value))
}

fn doubled(mut value: Decimal, times: u64) -> Decimal {
    for _ in 0..times {
        value = &value * 2;
    }
    value
}

fn pascal(last: usize) -> Vec<Vec<Decimal>> {
    let mut row = vec![whole(1)];
    let mut triangle = vec![row.clone()];
    for _ in 0..last {
        let mut next = vec![whole(1)];
        next.extend(row.windows(2).map(|pair| &pair[0] + &pair[1]));
        next.push(whole(1));
        row = next;
        triangle.push(row.clone());
    }
    triangle
}

/// `binomial_rank` returns the largest `k <= n` for which the sum of `C(n, i)` over `0 <= i < k` is at
/// most `level * 2^n`, where `row` is row `n` of Pascal's triangle, comparing exact decimals with the
/// positive `level` written as `numerator / 2^scale`.
fn binomial_rank(row: &[Decimal], level: f64) -> u64 {
    let n = row.len() - 1;
    let (mut numerator, mut scale) = (level, 0);
    while numerator.fract() != 0.0 {
        numerator *= 2.0;
        scale += 1;
    }
    let bound = doubled(whole(numerator as u64), u64::try_from(n).unwrap());
    let power = doubled(whole(1), scale);
    let (mut k, mut sum) = (0, whole(0));
    while k < n {
        let next = &sum + &row[k];
        if next.product(&power) > bound {
            break;
        }
        sum = next;
        k += 1;
    }
    u64::try_from(k).unwrap()
}

fn exact(first: Option<(f64, f64)>, count: u64, last: Option<(f64, f64)>) -> Vec<(f64, f64)> {
    let ladder = (1..=count).map(|v| (v as f64, v as f64));
    first.into_iter().chain(ladder).chain(last).collect()
}

#[test]
fn the_order_bound_is_the_binomial_order_statistic_at_the_split_bonferroni_level() {
    let tail = 0.05 / f64::from(2 * u32::try_from(FAMILY.len()).unwrap());
    let triangle = pascal(400);
    assert_eq!((fewest(tail), fewest(tail / 3.0)), (9, 11));
    assert_eq!(
        order_bound(&exact(None, 8, None), tail).unwrap(),
        [None, None]
    );
    let nine = exact(None, 8, Some((9.0, 9.0)));
    assert_eq!(order_bound(&nine, tail).unwrap(), [Some(1.0), Some(9.0)]);
    let k = binomial_rank(&triangle[40], tail) as f64;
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
            let expected = binomial_rank(&triangle[usize::try_from(n).unwrap()], level);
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
    let near = r#"{"value": 1.0, "uncertainty": 0.9999999999999999}"#;
    assert_eq!(
        drift_of(near, r#"{"value": 1e300, "uncertainty": 0.0}"#),
        Err(Text::from(problem))
    );
    let bounded = drift_of(near, r#"{"value": 1e290, "uncertainty": 0.0}"#).unwrap();
    assert!(double(bounded.get("drift").unwrap()).is_finite());
}

#[test]
fn fewest_takes_a_positive_finite_tail_alone() {
    assert_eq!((fewest(1.0), fewest(0.5), fewest(0.25)), (1, 1, 2));
    assert_eq!(fewest(f64::from_bits(1)), 1074);
    for tail in [0.0, -0.0, -1.0, f64::INFINITY, f64::NAN] {
        assert!(
            panics(|| {
                let _ = fewest(tail);
            }),
            "{tail}"
        );
    }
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
    let (bounded, three) =
        asked(|| -> Vec<(u64, u64)> { ranks(0.25, 3).take(3).map(Result::unwrap).collect() });
    assert_eq!(bounded, first);
    assert_eq!(
        few, three,
        "three pairs of a run to 4096 ask for the bytes of a run to 3"
    );
    let (last, all) = asked(|| ranks(0.25, 4096).map(Result::unwrap).last());
    assert_eq!(last.map(|(n, _)| n), Some(4096));
    assert!(
        few * 1000 < all,
        "three pairs asked for {few} bytes and every pair for {all}"
    );
}

fn run_at(n: u64) -> Ranks {
    let mut carried = start(0.25).unwrap();
    carried.n = n;
    Ranks {
        limit: u64::MAX,
        run: Run::Carrying(carried),
    }
}

/// A run carried to 2^63 values asks for limbs the allocator refuses: the marked fault, which holds
/// no sentence, is the run's last item.
#[test]
fn a_refused_reservation_inside_a_run_is_its_last_item() {
    let mut run = run_at(1 << 63);
    let refusal = run.next().expect("an item").expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(refusal.is_unfit(), "{refusal:?}");
    assert!(run.next().is_none());
    let mut taken = run_at(3);
    assert_eq!(taken.next(), Some(Ok((4, 1))));
}

#[cfg(target_env = "gnu")]
fn recording(machine: &str, name: &str, release: &str) -> Value {
    value(&format!(
        r#"{{"machine": "{machine}", "libc": ["{name}", "{release}"]}}"#
    ))
}

#[cfg(target_env = "gnu")]
fn reported_release() -> String {
    let out = std::process::Command::new("/usr/bin/getconf")
        .arg("GNU_LIBC_VERSION")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("getconf runs");
    assert!(out.status.success(), "getconf exits with {:?}", out.status);
    let line = String::from_utf8(out.stdout).expect("getconf writes UTF-8");
    line.trim()
        .strip_prefix("glibc ")
        .unwrap_or_else(|| panic!("getconf names glibc, not {line:?}"))
        .to_owned()
}

#[cfg(target_env = "gnu")]
#[test]
fn the_comparison_is_by_bits_on_the_recorded_machine_and_glibc_release_alone() {
    let release = String::from_utf8(release().unwrap().to_vec()).unwrap();
    let reported = reported_release();
    assert_eq!(release, reported);
    let machine = std::env::consts::ARCH;
    assert_eq!(
        comparison(&recording(machine, "glibc", &reported)),
        Comparison::Bits
    );
    for (machine, name, release) in [
        ("riscv128", "glibc", reported.as_str()),
        (machine, "musl", reported.as_str()),
        (machine, "glibc", "0.0"),
    ] {
        let first = recording(machine, name, release);
        assert_eq!(comparison(&first), Comparison::OneUnit, "{first:?}");
    }
    let first = RECORDED.get("recorded").expect("the recording is named");
    let header = object(first);
    let matching = word(header.get("machine").unwrap()) == machine
        && row(header.get("libc").unwrap())
            .iter()
            .map(word)
            .eq(["glibc", reported.as_str()]);
    let expected = if matching {
        Comparison::Bits
    } else {
        Comparison::OneUnit
    };
    assert_eq!(comparison(first), expected, "{first:?}");
}

#[test]
fn a_recording_with_an_empty_field_is_refused() {
    for first in [
        r#"{"machine": "", "libc": ["glibc", "2.34"]}"#,
        r#"{"machine": "aarch64", "libc": ["", "2.34"]}"#,
        r#"{"machine": "aarch64", "libc": ["glibc", ""]}"#,
    ] {
        assert!(
            panics(|| {
                let _ = comparison(&value(first));
            }),
            "{first}"
        );
    }
    let taken = value(r#"{"machine": "riscv128", "libc": ["glibc", "2.34"]}"#);
    assert_eq!(comparison(&taken), Comparison::OneUnit);
}

#[test]
fn a_value_one_unit_away_meets_the_one_unit_arm_alone() {
    let recorded = 0.1f64.to_bits();
    for (got, one_unit) in [
        (recorded + 1, true),
        (recorded - 1, true),
        (recorded + 2, false),
        (recorded - 2, false),
    ] {
        let got = Some(f64::from_bits(got));
        assert!(!meets(Some(recorded), got, Comparison::Bits));
        assert_eq!(
            meets(Some(recorded), got, Comparison::OneUnit),
            one_unit,
            "{got:?}"
        );
    }
    assert!(meets(
        Some(recorded),
        Some(f64::from_bits(recorded)),
        Comparison::Bits
    ));
    let next = f64::from_bits(recorded + 1);
    for arm in [Comparison::Bits, Comparison::OneUnit] {
        assert!(meets(None, None, arm));
        assert!(!meets(Some(recorded), None, arm));
        assert!(!meets(None, Some(next), arm));
    }
}

#[test]
fn the_one_unit_arm_holds_between_positive_finite_values_alone() {
    let infinity = f64::INFINITY.to_bits();
    for (expected, got) in [
        (f64::MAX.to_bits(), f64::INFINITY),
        (infinity, f64::MAX),
        (infinity, f64::from_bits(infinity + 1)),
        (1, 0.0),
        ((-0.0f64).to_bits(), f64::from_bits(0x7fff_ffff_ffff_ffff)),
    ] {
        assert!(
            !meets(Some(expected), Some(got), Comparison::OneUnit),
            "{expected:016x} against {got:?}"
        );
    }
    assert!(meets(Some(1), Some(f64::from_bits(2)), Comparison::OneUnit));
    for same in [f64::INFINITY, f64::NAN, 0.0] {
        assert!(meets(Some(same.to_bits()), Some(same), Comparison::OneUnit));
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
        let Some((call, rest)) = row(entry).split_first() else {
            panic!("a recorded call, not {entry:?}");
        };
        let Some((class, arguments)) = rest.split_last() else {
            panic!("a recorded call and the class it raised, not {entry:?}");
        };
        assert!(!word(class).is_empty(), "{entry:?} names the class raised");
        let got = match (word(call), arguments) {
            ("ranks", [tail, limit]) => ranks(double(tail), bounded(limit))
                .find_map(Result::err)
                .map(Err::<(), _>),
            ("order_rank", [n, tail]) => Some(order_rank(bounded(n), double(tail)).map(drop)),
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
