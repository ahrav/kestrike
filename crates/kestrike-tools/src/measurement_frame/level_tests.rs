use super::{level, wilson};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::RecordKind;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::vocabulary::FAMILY;
use crate::normal::inv_cdf;
use crate::normal::tests::{bits, recorded};
use crate::text::Text;

fn double(value: &Value) -> f64 {
    f64::from_bits(bits(value))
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

fn nulls(count: usize) -> Value {
    Value::Array(vec![Value::Null; count])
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
    let (records, _) = committed();
    let statistics_record = records.get(RecordKind::Statistics).document();
    let policy_record = records.get(RecordKind::Policy).document();
    let (m, tail, z) = level(statistics_record, policy_record).expect("the committed level");
    let alpha = match members(statistics_record)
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
    let mut inputs = Vec::new();
    for row in rows {
        let [names_held, alpha, m, tail, z] = items(row) else {
            panic!("a row of five values, not {row:?}");
        };
        let held = usize::try_from(count(names_held)).expect("a count of names");
        let expected = (count(m) as usize, double(tail), double(z));
        for family in [names(held), nulls(held)] {
            let found = level(&statistics(Value::Float(double(alpha))), &policy(family))
                .expect("a recorded level");
            assert_eq!(
                (found.0, found.1.to_bits(), found.2.to_bits()),
                (expected.0, expected.1.to_bits(), expected.2.to_bits()),
                "{row:?}"
            );
        }
        inputs.push((held, bits(alpha)));
    }
    for input in [
        (11, 0.05_f64.to_bits()),
        (11, 1e-16_f64.to_bits()),
        (11, 1.0_f64.to_bits() - 1),
        (1, 1.0_f64.to_bits()),
        (1, 1.5_f64.to_bits()),
        (11, 12),
    ] {
        assert!(
            inputs.contains(&input),
            "the level of {input:x?} is recorded"
        );
    }
    assert!(inputs.iter().any(|&(held, alpha)| {
        let (alpha, held) = (f64::from_bits(alpha), (2 * held) as f64);
        (alpha / held).to_bits() != (alpha * (1.0 / held)).to_bits()
    }));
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
            Value::Array(vec![]),
            taken.1.clone(),
            "the statistics is no object: list",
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
            statistics(Value::Float(f64::from_bits(11))),
            taken.1.clone(),
            "the per-tail level 0.0 of the statistics familywise_alpha value 5.4e-323 over 11 \
             family members has no normal quantile",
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
    let exact = |k: f64, n: f64| k * (n - k) / n;
    let bounds = |&(k, n, z): &(u64, u64, f64)| unclamped(k, n, z, exact);
    assert!(held(&|row| row.2.is_finite() && bounds(row).0 < 0.0));
    assert!(held(&|row| row.2.is_finite() && bounds(row).0 > 1.0));
    assert!(held(&|row| row.2.is_finite() && bounds(row).1 < 0.0));
    assert!(held(&|row| row.2.is_finite() && bounds(row).1 > 1.0));
    let forms: [fn(f64, f64) -> f64; 5] = [
        |k, n| k * ((n - k) / n),
        |k, n| (k / n) * (n - k),
        |k, n| n * (k / n) * (1.0 - k / n),
        |k, n| k - k * k / n,
        |k, n| k * (1.0 - k / n),
    ];
    for (index, form) in forms.into_iter().enumerate() {
        assert!(
            held(&|&(k, n, z)| {
                let (low, high) = unclamped(k, n, z, form);
                let recorded = wilson(k, n, z).expect("a recorded interval");
                (low.max(0.0).to_bits(), high.min(1.0).to_bits())
                    != (recorded.0.to_bits(), recorded.1.to_bits())
            }),
            "no recorded row tells radicand form {index} from the exact product"
        );
    }
    assert!(held(&|&(_, n, _)| n == 1 << 25));
}

fn unclamped(k: u64, n: u64, z: f64, first: fn(f64, f64) -> f64) -> (f64, f64) {
    let (k, n) = (k as f64, n as f64);
    let center = (k + z * z / 2.0) / (n + z * z);
    let half = z * (first(k, n) + z * z / 4.0).sqrt() / (n + z * z);
    (center - half, center + half)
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
        (
            (1, 1 << 53, Z95),
            (1, (1 << 53) + 1, Z95),
            "the Wilson interval of 1 in 9007199254740993 requests has a product k (n - k) of 2^53 \
             or more",
        ),
        (
            (1 << 60, 1 << 60, Z95),
            (1 << 60, (1 << 60) + 1, Z95),
            "the Wilson interval of 1152921504606846976 in 1152921504606846977 requests has a \
             product k (n - k) of 2^53 or more",
        ),
        (
            (1 << 32, 1 << 32, Z95),
            (1 << 32, 1 << 33, Z95),
            "the Wilson interval of 4294967296 in 8589934592 requests has a product k (n - k) of \
             2^53 or more",
        ),
    ];
    for ((k, n, z), (fault_k, fault_n, fault_z), sentence) in pairs {
        assert!(wilson(k, n, z).is_ok(), "{k} in {n} at {z}");
        assert_eq!(fault(wilson(fault_k, fault_n, fault_z)), sentence);
    }
}
