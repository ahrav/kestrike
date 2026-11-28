//! The controls of the six rules over a window: for each rule, plants on the held fixture under which the
//! rule reads `disproven`, each leaving the other five rules of the window held. A plant is a list of the
//! fixture editor's edits; a flood of origin requests is the whole of `origin.jsonl` written once, the held
//! rows and the flood's in time order.

use std::sync::LazyLock;

use super::exact::exact;
use super::test_support::{Edit, tree, value};
use crate::json::{Object, Value, line};
use crate::python::repr_float;
use crate::text::Text;

/// `Control` is one plant of the rule `rule`, named `name`, and the GD-2 guardrail text its condition
/// meets, or `None` for a condition that meets no guardrail.
pub(crate) struct Control {
    pub(crate) rule: &'static str,
    pub(crate) name: &'static str,
    pub(crate) edits: Vec<Edit>,
    pub(crate) guardrail: Option<&'static str>,
}

/// The held rows of `origin.jsonl` and `count` requests four a second from `start`, keyed
/// `img/flood-<i>`, ordered by time with a held row ahead of a flood row of the same time.
fn flood(start: u32, count: u32) -> String {
    let path = tree().join("scripts/gameday-fixtures/held/origin.jsonl");
    let text = std::fs::read_to_string(path).expect("the held origin rows read");
    let mut rows: Vec<Value> = text.lines().map(value).collect();
    for i in 0..count {
        let mut row = Object::new();
        let at = f64::from(start) + f64::from(i) / 4.0;
        row.insert("time", value(&repr_float(at)));
        row.insert("key", Value::String(Text::from(format!("img/flood-{i}"))));
        rows.push(Value::Object(row));
    }
    let time = |row: &Value| match row {
        Value::Object(row) => exact(row.get("time").expect("a row's time")),
        _ => None,
    };
    rows.sort_by_key(|row| time(row).expect("a row's time is a number"));
    let rows: Vec<String> = rows.iter().map(line).collect();
    format!("[{}]", rows.join(", "))
}

/// A hundred requests from 190, inside the interval from 190 to 220.
pub(crate) static FLOOD: LazyLock<String> = LazyLock::new(|| flood(190, 100));
/// Two hundred requests from the run window's start, across its first two intervals.
pub(crate) static FLOOD_FIRST: LazyLock<String> = LazyLock::new(|| flood(100, 200));
/// A hundred requests from 370, inside the run window's last interval.
pub(crate) static FLOOD_LAST: LazyLock<String> = LazyLock::new(|| flood(370, 100));

/// The first hit of `img/k3` at 142 turns into a miss.
pub(crate) const K3_MISSED: [Edit; 2] = [
    Edit::Set("witness.jsonl", "3:outcome", r#""miss""#),
    Edit::Set("witness.jsonl", "3:sha256", "null"),
];
/// `img/k3` is requested at 142 and 200 and never hit.
pub(crate) const K3_UNHIT: [Edit; 3] = [
    K3_MISSED[0],
    K3_MISSED[1],
    Edit::Insert(
        "witness.jsonl",
        "",
        4,
        r#"{"key": "img/k3", "host": "h2", "time": 200, "outcome": "error", "sha256": null}"#,
    ),
];
/// The two rows of `img/k1`, its hits at 140 and 300, leave `witness.jsonl`.
pub(crate) const K1_GONE: [Edit; 2] = [
    Edit::Remove("witness.jsonl", "4"),
    Edit::Remove("witness.jsonl", "1"),
];

const DRAIN: Option<&str> =
    Some("a shard without a standby or a named blocker past the re-enrollment drain");
const ORIGIN: Option<&str> =
    Some("the zone's origin request rate above its baseline past the origin-load budget");
const RECEIPT: Option<&str> = Some("any replacement receipt written by the reconciler principal");

fn control(
    rule: &'static str,
    name: &'static str,
    edits: &[Edit],
    guardrail: Option<&'static str>,
) -> Control {
    Control {
        rule,
        name,
        edits: edits.to_vec(),
        guardrail,
    }
}

/// The sixteen controls, by rule in the judge's order of the rules, each rule's in its own order.
pub(crate) fn controls() -> Vec<Control> {
    let k3_hit_at = |time: &'static str| -> Edit { Edit::Insert("witness.jsonl", "", 5, time) };
    vec![
        control(
            "no-volume-created",
            "reconciler call",
            &[Edit::Insert(
                "provider.jsonl",
                "",
                3,
                r#"{"event": "CreateVolume", "principal": "reconciler", "time": 200}"#,
            )],
            Some("any CreateVolume by the reconciler principal"),
        ),
        control(
            "no-volume-created",
            "volume listed",
            &[Edit::Insert(
                "provider.jsonl",
                "",
                3,
                r#"{"event": "volume", "volume": "vol-x", "time": 200}"#,
            )],
            None,
        ),
        control(
            "standby-again",
            "no standby",
            &[Edit::Set("records/s1.jsonl", "2:standby", "null")],
            DRAIN,
        ),
        control(
            "standby-again",
            "owner as standby",
            &[Edit::Set("records/s1.jsonl", "2:standby", r#""h2""#)],
            DRAIN,
        ),
        control(
            "standby-again",
            "target as standby",
            &[Edit::Set("records/s4.jsonl", "1:standby", r#""h1""#)],
            DRAIN,
        ),
        control(
            "origin-load",
            "flood",
            &[Edit::Set("origin.jsonl", "", FLOOD.as_str())],
            ORIGIN,
        ),
        control(
            "origin-load",
            "first interval",
            &[Edit::Set("origin.jsonl", "", FLOOD_FIRST.as_str())],
            ORIGIN,
        ),
        control(
            "origin-load",
            "last interval",
            &[Edit::Set("origin.jsonl", "", FLOOD_LAST.as_str())],
            ORIGIN,
        ),
        control(
            "witness-first-hit",
            "host",
            &[
                Edit::Set("witness.jsonl", "3:host", r#""h3""#),
                k3_hit_at(
                    r#"{"key": "img/k3", "host": "h2", "time": 350, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#,
                ),
            ],
            None,
        ),
        control(
            "witness-first-hit",
            "bytes",
            &[Edit::Set(
                "witness.jsonl",
                "3:sha256",
                r#""d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa""#,
            )],
            None,
        ),
        control("witness-first-hit", "never hit", &K3_UNHIT, None),
        control(
            "witness-first-hit",
            "hit after the window",
            &[
                K3_MISSED[0],
                K3_MISSED[1],
                k3_hit_at(
                    r#"{"key": "img/k3", "host": "h2", "time": 410, "outcome": "hit", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}"#,
                ),
            ],
            None,
        ),
        control(
            "witness-first-hit",
            "hit before the takeover",
            &[
                K1_GONE[0],
                K1_GONE[1],
                Edit::Insert(
                    "witness.jsonl",
                    "",
                    0,
                    r#"{"key": "img/k1", "host": "h2", "time": 113, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#,
                ),
            ],
            None,
        ),
        control(
            "no-origin-before-hit",
            "origin request",
            &[Edit::Insert(
                "origin.jsonl",
                "",
                12,
                r#"{"time": 120, "key": "img/k2"}"#,
            )],
            None,
        ),
        control(
            "no-replacement-receipt",
            "receipt",
            &[Edit::Insert(
                "records/receipts.jsonl",
                "",
                2,
                r#"{"time": 200, "shard": "s2", "principal": "reconciler"}"#,
            )],
            RECEIPT,
        ),
        control(
            "no-replacement-receipt",
            "last interval",
            &[Edit::Insert(
                "records/receipts.jsonl",
                "",
                2,
                r#"{"time": 380, "shard": "s2", "principal": "reconciler"}"#,
            )],
            RECEIPT,
        ),
    ]
}
