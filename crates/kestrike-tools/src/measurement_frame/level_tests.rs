use std::sync::LazyLock;

use super::{level, wilson};
use crate::hit_gate::test_support::top;
use crate::hit_gate::{Form, Kind, Refusal, parse, read_file};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::vocabulary::{FAMILY, RECORDS_PATH};
use crate::normal::inv_cdf;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("../normal_recorded.json"))
        .expect("the recorded document is JSON")
});

fn recorded(name: &str) -> &'static [Value] {
    items(
        members(&RECORDED)
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document holds {name}")),
    )
}

fn double(value: &Value) -> f64 {
    let Value::String(text) = value else {
        panic!("the bits of a double as a text, not {value:?}");
    };
    let digits = text.to_str().expect("hexadecimal digits");
    assert_eq!(digits.len(), 16, "16 hexadecimal digits in {digits}");
    f64::from_bits(u64::from_str_radix(digits, 16).expect("hexadecimal digits"))
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn names(count: usize) -> Value {
    Value::Array(
        FAMILY[..count]
            .iter()
            .map(|name| Value::String(Text::from(*name)))
            .collect(),
    )
}

fn statistics(value: Value) -> Value {
    object([(
        "familywise_alpha",
        object([
            ("value", value),
            ("status", Value::String(Text::from("provisional"))),
        ]),
    )])
}

fn policy(family: Value) -> Value {
    object([("family", family)])
}

fn read(name: &str) -> Value {
    let what = Text::from(name);
    let path = top().join(RECORDS_PATH).join(format!("{name}.json"));
    let data = read_file(&path, Form::Path, &what, None).expect("the committed record reads");
    parse(&data, &what).expect("the committed record is JSON")
}

fn fault(result: Result<impl std::fmt::Debug, Refusal>) -> String {
    match result {
        Err(refusal) if refusal.kind() == Kind::Fault => refusal.sentence().to_string(),
        other => panic!("a fault, not {other:?}"),
    }
}

const Z95: f64 = 1.959963984540054;

#[test]
fn the_wilson_interval_and_bonferroni_level_are_the_declared_formulas() {
    let (low, high) = wilson(4, 4000, Z95).expect("an interval");
    assert!((low - 0.000389).abs() < 5e-7, "{low}");
    assert!((high - 0.002569).abs() < 5e-7, "{high}");
    assert_eq!(wilson(0, 100, 2.0).expect("an interval").0, 0.0);
    let (statistics_record, policy_record) = (read("statistics"), read("policy"));
    let (m, tail, z) = level(&statistics_record, &policy_record).expect("the committed level");
    let alpha = match members(&statistics_record)
        .get("familywise_alpha")
        .map(|alpha| members(alpha).get("value"))
    {
        Some(Some(Value::Float(alpha))) => *alpha,
        other => panic!("the committed alpha is a float, not {other:?}"),
    };
    assert_eq!(m, FAMILY.len());
    assert_eq!(tail.to_bits(), (alpha / (2 * m) as f64).to_bits());
    let quantile = inv_cdf(tail).expect("the committed tail has a quantile");
    assert_eq!(z.to_bits(), (-quantile).to_bits());
    let (_, _, z) = level(&statistics(Value::Float(0.05)), &policy(names(11))).expect("a level");
    assert!((z - 2.8376).abs() < 5e-5, "{z}");
}

#[test]
fn each_recorded_level_gives_the_recorded_bits() {
    let rows = recorded("level");
    assert_eq!(rows.len(), 4);
    for row in rows {
        let [names_held, alpha, m, tail, z] = items(row) else {
            panic!("a row of five values, not {row:?}");
        };
        let held = usize::try_from(count(names_held)).expect("a count of names");
        let found = level(
            &statistics(Value::Float(double(alpha))),
            &policy(names(held)),
        )
        .expect("a recorded level");
        let expected = (count(m) as usize, double(tail), double(z));
        assert_eq!(
            (found.0, found.1.to_bits(), found.2.to_bits()),
            (expected.0, expected.1.to_bits(), expected.2.to_bits()),
            "{row:?}"
        );
    }
    let (_, tail, z) = level(&statistics(Value::Float(1.0)), &policy(names(1))).expect("a level");
    assert_eq!((tail, z.to_bits()), (0.5, (-0.0_f64).to_bits()));
}

#[test]
fn each_level_fault_stands_beside_the_taken_level_that_differs_in_one_member() {
    let taken = (statistics(Value::Float(0.05)), policy(names(11)));
    assert!(level(&taken.0, &taken.1).is_ok());
    let text = |text: &str| Value::String(Text::from(text));
    let alpha =
        |members: Vec<(&'static str, Value)>| object([("familywise_alpha", object(members))]);
    let cases = [
        (taken.0.clone(), object([]), "the policy lacks family"),
        (
            taken.0.clone(),
            policy(names(0)),
            "the policy family is an empty list",
        ),
        (
            taken.0.clone(),
            policy(text("first_safe_hit")),
            "the policy family is no list: str",
        ),
        (
            taken.0.clone(),
            policy(object([])),
            "the policy family is no list: dict",
        ),
        (
            taken.0.clone(),
            Value::Array(vec![]),
            "the policy is no object: list",
        ),
        (
            object([]),
            taken.1.clone(),
            "the statistics lacks familywise_alpha",
        ),
        (
            object([("familywise_alpha", Value::Float(0.05))]),
            taken.1.clone(),
            "the statistics familywise_alpha is no object: 0.05",
        ),
        (
            alpha(vec![]),
            taken.1.clone(),
            "the statistics familywise_alpha lacks value",
        ),
        (
            statistics(text("0.05")),
            taken.1.clone(),
            "the statistics familywise_alpha value is no float: str",
        ),
        (
            statistics(Value::Bool(true)),
            taken.1.clone(),
            "the statistics familywise_alpha value is no float: True",
        ),
        (
            statistics(Value::Bool(false)),
            taken.1.clone(),
            "the statistics familywise_alpha value is no float: False",
        ),
        (
            statistics(Value::Integer(Integer::from(1_u64))),
            taken.1.clone(),
            "the statistics familywise_alpha value is no float: 1",
        ),
        (
            statistics(Value::Null),
            taken.1.clone(),
            "the statistics familywise_alpha value is no float: None",
        ),
        (
            statistics(Value::Float(0.0)),
            taken.1.clone(),
            "the per-tail level 0.0 of the statistics familywise_alpha value 0.0 over 11 family \
             members has no normal quantile",
        ),
        (
            statistics(Value::Float(f64::NAN)),
            taken.1.clone(),
            "the per-tail level nan of the statistics familywise_alpha value nan over 11 family \
             members has no normal quantile",
        ),
        (
            statistics(Value::Float(22.0)),
            taken.1.clone(),
            "the per-tail level 1.0 of the statistics familywise_alpha value 22.0 over 11 family \
             members has no normal quantile",
        ),
    ];
    for (statistics_record, policy_record, sentence) in cases {
        assert_eq!(fault(level(&statistics_record, &policy_record)), sentence);
    }
}

#[test]
fn each_recorded_wilson_interval_gives_the_recorded_bits() {
    let rows = recorded("wilson");
    let mut inputs = Vec::new();
    for row in rows {
        let [k, n, z, low, high] = items(row) else {
            panic!("a row of five values, not {row:?}");
        };
        let (k, n, z) = (count(k), count(n), double(z));
        let (found_low, found_high) = wilson(k, n, z).expect("a recorded interval");
        assert_eq!(
            (found_low.to_bits(), found_high.to_bits()),
            (double(low).to_bits(), double(high).to_bits()),
            "{row:?}"
        );
        inputs.push((k, n, z));
    }
    let held = |test: &dyn Fn(&(u64, u64, f64)) -> bool| inputs.iter().any(test);
    assert!(held(&|&(k, _, _)| k == 0));
    assert!(held(&|&(k, n, _)| k == n && k > 0));
    assert!(held(&|&(_, n, _)| n == 1));
    assert!(held(&|&(_, _, z)| z == 0.0));
    assert!(held(&|&(_, _, z)| z.is_nan()));
    assert!(held(&|&(_, _, z)| z.is_infinite()));
    assert!(held(&|&(_, n, _)| n == 1 << 25));
}

#[test]
fn each_wilson_fault_stands_beside_the_taken_interval_that_differs_in_one_argument() {
    let pairs = [
        (
            (0, 1, 2.0),
            (0, 0, 2.0),
            "the Wilson interval of 0 in 0 requests has no value",
        ),
        (
            (4, 4, 2.0),
            (5, 4, 2.0),
            "the Wilson interval of 5 in 4 requests counts more exceedances than requests",
        ),
        (
            (4, 4, 10.0),
            (5, 4, 10.0),
            "the Wilson interval of 5 in 4 requests counts more exceedances than requests",
        ),
        (
            (1 << 26, (1 << 26) + (1 << 27) - 1, Z95),
            (1 << 26, (1 << 26) + (1 << 27), Z95),
            "the Wilson interval of 67108864 in 201326592 requests has a product k (n - k) of 2^53 \
             or more",
        ),
    ];
    for ((k, n, z), (fault_k, fault_n, fault_z), sentence) in pairs {
        assert!(wilson(k, n, z).is_ok(), "{k} in {n} at {z}");
        assert_eq!(fault(wilson(fault_k, fault_n, fault_z)), sentence);
    }
}
