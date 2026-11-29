use super::*;
use crate::json::{Integer, Value};
use crate::measurement_frame::test_support::{items, members, recorded};
use crate::measurement_frame::vocabulary;

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

const P999: (u64, u64) = (999, 1000);

#[test]
fn new_case_999_1000_9999_and_10000_requests_at_p999_are_beyond_the_sample_edge_edge_and_quantile()
{
    let kinds: Vec<&str> = [999, 1000, 9999, 10_000]
        .into_iter()
        .map(|requests| floor_kind(requests, P999))
        .collect();
    assert_eq!(kinds, ["beyond the sample", "edge", "edge", "quantile"]);
}

#[test]
fn each_recorded_count_and_quantile_gives_the_recorded_kind() {
    let rows = items(recorded("floor_kind"));
    let mut kinds = Vec::new();
    for row in rows {
        let [requests, pair, Value::String(kind)] = items(row) else {
            panic!("a row of a count, a pair and a kind, not {row:?}");
        };
        let quantile = match items(pair) {
            [numerator, denominator] => (count(numerator), count(denominator)),
            other => panic!("a numerator and a denominator, not {other:?}"),
        };
        let kind = kind.to_str().expect("a kind of ASCII");
        assert_eq!(
            floor_kind(count(requests), quantile),
            kind,
            "{requests:?} at {quantile:?}"
        );
        kinds.push(kind);
    }
    for kind in ["quantile", "edge", "beyond the sample"] {
        assert!(kinds.contains(&kind), "a recorded row gives {kind}");
    }
}

#[test]
fn the_floors_of_floor_kind_are_the_recorded_members_of_floors() {
    let floors = [vocabulary::QUANTILE_FLOOR, vocabulary::EDGE_FLOOR];
    let recorded = members(
        members(recorded("constants"))
            .get("FLOORS")
            .expect("FLOORS is recorded"),
    );
    let held: Vec<(&str, &Value)> = recorded
        .iter()
        .map(|(key, value)| (key.to_str().expect("a key of ASCII"), value))
        .collect();
    let expected: Vec<(&str, Value)> = floors
        .iter()
        .map(|&(kind, floor)| (kind, Value::Integer(Integer::from(floor))))
        .collect();
    assert_eq!(held.len(), expected.len());
    for ((kind, value), (expected_kind, expected_value)) in held.into_iter().zip(&expected) {
        assert_eq!((kind, value), (*expected_kind, expected_value));
    }
    for (kind, floor) in floors {
        assert_eq!(floor_kind(floor, (0, 1)), kind);
        assert_ne!(floor_kind(floor - 1, (0, 1)), kind);
    }
    assert_eq!(floor_kind(0, (0, 1)), vocabulary::BEYOND);
}

#[test]
fn new_case_a_denominator_of_0_holds_no_quantile_and_gives_beyond_the_sample() {
    for (requests, quantile) in [(10_000, (0, 0)), (u64::MAX, (0, 0)), (10_000, (5, 0))] {
        assert_eq!(floor_kind(requests, quantile), "beyond the sample");
    }
}
