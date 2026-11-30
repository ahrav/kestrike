use std::sync::LazyLock;

use super::inv_cdf;
use crate::json::{self, Value};

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("normal_recorded.json")).expect("the recorded document is JSON")
});

pub(crate) fn recorded(name: &str) -> &'static [Value] {
    let Value::Object(document) = &*RECORDED else {
        panic!("the recorded document is an object");
    };
    match document.get(name) {
        Some(Value::Array(rows)) => rows,
        other => panic!("the recorded document holds the rows {name}, not {other:?}"),
    }
}

pub(crate) fn bits(value: &Value) -> u64 {
    let Value::String(text) = value else {
        panic!("the bits of a double as a text, not {value:?}");
    };
    let digits = text.to_str().expect("hexadecimal digits");
    assert!(
        digits.len() == 16
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "16 lower-case hexadecimal digits in {digits}"
    );
    u64::from_str_radix(digits, 16).expect("hexadecimal digits")
}

fn points() -> Vec<(u64, u64)> {
    recorded("inv_cdf")
        .iter()
        .map(|row| match row {
            Value::Array(pair) if pair.len() == 2 => (bits(&pair[0]), bits(&pair[1])),
            other => panic!("a point and its inverse, not {other:?}"),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    Central,
    Near,
    Far,
}

fn branch(p: f64) -> (Branch, bool) {
    let q = p - 0.5;
    let branch = if q.abs() <= 0.425 {
        Branch::Central
    } else {
        let r = if q <= 0.0 { p } else { 1.0 - p };
        if (-r.ln()).sqrt() <= 5.0 {
            Branch::Near
        } else {
            Branch::Far
        }
    };
    (branch, q < 0.0)
}

#[test]
fn each_recorded_point_gives_the_recorded_bits() {
    let points = points();
    let differing: Vec<String> = points
        .iter()
        .filter(|&&(p, x)| inv_cdf(f64::from_bits(p)).map(f64::to_bits) != Some(x))
        .map(|&(p, x)| {
            let found = inv_cdf(f64::from_bits(p)).map(f64::to_bits);
            format!("{p:016x}: {found:x?}, recorded {x:016x}")
        })
        .collect();
    assert!(points.len() > 1500, "{} recorded points", points.len());
    assert!(
        differing.is_empty(),
        "{} points differ: {differing:#?}",
        differing.len()
    );
}

#[test]
fn the_recorded_points_reach_each_branch_on_both_sides_and_the_named_points() {
    let points = points();
    let held = |p: f64| points.iter().any(|&(point, _)| point == p.to_bits());
    for (branch_of, below) in [Branch::Central, Branch::Near, Branch::Far]
        .into_iter()
        .flat_map(|branch_of| [(branch_of, true), (branch_of, false)])
    {
        let count = points
            .iter()
            .filter(|&&(p, _)| branch(f64::from_bits(p)) == (branch_of, below))
            .count();
        assert!(
            count >= 30,
            "{count} points of {branch_of:?}, below 0.5: {below}"
        );
    }
    let named = [
        0.5,
        f64::from_bits(1),
        f64::from_bits(1.0_f64.to_bits() - 1),
        0.05 / 22.0,
        1e-16 / 22.0,
        f64::from_bits(0x3dae_8a37_a45f_c32e),
    ];
    for p in named {
        assert!(held(p), "{p:e} is recorded");
    }
    for center in [0.075_f64, 0.925] {
        for step in 1..=16 {
            for side in [center.to_bits() - step, center.to_bits() + step] {
                assert!(
                    held(f64::from_bits(side)),
                    "{side:016x} beside {center} is recorded"
                );
            }
        }
    }
}

#[test]
fn the_recorded_points_hold_sixteen_doubles_on_each_side_of_each_change_of_branch() {
    let mut held: Vec<u64> = points().into_iter().map(|(p, _)| p).collect();
    held.sort_unstable();
    let changes: Vec<u64> = held
        .windows(2)
        .filter(|pair| {
            pair[1] == pair[0] + 1
                && branch(f64::from_bits(pair[0])).0 != branch(f64::from_bits(pair[1])).0
        })
        .map(|pair| {
            let tail = |p: u64| match branch(f64::from_bits(p)).0 {
                Branch::Central => 0,
                Branch::Near => 1,
                Branch::Far => 2,
            };
            if tail(pair[0]) > tail(pair[1]) {
                pair[0]
            } else {
                pair[1]
            }
        })
        .collect();
    assert_eq!(changes.len(), 4, "the changes of branch at {changes:016x?}");
    for change in changes {
        for side in change - 16..=change + 16 {
            assert!(
                held.binary_search(&side).is_ok(),
                "{side:016x} beside {change:016x}"
            );
        }
    }
}

#[test]
fn no_value_stands_at_or_outside_zero_and_one_or_for_a_nan() {
    for p in [
        0.0,
        -0.0,
        1.0,
        -0.5,
        2.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert_eq!(inv_cdf(p), None, "{p}");
    }
    for p in [f64::from_bits(1), f64::from_bits(1.0_f64.to_bits() - 1)] {
        assert!(inv_cdf(p).is_some_and(f64::is_finite), "{p:e} has a value");
    }
}

#[test]
fn the_center_gives_a_positive_zero() {
    assert_eq!(inv_cdf(0.5).map(f64::to_bits), Some(0));
}

#[test]
#[should_panic(expected = "16 lower-case hexadecimal digits")]
fn a_cell_with_a_plus_sign_is_malformed() {
    bits(&Value::String("+fe0000000000000".into()));
}

#[test]
#[should_panic(expected = "16 lower-case hexadecimal digits")]
fn a_cell_with_upper_case_digits_is_malformed() {
    bits(&Value::String("3FE0000000000000".into()));
}
