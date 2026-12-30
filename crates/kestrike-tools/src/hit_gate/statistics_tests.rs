//! The cases of one arm's statistics, and the builders of samples, runs and a campaign's runs that the
//! cases of a cell's judgment share. Each recorded value is what the gate gives on the same input, read
//! from `statistics_recorded.json`, whose first member names the commit and the interpreter's release.

use std::sync::LazyLock;

use super::{
    Arm, GRANTS, Run, Sample, Stratum, arm_stats, grow, hit_latencies, lag_us, latency_us,
    microseconds, ms, quantile, room, wait_us,
};
use crate::decimal::Decimal;
use crate::heap::{asked, limited, refusals};
use crate::hit_gate::{Kind, QUANTILES};
use crate::json::{self, Integer, Value};
use crate::python;
use crate::text::Text;

/// How [`shaped`] times and tags each sample: the first attempt `lag` us after the intended send, the
/// admission `wait` us after that, and one stratum and source for all.
#[derive(Clone, Copy)]
pub(crate) struct Shape {
    pub(crate) lag: u64,
    pub(crate) wait: u64,
    pub(crate) stratum: Stratum,
    pub(crate) source: u64,
}

/// Hits of source 0, attempted and admitted at their intended send.
pub(crate) const HIT: Shape = Shape {
    lag: 0,
    wait: 0,
    stratum: Stratum::Hit,
    source: 0,
};

/// The latency of sample `i` is `latency + i % 100` us.
pub(crate) fn spread(latency: u64) -> impl Fn(u64) -> u64 {
    move |i| latency + i % 100
}

/// `n` samples 10 us apart, sample `i` of record `i % 4` with the latency `latency(i)`.
pub(crate) fn shaped(n: u64, latency: impl Fn(u64) -> u64, shape: Shape) -> Vec<Sample> {
    (0..n)
        .map(|i| {
            let intended = 10 * i;
            Sample::new(
                intended,
                intended + shape.lag,
                intended + shape.lag + shape.wait,
                intended + latency(i),
                i % 4,
                shape.stratum,
                shape.source,
            )
            .expect("a case's latency covers its lag and wait")
        })
        .collect()
}

/// `n` hits of source 0, sample `i` with the latency `latency + i % 100` us.
pub(crate) fn samples(n: u64, latency: u64) -> Vec<Sample> {
    shaped(n, spread(latency), HIT)
}

/// A run of source 0 whose id is `r` and its block and slot.
pub(crate) fn run(block: u64, slot: u64, arm: Arm, samples: Vec<Sample>, null: bool) -> Run {
    Run {
        id: Text::from(format!("r{block}{slot}")),
        block,
        slot,
        arm,
        null,
        samples,
        source: 0,
    }
}

/// The block orders of [`campaign_runs`] when a case names none.
pub(crate) const TEMPLATES: [&str; 4] = ["ABBA", "BAAB", "ABBA", "BAAB"];

/// Two null blocks of the main revision at `a_us`, then two candidate blocks whose `B` runs are at
/// `b_us`, one run of `n` samples per position, in the block orders `templates`.
pub(crate) fn campaign_runs(a_us: u64, b_us: u64, n: u64, templates: [&str; 4]) -> Vec<Run> {
    let mut runs = Vec::new();
    for (block, pattern) in (0_u64..).zip(templates) {
        for (slot, letter) in (0_u64..).zip(pattern.chars()) {
            let arm = if letter == 'A' { Arm::A } else { Arm::B };
            let latency = if block < 2 || arm == Arm::A {
                a_us
            } else {
                b_us
            };
            runs.push(run(block, slot, arm, samples(n, latency), block < 2));
        }
    }
    runs
}

/// The recorded value of the case `name` in the recorded file `fixture`.
pub(crate) fn case<'a>(fixture: &'a Value, name: &str) -> &'a Value {
    let Value::Object(top) = fixture else {
        panic!("a recorded file is an object");
    };
    match top.get("cases") {
        Some(Value::Object(cases)) => cases
            .get(name)
            .unwrap_or_else(|| panic!("the case {name} is recorded")),
        _ => panic!("a recorded file holds its cases"),
    }
}

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("statistics_recorded.json")).expect("the recorded file is JSON")
});

fn recorded(name: &str) -> &'static Value {
    case(&RECORDED, name)
}

/// Whether `found` is `recorded` in every member, its order and each number's kind and sign. Two values
/// are equal with a zero of either sign in one place, so their written forms are compared too.
pub(crate) fn same(found: &Value, recorded: &Value) -> bool {
    found == recorded && python::repr(found) == python::repr(recorded)
}

/// `runs` with the sources 0 and 1 exchanged on each run and each sample.
pub(crate) fn relabeled(runs: &[Run]) -> Vec<Run> {
    let exchanged = |sample: &Sample| {
        Sample::new(
            sample.intended(),
            sample.attempted(),
            sample.admitted(),
            sample.end(),
            sample.record(),
            sample.stratum(),
            1 - sample.source(),
        )
        .expect("the times stand as they were")
    };
    let mut out = runs.to_vec();
    for run in &mut out {
        run.source = 1 - run.source;
        for sample in &mut run.samples {
            *sample = exchanged(sample);
        }
    }
    out
}

pub(crate) fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

fn figure(value: &Value, key: &str) -> f64 {
    match member(value, key) {
        Value::Float(figure) => *figure,
        other => panic!("{key} is a float, not {other:?}"),
    }
}

pub(crate) fn number(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a u64"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn numbers(value: &Value) -> Vec<u64> {
    items(value).iter().map(number).collect()
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("a case's JSON parses")
}

/// Four records of size 1, as the cases of one arm declare them.
fn sizes() -> Vec<Value> {
    items(&parsed("[[1, 0], [1, 0], [1, 0], [1, 0]]")).to_vec()
}

fn stats(runs: &[Run], records: &[Value]) -> (Value, Vec<u64>) {
    let members: Vec<&Run> = runs.iter().collect();
    let (stats, hits) = arm_stats(&members, records).expect("the records cover every sample");
    (Value::Object(stats), hits)
}

fn raises(name: &str) -> &'static Value {
    member(recorded(name), "raises")
}

#[test]
fn quantiles_are_nearest_rank() {
    let values: Vec<u64> = (1..=100).collect();
    let found: Vec<u64> = QUANTILES
        .iter()
        .map(|(_, q)| quantile(&values, *q).expect("100 values hold every rank"))
        .collect();
    assert_eq!(found, [50, 90, 99, 100]);
    assert_eq!(found, numbers(recorded("quantiles_are_nearest_rank")));
}

#[test]
fn latency_runs_from_the_intended_send_through_a_late_admission() {
    let late = Shape {
        lag: 20,
        wait: 480,
        ..HIT
    };
    let runs = [run(0, 0, Arm::B, shaped(100, spread(600), late), false)];
    let first = runs[0].samples[0];
    assert_eq!(
        (latency_us(&first), lag_us(&first), wait_us(&first)),
        (600, 20, 480)
    );
    let (stats, hits) = stats(&runs, &sizes());
    assert_eq!(
        hits[0], 600,
        "a GET admitted 500 us late counts its wait from the intended send"
    );
    assert_eq!(
        (figure(&stats, "pooled_lag_p99"), figure(&stats, "lag_max")),
        (0.02, 0.02)
    );
    assert_eq!(
        (
            figure(&stats, "pooled_wait_p99"),
            figure(&stats, "wait_max")
        ),
        (0.48, 0.48)
    );
    let recorded = recorded("latency_runs_from_the_intended_send_through_a_late_admission");
    assert!(same(&stats, member(recorded, "stats")), "{stats:?}");
    assert_eq!(hits, numbers(member(recorded, "hits")));
}

#[test]
fn residual_owner_traffic_is_counted_apart_by_stratum_and_never_pooled() {
    let other = Shape { source: 1, ..HIT };
    let missed = Shape {
        stratum: Stratum::Miss,
        source: 1,
        ..HIT
    };
    let mut values = samples(1_000, 100);
    values.extend(shaped(500, spread(9_000), other));
    values.extend(shaped(7, spread(100), missed));
    let runs = [run(0, 0, Arm::B, values, false)];
    let (stats, _) = stats(&runs, &sizes());
    assert_eq!(number(member(&stats, "hits")), 1_000);
    assert_eq!(
        *member(&stats, "residual"),
        parsed(r#"{"hit": 500, "miss": 7, "refused": 0, "error": 0}"#)
    );
    assert!(figure(&stats, "p99") < 1.0);
    assert!(figure(&stats, "residual_p99") > 9.0);
    let name = "residual_owner_traffic_is_counted_apart_by_stratum_and_never_pooled";
    assert!(same(&stats, recorded(name)), "{stats:?}");
    let exchanged = relabeled(&runs);
    assert_eq!(
        (exchanged[0].source, exchanged[0].samples[0].source()),
        (1, 1)
    );
    let (relabeled, _) = self::stats(&exchanged, &sizes());
    assert!(
        same(&relabeled, recorded(&format!("{name}/relabeled"))),
        "a run routed to source 1 pools its samples of source 1: {relabeled:?}"
    );
    assert!(same(&relabeled, &stats));
}

/// Of 100 routed samples, two refusals lag 10 and 30 us and wait 20 and 40 us, and the 98 hits are on
/// time: each p99 is the smaller figure and each maximum the larger.
#[test]
fn lag_and_wait_figures_pool_every_routed_sample_at_their_own_ranks() {
    let refused = |lag, wait| Shape {
        lag,
        wait,
        stratum: Stratum::Refused,
        ..HIT
    };
    let mut values = samples(98, 100);
    values.extend(shaped(1, spread(100), refused(10, 20)));
    values.extend(shaped(1, spread(100), refused(30, 40)));
    let (stats, _) = stats(&[run(0, 0, Arm::B, values, false)], &sizes());
    assert_eq!(
        ["pooled_lag_p99", "lag_max", "pooled_wait_p99", "wait_max"].map(|key| figure(&stats, key)),
        [0.01, 0.03, 0.02, 0.04]
    );
    let name = "lag_and_wait_figures_pool_every_routed_sample_at_their_own_ranks";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

/// A zero of the other sign, or a whole float for an integer, equals its twin as a value and differs
/// from it as written.
#[test]
fn a_whole_result_is_compared_in_each_numbers_sign_and_kind() {
    let (zero, negative) = (Value::Float(0.0), Value::Float(-0.0));
    assert_eq!(zero, negative);
    assert!(!same(&negative, &zero));
    assert!(same(&zero, &zero));
    assert!(!same(
        &parsed(r#"{"a": 1, "b": 2}"#),
        &parsed(r#"{"b": 2, "a": 1}"#)
    ));
    assert!(!same(&parsed("[1]"), &parsed("[1.0]")));
    assert!(same(
        &parsed(r#"{"a": [1, -0.0]}"#),
        &parsed(r#"{"a": [1, -0.0]}"#)
    ));
}

#[test]
fn misses_refusals_and_errors_are_counted_beside_the_hits() {
    let mut values = samples(90, 100);
    for stratum in [Stratum::Miss, Stratum::Refused] {
        values.extend(shaped(5, spread(100), Shape { stratum, ..HIT }));
    }
    let (stats, _) = stats(&[run(0, 0, Arm::B, values, false)], &sizes());
    assert_eq!(
        (member(&stats, "strata"), number(member(&stats, "hits"))),
        (
            &parsed(r#"{"hit": 90, "miss": 5, "refused": 5, "error": 0}"#),
            90
        )
    );
    let name = "misses_refusals_and_errors_are_counted_beside_the_hits";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

#[test]
fn an_arm_with_no_routed_sample_has_no_figure() {
    let values = shaped(10, spread(100), Shape { source: 1, ..HIT });
    let (stats, hits) = stats(&[run(0, 0, Arm::B, values, false)], &sizes());
    assert!(hits.is_empty());
    for key in [
        "pooled_lag_p99",
        "lag_max",
        "pooled_wait_p99",
        "wait_max",
        "p50",
        "p90",
        "p99",
        "p999",
    ] {
        assert_eq!(*member(&stats, key), Value::Null, "{key}");
    }
    assert_eq!(*member(&stats, "sizes"), parsed("{}"));
    assert_eq!(figure(&stats, "residual_p99"), 0.109);
    let name = "an_arm_with_no_routed_sample_has_no_figure";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

#[test]
fn the_sizes_of_an_arm_are_keyed_and_ordered_by_the_text_of_the_records_size() {
    let document = crate::hit_gate::test_support::filled();
    let records = member(
        member(
            member(member(&document, "qualification"), "workloads"),
            "request-weighted",
        ),
        "records",
    );
    let (stats, _) = stats(
        &[run(0, 0, Arm::B, samples(400, 100), false)],
        items(records),
    );
    let Value::Object(sizes) = member(&stats, "sizes") else {
        panic!("the sizes are an object");
    };
    let keys: Vec<&Text> = sizes.iter().map(|(key, _)| key).collect();
    assert_eq!(
        keys,
        ["15743", "241011", "8076", "8192"]
            .map(Text::from)
            .iter()
            .collect::<Vec<_>>()
    );
    let name = "the_sizes_of_an_arm_are_keyed_and_ordered_by_the_text_of_the_records_size";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

/// A size that is the text `8192` and one that is the number 8192 pool under one key.
#[test]
fn a_size_is_keyed_by_its_text_whatever_its_kind() {
    let records = parsed(r#"[[8192, 0], ["8192", 0], [1, 0], [1, 0]]"#);
    let (stats, _) = stats(
        &[run(0, 0, Arm::B, samples(4, 100), false)],
        items(&records),
    );
    assert_eq!(
        *member(member(member(&stats, "sizes"), "8192"), "hits"),
        parsed("2")
    );
    let name = "a_size_is_keyed_by_its_text_whatever_its_kind";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

/// The samples name the records 3, 2, 1 and 0 in that order. A record that is an empty list, null or a
/// text is a fault that names the record and the type of what stands there, and the first sample's
/// record where two records are unreadable. On the text record the gate takes the text's first character
/// as the size, where the library returns its fault.
#[test]
fn a_record_that_is_no_list_holding_its_size_is_a_fault() {
    let mut backwards = samples(4, 100);
    backwards.reverse();
    let runs = [run(0, 0, Arm::B, backwards, false)];
    let members: Vec<&Run> = runs.iter().collect();
    let name = "a_record_that_is_no_list_holding_its_size_is_a_fault";
    let sentence = |kind: &str, at: u64| {
        format!("the workload's record {at} is no list that starts with its size: {kind}")
    };
    for (row, records, expected) in [
        ("empty", "[[1, 0], [], [1, 0], [1, 0]]", sentence("list", 1)),
        ("two", "[[1, 0], [], [1, 0], null]", sentence("None", 3)),
        (
            "null",
            "[[1, 0], [1, 0], [1, 0], null]",
            sentence("None", 3),
        ),
        (
            "text",
            r#"[[1, 0], [1, 0], [1, 0], "1x"]"#,
            sentence("str", 3),
        ),
    ] {
        let refusal = arm_stats(&members, items(&parsed(records))).expect_err(row);
        assert_eq!(refusal.kind(), Kind::Fault, "{row}");
        assert_eq!(refusal.sentence().to_str(), Some(&*expected), "{row}");
    }
    for (row, error) in [
        ("empty", "IndexError"),
        ("two", "TypeError"),
        ("null", "TypeError"),
    ] {
        assert_eq!(
            *raises(&format!("{name}/{row}")),
            Value::String(Text::from(error)),
            "{row}"
        );
    }
    assert_eq!(
        *member(member(recorded(&format!("{name}/text")), "sizes"), "1"),
        parsed(r#"{"hits": 4, "p90": 0.103, "p99": 0.103}"#)
    );
}

#[test]
fn a_record_index_past_the_workloads_records_is_a_fault() {
    let runs = [run(0, 0, Arm::B, samples(4, 100), false)];
    let records = &sizes()[..2];
    let refusal = arm_stats(&runs.iter().collect::<Vec<_>>(), records)
        .expect_err("sample 2 names the third of two records");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_str(),
        Some("a sample's record 2 lies past the workload's 2 records")
    );
    assert_eq!(
        *raises("a_record_index_past_the_workloads_records_is_a_fault"),
        Value::String(Text::from("IndexError"))
    );
    let all = arm_stats(&runs.iter().collect::<Vec<_>>(), &sizes());
    assert!(all.is_ok(), "four records cover every sample: {all:?}");
}

#[test]
fn each_quantile_takes_the_nearest_rank_at_every_length() {
    let rows = items(recorded(
        "each_quantile_takes_the_nearest_rank_at_every_length",
    ));
    assert_eq!(rows.len(), 14);
    for row in rows {
        let [length, expected] = items(row) else {
            panic!("a row is a length and its quantiles");
        };
        let values: Vec<u64> = (0..number(length)).collect();
        let found: Vec<u64> = QUANTILES
            .iter()
            .map(|(_, q)| quantile(&values, *q).expect("a value at each rank"))
            .collect();
        assert_eq!(found, numbers(expected), "{} values", values.len());
    }
}

#[test]
fn the_quantile_of_no_value_is_none() {
    for (name, q) in QUANTILES {
        assert_eq!(quantile::<u64>(&[], q), None, "{name}");
        assert_eq!(quantile(&[7_u64], q), Some(7), "{name}");
    }
    assert_eq!(quantile(&[7_u64], (1, 0)), None, "a denominator of zero");
    assert_eq!(quantile(&[7_u64], (2, 1)), None, "a rank past the list");
    assert_eq!(quantile(&[7_u64, 8], (1, 1)), Some(8), "the last rank");
    assert_eq!(
        *raises("the_quantile_of_no_value_is_none"),
        Value::String(Text::from("IndexError"))
    );
}

#[test]
fn ms_writes_the_nearest_double_of_a_whole_counts_thousandth() {
    let rows = items(recorded(
        "ms_writes_the_nearest_double_of_a_whole_counts_thousandth",
    ));
    assert_eq!(rows.len(), 7);
    for row in rows {
        let [count, written] = items(row) else {
            panic!("a row is a count and its written figure");
        };
        let Value::Float(written) = written else {
            panic!("a written figure is a float");
        };
        let count = Decimal::from_integer(&Integer::from(number(count)));
        assert_eq!(
            ms(&count).map(f64::to_bits),
            Some(written.to_bits()),
            "{count:?}"
        );
    }
}

/// Each row is a declared millisecond number and what the gate's `ms` writes for the exact
/// microseconds of it: half a microsecond, a tenth of one, the smallest subnormal, a negative value, and
/// two numbers whose microseconds rounded to a double and then divided by 1,000 give another double.
#[test]
fn ms_writes_the_nearest_double_of_an_exact_values_thousandth() {
    let rows = items(recorded(
        "ms_writes_the_nearest_double_of_an_exact_values_thousandth",
    ));
    assert_eq!(rows.len(), 10);
    for row in rows {
        let [declared, written] = items(row) else {
            panic!("a row is a declared number and its written figure");
        };
        let Value::Float(written) = written else {
            panic!("a written figure is a float");
        };
        let exact = microseconds(declared).expect("a declared number is finite");
        assert_eq!(
            ms(&exact).map(f64::to_bits),
            Some(written.to_bits()),
            "{declared:?}"
        );
    }
    let half = microseconds(&Value::Float(0.0005)).expect("finite");
    assert_eq!(half, Decimal::from_float(0.5).expect("finite"));
    assert_eq!(
        ms(&half).map(f64::to_bits),
        Some(0.0005_f64.to_bits()),
        "half a microsecond"
    );
    for declared in [8.9332, 2.32176] {
        let exact = microseconds(&Value::Float(declared)).expect("finite");
        assert_eq!(ms(&exact).map(f64::to_bits), Some(declared.to_bits()));
        assert_ne!(
            (exact.nearest() / 1000.0).to_bits(),
            declared.to_bits(),
            "rounding twice gives another double for {declared}"
        );
    }
}

/// Each row is a declared millisecond number and what the gate's `ms` gives for its exact
/// microseconds. 3 and 10^308 have a double. The thousandth of the microseconds of 10^309 and of
/// 10^401 lies past the largest double: the gate raises its overflow there, and `ms` is `None`.
#[test]
fn ms_of_a_value_past_the_largest_double_is_none() {
    let power = |zeros: usize| {
        let digits = format!("1{}", "0".repeat(zeros));
        Value::Integer(Integer::from_digits(false, &digits).expect("digits"))
    };
    let expected = [
        (Value::Integer(Integer::from(3_u64)), Some(3.0_f64)),
        (power(308), Some(1e308)),
        (power(309), None),
        (power(401), None),
    ];
    let rows = items(recorded("ms_of_a_value_past_the_largest_double_is_none"));
    assert_eq!(rows.len(), expected.len());
    for ((declared, written), row) in expected.iter().zip(rows) {
        let exact = microseconds(declared).expect("a declared number is finite");
        assert_eq!(
            ms(&exact).map(f64::to_bits),
            written.map(f64::to_bits),
            "{declared:?}"
        );
        let recorded = match written {
            Some(written) => Value::Float(*written),
            None => parsed(r#"{"raises": "OverflowError"}"#),
        };
        assert_eq!(items(row), [declared.clone(), recorded], "{declared:?}");
    }
}

#[test]
fn microseconds_is_the_exact_decimal_of_a_declared_number_times_a_thousand() {
    let decimal =
        |digits: &str| Decimal::from_integer(&Integer::from_digits(false, digits).expect("digits"));
    assert_eq!(microseconds(&Value::Float(0.05)), Some(decimal("50")));
    assert_eq!(
        microseconds(&Value::Float(0.0005)),
        Decimal::from_float(0.5)
    );
    assert_eq!(
        microseconds(&Value::Float(0.1)),
        Some(decimal("100")),
        "the shortest text of 0.1 is exact, not the double's binary value"
    );
    let huge = format!("1{}", "0".repeat(400));
    assert_eq!(
        microseconds(&Value::Integer(
            Integer::from_digits(false, &huge).expect("digits")
        )),
        Some(decimal(&format!("{huge}000")))
    );
    for value in [
        Value::Bool(true),
        Value::Null,
        Value::String(Text::from("1")),
        Value::Float(f64::INFINITY),
    ] {
        assert_eq!(microseconds(&value), None, "{value:?}");
    }
}

#[test]
fn a_sample_whose_times_fall_out_of_order_is_none() {
    let at =
        |times: [u64; 4]| Sample::new(times[0], times[1], times[2], times[3], 0, Stratum::Hit, 0);
    assert!(at([5, 5, 5, 5]).is_some(), "equal times are in order");
    assert!(at([1, 2, 3, 4]).is_some());
    for times in [[2, 1, 3, 4], [1, 3, 2, 4], [1, 2, 4, 3]] {
        assert_eq!(at(times), None, "{times:?}");
    }
}

#[test]
fn a_sample_reads_back_each_field_it_was_built_with() {
    let sample = Sample::new(1, 2, 3, 4, 5, Stratum::Refused, 6).expect("in order");
    assert_eq!(
        (
            sample.intended(),
            sample.attempted(),
            sample.admitted(),
            sample.end(),
            sample.record(),
            sample.stratum(),
            sample.source()
        ),
        (1, 2, 3, 4, 5, Stratum::Refused, 6)
    );
}

#[test]
fn a_stratum_is_named_by_its_text() {
    for name in crate::hit_gate::STRATA {
        let stratum = Stratum::named(name).expect("a stratum of STRATA");
        assert_eq!(stratum.name(), name);
    }
    assert_eq!(Stratum::named("passed"), None);
    assert_eq!(Stratum::named("Hit"), None);
}

/// A reservation past what a vector holds is the marked fault, which holds no sentence and names no
/// list, from the exact reservation and from the growing one, with no request of the allocator
/// refused, and leaves the list as it was. The same reservation of four members succeeds on a list
/// of its own for each.
#[test]
fn a_reservation_past_what_a_vec_holds_is_the_marked_fault_and_keeps_the_list() {
    for (name, reserve) in [
        ("exact", room as fn(&mut Vec<u64>, usize) -> _),
        ("growing", grow),
    ] {
        let mut values: Vec<u64> = vec![7];
        values.shrink_to_fit();
        assert_eq!(values.capacity(), 1, "{name}");
        let (refused, turned_back) = refusals(|| reserve(&mut values, usize::MAX / 2));
        let refusal = refused.expect_err(name);
        assert_eq!(refusal.kind(), Kind::Fault, "{name}");
        assert!(refusal.is_unfit(), "{name}: {refusal:?}");
        assert_eq!(refusal.sentence().to_str(), Some(""), "{name}");
        assert_eq!(turned_back, 0, "{name}: requests a limit refused");
        assert_eq!(values, [7], "{name}");
        assert!(
            reserve(&mut values, 4).is_ok(),
            "{name}: room for four more members is granted"
        );
        assert!(values.capacity() >= 5, "{name}");
    }
}

/// A list of one member asked for 1,024 more under a limit below that room: the one request is the
/// list's new room of 1,025 members, the limit refuses it, and the exact and the growing reservation
/// each return the marked fault with nothing more asked. Under a limit of 0 the same holds.
#[test]
fn a_reservation_the_allocator_refuses_is_the_marked_fault_and_asks_no_more() {
    for (name, reserve) in [
        ("exact", room as fn(&mut Vec<u64>, usize) -> _),
        ("growing", grow),
    ] {
        for limit in [4096, 0] {
            let mut values: Vec<u64> = vec![7];
            values.shrink_to_fit();
            assert_eq!(values.capacity(), 1, "{name}");
            let ((refused, turned_back), bytes) =
                limited(limit, || asked(|| refusals(|| reserve(&mut values, 1024))));
            let refusal = refused.expect_err(name);
            assert!(refusal.is_unfit(), "{name} under {limit}: {refusal:?}");
            assert_eq!(
                turned_back, 1,
                "{name} under {limit}: requests the limit refused"
            );
            assert_eq!(
                bytes,
                1025 * size_of::<u64>(),
                "{name} under {limit}: bytes asked"
            );
            assert_eq!(values, [7], "{name} under {limit}");
        }
    }
}

/// A sample at `t` us, first attempted `lag` us later, admitted `wait` us after that and ended
/// `latency` us after `t`.
fn sample(t: u64, timing: [u64; 3], record: u64, stratum: Stratum, source: u64) -> Sample {
    let [lag, wait, latency] = timing;
    Sample::new(
        t,
        t + lag,
        t + lag + wait,
        t + latency,
        record,
        stratum,
        source,
    )
    .expect("a case's latency covers its lag and wait")
}

/// A miss and a refusal among hits of two sources, in no order of latency: the hits of both sources
/// stand in input order.
#[test]
fn hit_latencies_take_each_hit_of_every_source_in_input_order() {
    let values = [
        sample(0, [0, 0, 300], 0, Stratum::Hit, 0),
        sample(10, [0, 0, 100], 1, Stratum::Miss, 0),
        sample(20, [0, 0, 200], 2, Stratum::Hit, 1),
        sample(30, [0, 0, 50], 3, Stratum::Hit, 0),
        sample(40, [0, 0, 400], 0, Stratum::Refused, 1),
        sample(50, [0, 0, 250], 1, Stratum::Hit, 0),
    ];
    let found: Vec<u64> = hit_latencies(&values).collect();
    assert_eq!(found, [300, 200, 50, 250]);
    let name = "hit_latencies_take_each_hit_of_every_source_in_input_order";
    assert_eq!(found, numbers(recorded(name)));
}

/// The hit iterator reads a sample when it is pulled: building it reads none, its first `next` reads
/// the one hit it returns, and its second reads past a miss to the next hit.
#[test]
fn hit_latencies_read_no_sample_before_they_are_pulled() {
    let values = [
        sample(0, [0, 0, 300], 0, Stratum::Hit, 0),
        sample(10, [0, 0, 100], 1, Stratum::Miss, 0),
        sample(20, [0, 0, 200], 2, Stratum::Hit, 1),
    ];
    let read = std::cell::Cell::new(0);
    let mut hits = hit_latencies(values.iter().inspect(|_| read.set(read.get() + 1)));
    assert_eq!(read.get(), 0, "building the iterator reads no sample");
    assert_eq!((hits.next(), read.get()), (Some(300), 1));
    assert_eq!((hits.next(), read.get()), (Some(200), 3));
    assert_eq!((hits.next(), read.get()), (None, 3));
}

/// 1,000 routed hits in descending order of lag and wait, sample `i` lagging `999 - i` us and waiting
/// twice that, beside ten hits of another source that lag and wait longer than any routed one. Each
/// figure takes its rank over the routed samples alone: the p99 and the largest of 1,000 values stand
/// apart, and so do the p999 and the largest.
#[test]
fn lag_and_wait_figures_take_their_ranks_over_the_routed_samples_alone() {
    let mut values: Vec<Sample> = (0..1_000)
        .map(|i| {
            sample(
                10 * i,
                [999 - i, 2 * (999 - i), 5_000],
                i % 4,
                Stratum::Hit,
                0,
            )
        })
        .collect();
    values
        .extend((0..10).map(|i| sample(10 * i, [10_000, 20_000, 40_000], i % 4, Stratum::Hit, 1)));
    let (stats, _) = stats(&[run(0, 0, Arm::B, values, false)], &sizes());
    assert_eq!(
        [
            "pooled_lag_p99",
            "lag_max",
            "pooled_wait_p99",
            "wait_max",
            "residual_p99"
        ]
        .map(|key| figure(&stats, key)),
        [0.989, 0.999, 1.978, 1.998, 40.0]
    );
    let name = "lag_and_wait_figures_take_their_ranks_over_the_routed_samples_alone";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

/// A routed miss names record 2, which is null, and a hit of another source names record 7, past the
/// four records: neither is read, and the routed hits of records 0 and 1 pool by their sizes.
#[test]
fn a_record_is_read_only_for_a_routed_hit() {
    let values = vec![
        sample(0, [0, 0, 100], 0, Stratum::Hit, 0),
        sample(10, [0, 0, 100], 1, Stratum::Hit, 0),
        sample(20, [0, 0, 100], 2, Stratum::Miss, 0),
        sample(30, [0, 0, 100], 7, Stratum::Hit, 1),
    ];
    let records = parsed("[[1, 0], [2, 0], null, [1, 0]]");
    let (stats, _) = stats(&[run(0, 0, Arm::B, values, false)], items(&records));
    let name = "a_record_is_read_only_for_a_routed_hit";
    assert!(same(&stats, recorded(name)), "{stats:?}");
    assert_eq!(
        *member(&stats, "sizes"),
        parsed(
            r#"{"1": {"hits": 1, "p90": 0.1, "p99": 0.1}, "2": {"hits": 1, "p90": 0.1, "p99": 0.1}}"#
        )
    );
}

/// Record 0's size is a list that holds a text of U+0378, which Unicode 13.0 does not assign, and
/// record 1's is the text that the gate writes for that list, `['\u0378']` with a backslash. The gate
/// writes the escape for the list and pools both records under one key; the library writes U+0378 as
/// it is and keys them apart. The library and the gate report identical statistics for size `1`,
/// shared by records 2 and 3. With record 1's size the text that spells the list with U+0378 itself,
/// the library pools both records under one key, and the gate keys the escaped list and the text
/// apart.
#[test]
fn a_nested_text_of_a_size_is_written_as_it_is() {
    let mut records = items(&parsed(r#"[[0, 0], ["['\\u0378']", 0], [1, 0], [1, 0]]"#)).to_vec();
    records[0] = Value::Array(vec![
        Value::Array(vec![Value::String(Text::from("\u{378}"))]),
        Value::Integer(Integer::from(0_u64)),
    ]);
    let (stats, _) = stats(&[run(0, 0, Arm::B, samples(4, 100), false)], &records);
    let Value::Object(sizes) = member(&stats, "sizes") else {
        panic!("the sizes are an object");
    };
    let keys: Vec<&Text> = sizes.iter().map(|(key, _)| key).collect();
    assert_eq!(
        keys,
        ["1", "['\\u0378']", "['\u{378}']"]
            .map(Text::from)
            .iter()
            .collect::<Vec<_>>()
    );
    let hits = |sizes: &Value, key: &str| member(member(sizes, key), "hits").clone();
    let found = member(&stats, "sizes");
    assert_eq!(hits(found, "['\u{378}']"), parsed("1"));
    assert_eq!(hits(found, "['\\u0378']"), parsed("1"));
    let recorded = recorded("a_nested_text_of_a_size_is_written_as_it_is");
    let Value::Object(gate) = member(recorded, "sizes") else {
        panic!("the recorded sizes are an object");
    };
    assert_eq!(gate.len(), 2);
    assert_eq!(hits(member(recorded, "sizes"), "['\\u0378']"), parsed("2"));
    assert!(same(
        member(found, "1"),
        member(member(recorded, "sizes"), "1")
    ));
    for key in ["hits", "p50", "p90", "p99", "p999"] {
        assert!(same(member(&stats, key), member(recorded, key)), "{key}");
    }
    records[1] = Value::Array(vec![
        Value::String(Text::from("['\u{378}']")),
        Value::Integer(Integer::from(0_u64)),
    ]);
    let (stats, _) = self::stats(&[run(0, 0, Arm::B, samples(4, 100), false)], &records);
    assert!(
        same(
            member(&stats, "sizes"),
            &parsed(
                r#"{"1": {"hits": 2, "p90": 0.103, "p99": 0.103},
                "['\u0378']": {"hits": 2, "p90": 0.101, "p99": 0.101}}"#
            )
        ),
        "the list and the text that spells it share the key that holds U+0378: {stats:?}"
    );
    let recorded = self::recorded("a_nested_text_of_a_size_is_written_as_it_is/spelled");
    assert!(
        same(
            member(recorded, "sizes"),
            &parsed(
                r#"{"1": {"hits": 2, "p90": 0.103, "p99": 0.103},
                "['\\u0378']": {"hits": 1, "p90": 0.1, "p99": 0.1},
                "['\u0378']": {"hits": 1, "p90": 0.101, "p99": 0.101}}"#
            )
        ),
        "the gate keys the escaped list and the text apart"
    );
    for key in ["hits", "p50", "p90", "p99", "p999"] {
        assert!(same(member(&stats, key), member(recorded, key)), "{key}");
    }
}

/// Runs `call` with `grants` reservations granted on this thread and every later one refused. A
/// guard restores the previous count when `call` returns or unwinds.
pub(crate) fn granting<R>(grants: usize, call: impl FnOnce() -> R) -> R {
    struct Restored(Option<usize>);
    impl Drop for Restored {
        fn drop(&mut self) {
            GRANTS.with(|cell| cell.set(self.0));
        }
    }
    let _restored = Restored(GRANTS.with(|cell| cell.replace(Some(grants))));
    call()
}

/// Each sample-sized list of an arm's statistics whose reservation is refused ends the pooling in the
/// marked fault, which names no list, at each of the nine reservations in the order the pooling makes
/// them; with every reservation granted the same runs give the gate's statistics.
#[test]
fn a_refused_reservation_of_an_arms_statistics_is_the_marked_fault_at_each_list() {
    let other = Shape { source: 1, ..HIT };
    let mut values = samples(8, 100);
    values.extend(shaped(4, spread(9_000), other));
    let runs = [run(0, 0, Arm::B, values, false)];
    let members: Vec<&Run> = runs.iter().collect();
    let lists = [
        "an arm's residual samples",
        "an arm's residual hit latencies",
        "an arm's routed samples",
        "an arm's hit latencies",
        "an arm's lags",
        "an arm's waits",
        "a workload's records",
        "an arm's sizes",
        "a size's hit latencies",
    ];
    for (grants, what) in lists.iter().enumerate() {
        let refusal =
            granting(grants, || arm_stats(&members, &sizes())).expect_err("a refused reservation");
        assert_eq!(refusal.kind(), Kind::Fault, "{what}");
        assert!(refusal.is_unfit(), "{grants}, {what}: {refusal:?}");
    }
    let (stats, _) = self::stats(&runs, &sizes());
    let control =
        granting(usize::MAX, || arm_stats(&members, &sizes())).expect("every reservation granted");
    assert!(same(&Value::Object(control.0), &stats));
}

/// Two routed hits of record 0. The first hit writes the record's size and reserves for the list of
/// each record's bucket, for the buckets of the sizes and for its own latency, the seventh to ninth
/// reservations of the pooling. The second hit finds the record's bucket by its index and reserves
/// for its latency alone: refused, that tenth reservation is the marked fault, and
/// granted, it is the last the pooling makes.
#[test]
fn a_later_hit_of_a_record_reserves_for_its_own_latency() {
    let values = vec![
        sample(0, [0, 0, 300], 0, Stratum::Hit, 0),
        sample(10, [0, 0, 200], 0, Stratum::Hit, 0),
    ];
    let runs = [run(0, 0, Arm::B, values, false)];
    let members: Vec<&Run> = runs.iter().collect();
    let refusal = granting(9, || arm_stats(&members, &sizes())).expect_err("the tenth is refused");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(refusal.is_unfit(), "{refusal:?}");
    let (_, hits) = granting(10, || arm_stats(&members, &sizes())).expect("ten reservations");
    assert_eq!(hits, [200, 300]);
}

/// `pool` makes six reservation calls before it pools by size: the residual samples and their hit
/// latencies, the routed samples, the hit latencies, the lags and the waits. Six grants suffice for
/// four routed misses. The arm returns an empty `sizes` object even when another source contributes a
/// residual hit. The same arm with one routed hit asks a seventh, for the list of each record's
/// bucket, and returns the marked fault of that refused reservation.
#[test]
fn an_arm_of_routed_misses_reserves_no_list_of_the_records_buckets() {
    let miss = Shape {
        stratum: Stratum::Miss,
        ..HIT
    };
    let arm = |hit_of: Option<u64>| {
        let mut values = shaped(4, spread(100), miss);
        values.extend(hit_of.map(|source| sample(40, [0, 0, 300], 0, Stratum::Hit, source)));
        [run(0, 0, Arm::B, values, false)]
    };
    let pooled = |runs: &[Run]| {
        let members: Vec<&Run> = runs.iter().collect();
        granting(6, || arm_stats(&members, &sizes()))
    };
    let (stats, hits) = pooled(&arm(None)).expect("six reservations");
    let stats = Value::Object(stats);
    assert!(hits.is_empty());
    assert_eq!(*member(&stats, "sizes"), parsed("{}"));
    let name = "an_arm_of_routed_misses_reserves_no_list_of_the_records_buckets";
    assert!(same(&stats, recorded(name)), "{stats:?}");
    let (stats, hits) = pooled(&arm(Some(1))).expect("six reservations");
    let stats = Value::Object(stats);
    assert!(hits.is_empty());
    assert_eq!(*member(&stats, "sizes"), parsed("{}"));
    assert_eq!(number(member(member(&stats, "residual"), "hit")), 1);
    assert!(
        same(&stats, recorded(&format!("{name}/residual"))),
        "{stats:?}"
    );
    let refusal = pooled(&arm(Some(0))).expect_err("a seventh is refused");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(
        refusal.is_unfit(),
        "one routed hit makes the list of the records' buckets the seventh reservation: {refusal:?}"
    );
}

/// `asked` counts the bytes this thread requests from the test executable's allocator during a call.
/// One call ahead of the counted ones takes any first-use allocation of the process.
#[test]
fn an_arm_of_routed_misses_asks_the_allocator_for_no_byte_more_over_more_records() {
    let miss = Shape {
        stratum: Stratum::Miss,
        ..HIT
    };
    let records = vec![parsed("[1, 0]"); 4096];
    let bytes = |hit: bool| {
        let mut values = shaped(4, spread(100), miss);
        values.extend(hit.then(|| sample(40, [0, 0, 300], 0, Stratum::Hit, 0)));
        let runs = [run(0, 0, Arm::B, values, false)];
        let members: Vec<&Run> = runs.iter().collect();
        arm_stats(&members, &records).expect("the records cover every sample");
        [4, 4096].map(|count| {
            let (pooled, bytes) = asked(|| arm_stats(&members, &records[..count]));
            let (stats, _) = pooled.expect("the records cover every sample");
            (Value::Object(stats), bytes)
        })
    };
    let [(few, of_few), (many, of_many)] = bytes(false);
    assert!(same(&few, &many));
    assert_eq!(*member(&few, "sizes"), parsed("{}"));
    assert_eq!(of_few, of_many);
    let [(few, of_few), (many, of_many)] = bytes(true);
    assert!(same(&few, &many));
    assert_eq!(
        of_many - of_few,
        4092 * size_of::<Option<usize>>(),
        "one routed hit reserves a slot for each record"
    );
}

#[test]
fn a_first_hit_past_the_records_is_a_fault_before_the_records_buckets_are_reserved() {
    let forward = [run(0, 0, Arm::B, samples(4, 100), false)];
    let mut backwards = samples(4, 100);
    backwards.reverse();
    let backward = [run(0, 0, Arm::B, backwards, false)];
    for (runs, records, expected) in [
        (
            &forward,
            0,
            Some("a sample's record 0 lies past the workload's 0 records"),
        ),
        (
            &backward,
            2,
            Some("a sample's record 3 lies past the workload's 2 records"),
        ),
        (&forward, 2, None),
    ] {
        let members: Vec<&Run> = runs.iter().collect();
        let refusal = granting(6, || arm_stats(&members, &sizes()[..records]))
            .expect_err("a fault of the record or of the reservation");
        assert_eq!(refusal.kind(), Kind::Fault, "{records}");
        assert_eq!(refusal.is_unfit(), expected.is_none(), "{records}");
        assert_eq!(
            refusal.sentence().to_str(),
            Some(expected.unwrap_or("")),
            "{records}"
        );
    }
}

/// Records 0 and 2 share the size 100, and record 1's size 20 gets its bucket between their first
/// hits. Every hit of record 2 behind its first finds the bucket of size 100 while the bucket of
/// size 20 or 3 is the newest.
#[test]
fn later_hits_of_a_record_pool_under_its_size_behind_a_newer_size() {
    const PATTERN: [u64; 8] = [0, 1, 2, 2, 3, 1, 2, 0];
    let values: Vec<Sample> = (0..400_u64)
        .map(|i| {
            let latency = 100 + i * 37 % 211;
            let record = PATTERN[usize::try_from(i % 8).expect("below 8")];
            sample(10 * i, [0, 0, latency], record, Stratum::Hit, 0)
        })
        .collect();
    assert_eq!(
        values[..4].iter().map(Sample::record).collect::<Vec<_>>(),
        [0, 1, 2, 2]
    );
    let records = parsed("[[100, 0], [20, 0], [100, 0], [3, 0]]");
    let (stats, _) = stats(&[run(0, 0, Arm::B, values, false)], items(&records));
    let sizes = member(&stats, "sizes");
    for (size, hits, p90, p99) in [
        ("100", 250, 0.287, 0.308),
        ("20", 100, 0.29, 0.309),
        ("3", 50, 0.295, 0.31),
    ] {
        let found = member(sizes, size);
        assert_eq!(number(member(found, "hits")), hits, "{size}");
        assert_eq!(
            (figure(found, "p90"), figure(found, "p99")),
            (p90, p99),
            "{size}"
        );
    }
    let name = "later_hits_of_a_record_pool_under_its_size_behind_a_newer_size";
    assert!(same(&stats, recorded(name)), "{stats:?}");
}

/// The inner `granting` call uses `resume_unwind` to propagate `Unwound` and keep the expected unwind
/// silent.
#[test]
fn granting_restores_the_count_it_found_when_its_call_ends() {
    struct Unwound;
    let mut values: Vec<u64> = Vec::new();
    let mut reserve = || room(&mut values, 1).is_ok();
    granting(2, || {
        granting(0, || assert!(!reserve(), "the inner call grants none"));
        assert!(reserve(), "the outer call's first grant stands behind it");
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            granting(5, || {
                assert!(reserve(), "the unwinding call grants from its own count");
                std::panic::resume_unwind(Box::new(Unwound))
            })
        }));
        assert!(
            unwound.is_err_and(|payload| payload.is::<Unwound>()),
            "the call unwound with its own payload"
        );
        assert!(reserve(), "the outer call's second grant stands again");
        assert!(!reserve(), "and the outer count is spent");
    });
    assert_eq!(GRANTS.get(), None);
    assert!(reserve(), "behind the outer call the allocator decides");
}
