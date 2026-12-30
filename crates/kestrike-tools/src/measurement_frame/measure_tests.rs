use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::LazyLock;

use super::measure;
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::measure_support::{
    Comparison, HORIZON, evidence, noise, regressing, scored,
};
use crate::measurement_frame::numbers_support::{Comparison as Arm, comparison, meets, word};
use crate::measurement_frame::power_support::count;
use crate::measurement_frame::records::RecordKind;
use crate::measurement_frame::test_support::{Opens, items, members};
use crate::measurement_frame::{Derived, block_contrast};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::{Text, text};

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_measure.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const DIR: &str = "<dir>";

fn arm() -> Arm {
    comparison(RECORDED.get("recorded").expect("the recording is named"))
}

fn rows() -> &'static [Value] {
    items(
        RECORDED
            .get("rows")
            .expect("the recorded document holds rows"),
    )
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| row.get("name") == Some(&Value::String(Text::from(name))))
        .unwrap_or_else(|| panic!("the recorded document holds the row {name}"))
}

fn shown(place: &Scratch) -> Text {
    let shown = Text::from_os(place.0.as_os_str());
    assert_eq!(
        shown.repr(),
        format!("'{shown}'"),
        "the recorded reasons quote <dir> plainly, so TMPDIR names no quote, backslash or non-UTF-8 byte"
    );
    shown
}

/// `replaced` substitutes `to` for `from` in every object key and string value within `value`.
fn replaced(value: &Value, from: &Text, to: &Text) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(from, to)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| replaced(item, from, to)).collect())
        }
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, member) in object.iter() {
                out.insert(key.replace(from, to), replaced(member, from, to));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// When `expected` holds no [`UNREADABLE`], `matches` returns `got == expected`. Otherwise `got` must
/// equal `expected` through the first [`UNREADABLE`] and hold a nonempty suffix behind it. [`shown`]
/// admits a scratch path that holds no quote, so the first [`UNREADABLE`] closes the quoted path.
fn matches(expected: &Text, got: &Text) -> bool {
    let (expected, got) = (expected.to_string(), got.to_string());
    match expected.find(UNREADABLE) {
        None => got == expected,
        Some(at) => {
            let head = &expected[..at + UNREADABLE.len()];
            got.len() > head.len() && got.starts_with(head)
        }
    }
}

const UNREADABLE: &str = "' is unreadable: ";

type Function = Box<dyn Fn(&str, char, usize, usize) -> Value>;

fn censored(value: f64) -> Value {
    let mut object = Object::new();
    object.insert("censored", Value::Float(value));
    Value::Object(object)
}

fn valued(name: &str) -> Function {
    match name {
        "noise" => Box::new(|set, arm, i, slot| Value::Float(noise(set, arm, i, slot))),
        "regressing" => Box::new(|set, arm, i, slot| Value::Float(regressing(set, arm, i, slot))),
        "timeouts" => Box::new(|set, arm, i, slot| {
            let value = regressing(set, arm, i, slot);
            if set == "held-out" && arm == 'B' && i < 6 {
                censored(value)
            } else {
                Value::Float(value)
            }
        }),
        "slow baseline" => Box::new(|set, arm, i, slot| {
            let value = noise(set, arm, i, slot);
            if set == "held-out" && arm == 'A' {
                censored(value)
            } else {
                Value::Float(value)
            }
        }),
        "censored pilot" => Box::new(|set, arm, i, slot| {
            let value = noise(set, arm, i, slot);
            if set == "pilot" && arm == 'A' && slot == 0 {
                censored(value * 60.0)
            } else {
                Value::Float(value)
            }
        }),
        other => panic!("a value function of the recorder, not {other}"),
    }
}

fn at(items: &[Value], key: &Value) -> usize {
    let Value::Integer(key) = key else {
        panic!("a list index is an integer, not {key:?}");
    };
    let key: i64 = key.to_string().parse().expect("an index of 64 bits");
    let length = i64::try_from(items.len()).expect("a list of fewer than 2^63 items");
    let at =
        usize::try_from(if key < 0 { key + length } else { key }).expect("an index in the list");
    assert!(
        at < items.len(),
        "the index {key} stands in a list of {length}"
    );
    at
}

fn within(value: &mut Value, key: &Value, act: &mut dyn FnMut(&mut Value)) {
    match (value, key) {
        (Value::Array(items), key) => {
            let at = at(items, key);
            act(&mut items[at]);
        }
        (Value::Object(object), Value::String(name)) => {
            let mut member = object
                .get_text(name)
                .unwrap_or_else(|| panic!("the edited object holds {name:?}"))
                .clone();
            act(&mut member);
            object.insert(name.clone(), member);
        }
        (value, key) => panic!("no step {key:?} into {value:?}"),
    }
}

fn apply(value: &mut Value, path: &[Value], act: &mut dyn FnMut(&mut Value, &Value)) {
    let (head, rest) = path.split_first().expect("a path of one step at least");
    let keys = match (&*value, head) {
        (Value::Array(items), Value::String(step)) if *step == "*" => (0..items.len())
            .map(|at| Value::Integer(json::Integer::from(at)))
            .collect(),
        _ => vec![head.clone()],
    };
    for key in keys {
        if rest.is_empty() {
            act(value, &key);
        } else {
            within(value, &key, &mut |child| apply(child, rest, act));
        }
    }
}

fn edit(value: &mut Value, op: &str, path: &[Value], argument: Option<&Value>) {
    apply(value, path, &mut |parent, key| match op {
        "set" => match (parent, key) {
            (Value::Object(object), Value::String(name)) => {
                object.insert(name.clone(), argument.expect("a value to set").clone());
            }
            (parent, key) => within(parent, key, &mut |slot| {
                *slot = argument.expect("a value to set").clone();
            }),
        },
        "drop" => match (parent, key) {
            (Value::Object(object), Value::String(name)) => {
                assert!(
                    object.get_text(name).is_some(),
                    "the object holds {name:?} to drop"
                );
                let mut kept = Object::new();
                for (key, member) in object.iter().filter(|(key, _)| key != name) {
                    kept.insert(key.clone(), member.clone());
                }
                *object = kept;
            }
            (Value::Array(items), key) => {
                let at = at(items, key);
                items.remove(at);
            }
            (parent, key) => panic!("no step {key:?} to drop from {parent:?}"),
        },
        "map" => within(parent, key, &mut |slot| {
            let table = members(argument.expect("a table to map by"));
            *slot = table
                .get_text(string(slot))
                .unwrap_or_else(|| panic!("the table maps {slot:?}"))
                .clone();
        }),
        other => panic!("an edit of the recorder, not {other}"),
    });
}

/// `campaign` builds the campaign from `recipe` and writes its evidence files under `place`, which the
/// recipe's edits name as `<dir>`.
fn campaign(recipe: &Object, frame: &Value, place: &Scratch) -> Value {
    let shown = shown(place);
    let field = |key: &str| {
        recipe
            .get(key)
            .unwrap_or_else(|| panic!("the recipe holds {key}"))
    };
    let baseline = Some(field("baseline").clone()).filter(|value| !matches!(value, Value::Null));
    let mut built = Comparison::new(
        &place.0,
        frame,
        string(field("seed")),
        word(field("contrast")),
        field("revision").clone(),
        baseline,
    );
    for call in items(field("blocks")) {
        let [set, n, value, class, posture] = items(call) else {
            panic!("a set, a count, a value function, a class and a posture, not {call:?}");
        };
        let n = u32::try_from(count(n)).expect("a count of blocks");
        built.blocks(
            word(set),
            n,
            &valued(word(value)),
            word(class),
            word(posture),
        );
    }
    let mut value = built.value();
    for step in items(field("edits")) {
        let step = items(step);
        if word(&step[0]) == "write" {
            let data = string(&step[2]).to_string();
            evidence(&place.0, word(&step[1]), data.as_bytes());
            continue;
        }
        let argument = step
            .get(2)
            .map(|argument| replaced(argument, &Text::from(DIR), &shown));
        edit(
            &mut value,
            word(&step[0]),
            items(&step[1]),
            argument.as_ref(),
        );
    }
    value
}

type Measured = Result<(Object, Derived), crate::hit_gate::Refusal>;

type Case<'a> = (&'a str, &'a str, &'a [(&'a str, usize)]);

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds {key}: {row:?}"))
}

fn hosts(listed: &Value) -> Object {
    let mut hosts = Object::new();
    for host in items(listed) {
        let [name, clock, admitted] = items(host) else {
            panic!("a name, a clock and an admission, not {host:?}");
        };
        let name = word(name);
        let Value::Bool(admitted) = admitted else {
            panic!("an admission is a boolean, not {admitted:?}");
        };
        let mut entry = Object::new();
        entry.insert("instance", Value::String(Text::from(format!("i-{name}"))));
        entry.insert("cpu_family", Value::String(Text::from("Graviton")));
        entry.insert("clock", clock.clone());
        let reasons = if *admitted {
            Vec::new()
        } else {
            vec![Value::String(Text::from(format!(
                "host {name} runs more jobs than its physical cores"
            )))]
        };
        entry.insert("reasons", Value::Array(reasons));
        entry.insert("admitted", Value::Bool(*admitted));
        hosts.insert(name, Value::Object(entry));
    }
    hosts
}

fn run(row: &Object) -> (Text, Measured) {
    run_with(row, &|_, _| {})
}

type Change<'a> = &'a dyn Fn(&mut Value, &mut Value);

fn run_with(row: &Object, change: Change<'_>) -> (Text, Measured) {
    run_at(row, change, &Scratch::new("measure"))
}

fn run_at(row: &Object, change: Change<'_>, place: &Scratch) -> (Text, Measured) {
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let mut policy = records.get(RecordKind::Policy).document().clone();
    let mut statistics = records.get(RecordKind::Statistics).document().clone();
    match &mut statistics {
        Value::Object(record) => record.insert("comparison_strata", member(row, "strata").clone()),
        other => panic!("the statistics record is an object, not {other:?}"),
    }
    for changed in items(member(row, "changes")) {
        let [record, path, value] = items(changed) else {
            panic!("a record, a path and a value, not {changed:?}");
        };
        let target = match word(record) {
            "statistics" => &mut statistics,
            "policy" => &mut policy,
            other => panic!("a change of the statistics or the policy, not {other}"),
        };
        edit(target, "set", items(path), Some(value));
    }
    let shown = shown(place);
    let mut part = campaign(members(member(row, "recipe")), frame, place);
    let written = json::dump(&replaced(&part, &shown, &Text::from(DIR)));
    assert_eq!(
        hexdigest(written.as_bytes()),
        word(member(row, "digest")),
        "the support builds the recorder's campaign for {:?}",
        member(row, "name")
    );
    let hosts = hosts(member(row, "hosts"));
    let seed = string(member(row, "seed"));
    change(&mut part, &mut statistics);
    (
        shown,
        measure(&part, seed, &hosts, frame, &statistics, &policy, true),
    )
}

fn double(value: &Value) -> Option<u64> {
    match value {
        Value::Object(object) if object.len() == 1 => object
            .get("double")
            .map(|bits| u64::from_str_radix(word(bits), 16).expect("hexadecimal bits")),
        _ => None,
    }
}

fn same(expected: &Value, got: &Value, key: Option<&Text>, arm: Arm, at: &str) {
    if let Some(bits) = double(expected) {
        let Value::Float(x) = got else {
            panic!("{at}: the double {bits:016x}, not {got:?}");
        };
        if f64::from_bits(bits).is_nan() {
            assert!(x.is_nan(), "{at}: a NaN, not {x}");
        } else if key.is_some_and(|key| *key == "tolerance") {
            assert!(
                meets(Some(bits), Some(*x), arm),
                "{at}: {x} meets {bits:016x} under {arm:?}"
            );
        } else {
            assert_eq!(x.to_bits(), bits, "{at}: the bits of {x}");
        }
        return;
    }
    match (expected, got) {
        (Value::String(expected), Value::String(got)) => {
            assert!(matches(expected, got), "{at}: {got} meets {expected}");
        }
        (Value::Array(expected), Value::Array(got)) => {
            assert_eq!(got.len(), expected.len(), "{at}: {got:?}");
            for (i, (expected, got)) in expected.iter().zip(got).enumerate() {
                same(expected, got, key, arm, &format!("{at}[{i}]"));
            }
        }
        (Value::Object(expected), Value::Object(got)) => {
            let keys = |object: &Object| {
                object
                    .iter()
                    .map(|(key, _)| key.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(keys(got), keys(expected), "{at}");
            for ((name, expected), (_, got)) in expected.iter().zip(got.iter()) {
                same(expected, got, Some(name), arm, &format!("{at}.{name}"));
            }
        }
        _ => assert_eq!(got, expected, "{at}"),
    }
}

fn controls(expected: &Value, got: &Derived, at: &str) {
    let expected = items(expected);
    assert_eq!(expected.len(), got.len(), "{at}");
    for (recorded, (name, (observed, reasons))) in expected.iter().zip(got) {
        let [recorded_name, recorded_observed, recorded_reasons] = items(recorded) else {
            panic!("a name, an outcome and reasons, not {recorded:?}");
        };
        assert_eq!(*name, word(recorded_name), "{at}");
        let recorded_observed = match recorded_observed {
            Value::Null => None,
            outcome => Some(word(outcome)),
        };
        assert_eq!(*observed, recorded_observed, "{at}: {name}");
        let recorded_reasons = items(recorded_reasons);
        assert_eq!(reasons.len(), recorded_reasons.len(), "{at}: {name}");
        for (got, expected) in reasons.iter().zip(recorded_reasons) {
            assert!(matches(string(expected), got), "{at}: {name}: {got}");
        }
    }
}

fn section(name: &str) -> Object {
    let (_, measured) = run(row(name));
    measured
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"))
        .0
}

fn reasons(value: &Value) -> Vec<String> {
    items(value)
        .iter()
        .map(|reason| string(reason).to_string())
        .collect()
}

fn entries(section: &Object) -> Vec<(String, &Object)> {
    let mut found = Vec::new();
    for (class, postures) in members(member(section, "bounds")).iter() {
        for (posture, keys) in members(postures).iter() {
            for (key, entry) in members(keys).iter() {
                found.push((format!("{class}/{posture}/{key}"), members(entry)));
            }
        }
    }
    found
}

/// `raised` returns the library's fault sentence for recorded row `name` under `seed`.
fn raised(name: &str, seed: &Text) -> Text {
    let cell = |class: Text| text!("held-out/", class, "/idle");
    let surrogate = |cell: Text| {
        text!(
            "the seed ",
            seed.repr(),
            " or the cell ",
            cell,
            " holds a lone surrogate"
        )
    };
    match name {
        "a campaign without a revision" => Text::from("the campaign holds no revision"),
        "a position without a run" => Text::from("the position holds no run"),
        "an arm that is a number" => Text::from("the position's arm 1 is no text"),
        "a seed with a lone surrogate" => surrogate(cell(Text::from("warm-takeover"))),
        "a class with a lone surrogate" => {
            let points = "warm-takeover".chars().map(u32::from).chain([0xDC80]);
            let class =
                Text::from_code_points(points).expect("a lone surrogate is a code point of a text");
            surrogate(cell(class))
        }
        other => panic!("a raising row of the recorder, not {other}"),
    }
}

#[test]
fn every_recorded_campaign_gives_the_recorded_section_and_controls() {
    let arm = arm();
    let mut outcomes = [0_usize; 2];
    for row in rows().iter().map(members) {
        let name = word(member(row, "name"));
        let (shown, measured) = run(row);
        if row.get("raises").is_some() {
            let refusal = measured.expect_err(name);
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
            let seed = string(member(row, "seed"));
            assert_eq!(*refusal.sentence(), raised(name, seed), "{name}");
            outcomes[1] += 1;
            continue;
        }
        let (section, derived) = measured.unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let expected = replaced(member(row, "section"), &Text::from(DIR), &shown);
        same(&expected, &Value::Object(section), None, arm, name);
        let expected = replaced(member(row, "controls"), &Text::from(DIR), &shown);
        controls(&expected, &derived, name);
        outcomes[0] += 1;
    }
    assert_eq!(outcomes, [92 - 5, 5]);
}

#[test]
fn the_support_scores_the_records_the_recorder_scored() {
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let recorded = members(
        RECORDED
            .get("scored")
            .expect("the scored records are recorded"),
    );
    let digest = |value: &Value| hexdigest(json::dump(value).as_bytes());
    let policy = members(records.get(RecordKind::Policy).document())
        .without("frame")
        .without("statistics");
    let found = [
        ("frame", digest(records.get(RecordKind::Frame).document())),
        (
            "statistics",
            digest(records.get(RecordKind::Statistics).document()),
        ),
        ("policy", digest(&Value::Object(policy))),
    ];
    for (kind, found) in found {
        assert_eq!(
            found,
            word(member(recorded, kind)),
            "{kind}: the scored digest differs from recorded_measure.json, which stands on its Rust \
             cases; a change that moves the committed records records it again with its recorder \
             in a clone at the first parent of the commit that deleted the frame's script, with \
             the changed files carried in, or by its lead's ruling"
        );
    }
}

/// `extra` returns the reasons `name` adds to `beside`, and the reasons of `beside`; `name` holds each
/// reason of `beside`.
fn extra(
    measured: &BTreeMap<&str, Vec<String>>,
    name: &str,
    beside: &str,
) -> (Vec<String>, Vec<String>) {
    let (with, without) = (measured[name].clone(), measured[beside].clone());
    assert!(
        without.iter().all(|reason| with.contains(reason)),
        "{name}: {with:?} holds {without:?}"
    );
    let added = with
        .into_iter()
        .filter(|reason| !without.contains(reason))
        .collect();
    (added, without)
}

#[test]
fn each_fault_of_a_block_and_each_reason_of_the_section_fires_alone_beside_a_taken_campaign() {
    let stratum = "of warm-takeover/idle";
    let cases: &[Case<'_>] = &[
        (
            "one build as both arms",
            "one commit under another patch",
            &[("both arms run one build", 1)],
        ),
        (
            "a block in another order than its seeded one",
            "taken",
            &[(&format!("held-out block 0 {stratum} runs "), 1)],
        ),
        (
            "an incomplete block",
            "taken",
            &[(&format!("held-out block 1 {stratum} is incomplete: "), 1)],
        ),
        (
            "a repeated run",
            "taken",
            &[
                (&format!("held-out block 2 {stratum} carries run "), 1),
                (&format!("held-out block 3 {stratum} carries run "), 1),
            ],
        ),
        (
            "a host absent from the hosts",
            "taken",
            &[(&format!("held-out block 4 {stratum} ran on h9, "), 1)],
        ),
        (
            "an evidence digest of no file",
            "taken",
            &[(" is not the file its SHA-256 names", 1)],
        ),
        (
            "an absent evidence file",
            "taken",
            &[("/absent' is unreadable: ", 1)],
        ),
        (
            "an outcome no contrast reads",
            "taken",
            &[("block positions name ['hit_latency'], ", 1)],
        ),
        (
            "a repeated evidence file",
            "taken",
            &[
                (
                    &format!("held-out block 7 {stratum} run run-89 names evidence another "),
                    1,
                ),
                (
                    &format!("pilot block 0 {stratum} run run-49 names evidence another "),
                    1,
                ),
            ],
        ),
        (
            "one evidence content under two paths",
            "taken",
            &[
                (
                    &format!("held-out block 7 {stratum} run run-89 names evidence another "),
                    1,
                ),
                (
                    &format!("pilot block 0 {stratum} run run-49 names evidence another "),
                    1,
                ),
            ],
        ),
        (
            "a host fault and a position fault on one block",
            "taken",
            &[
                (&format!("held-out block 4 {stratum} ran on h9, "), 1),
                (&format!("held-out block 4 {stratum} carries run "), 1),
                (&format!("held-out block 5 {stratum} carries run "), 1),
            ],
        ),
        (
            "a host that fails admission",
            "taken",
            &[(" ran on h1, which is no admitted host", 27)],
        ),
        (
            "the cold control as arm B",
            "the cold control in the null set",
            &[(
                "held-out block 0 of volume-loss-control/idle runs the cold control as arm B",
                1,
            )],
        ),
        (
            "an undeclared level",
            "regressing",
            &[("block positions name ['retained_hit_recovery/75'], ", 1)],
        ),
        (
            "a warm-only member on the cold class",
            "a warm-only member on the cold class, clean",
            &[("block positions name ['held_capacity'], ", 1)],
        ),
        (
            "a warm-only member in a class contrast",
            "a warm-only member in a class contrast, clean",
            &[("block positions name ['held_capacity'], ", 1)],
        ),
        (
            "a class outside the classes",
            "a group of one usable block",
            &[("held-out block 0 of cold-host-loss/idle names no class", 1)],
        ),
        (
            "every block missing",
            "regressing",
            &[(", not its seeded order ", 27), (" is incomplete: ", 27)],
        ),
        (
            "a run repeated across two postures",
            "two postures",
            &[
                ("null block 0 of warm-takeover/idle carries run run-1, ", 1),
                (
                    "held-out block 0 of warm-takeover/scan carries run run-1, ",
                    1,
                ),
            ],
        ),
        (
            "one evidence content under two paths across two postures",
            "two postures",
            &[
                (
                    "null block 0 of warm-takeover/idle run run-1 names evidence another ",
                    1,
                ),
                (
                    "held-out block 0 of warm-takeover/scan run run-169 names evidence another ",
                    1,
                ),
            ],
        ),
        (
            "blocks on two hosts, the second not admitted",
            "blocks on two trusted hosts",
            &[(" ran on h2, which is no admitted host", 27)],
        ),
        (
            "the cold control in the pilot set",
            "the cold control in the null set",
            &[(
                "pilot block 0 of volume-loss-control/idle runs the cold control as arm B",
                1,
            )],
        ),
        (
            "a block of several faults",
            "taken",
            &[
                (&format!("held-out block 0 {stratum} runs ABBA, "), 1),
                (&format!("held-out block 0 {stratum} is incomplete: "), 1),
                (&format!("held-out block 0 {stratum} ran on h9, "), 1),
                (
                    &format!("held-out block 0 {stratum} carries run run-65, "),
                    1,
                ),
                (
                    &format!("held-out block 0 {stratum} run run-65 names evidence "),
                    1,
                ),
                (
                    &format!("held-out block 0 {stratum} run run-65 evidence "),
                    1,
                ),
                (
                    &format!("held-out block 0 {stratum} run run-62 evidence "),
                    1,
                ),
                (
                    &format!("held-out block 1 {stratum} carries run run-65, "),
                    1,
                ),
                (
                    &format!("held-out block 1 {stratum} run run-65 names evidence "),
                    1,
                ),
                ("block positions name ['hit_latency'], ", 1),
            ],
        ),
        (
            "a run repeated inside one block",
            "taken",
            &[(
                &format!("held-out block 0 {stratum} carries run run-61, "),
                2,
            )],
        ),
        (
            "an evidence file repeated inside one block",
            "taken",
            &[
                (
                    &format!("held-out block 0 {stratum} run run-61 names evidence another "),
                    1,
                ),
                (
                    &format!("held-out block 0 {stratum} run run-62 names evidence another "),
                    1,
                ),
            ],
        ),
        (
            "two outcomes no contrast reads, the later sorting first",
            "taken",
            &[(
                "block positions name ['hit_latency', 'retained_hit_recovery/75'], ",
                1,
            )],
        ),
    ];
    let names: std::collections::BTreeSet<&str> = cases
        .iter()
        .flat_map(|&(name, beside, _)| [name, beside])
        .collect();
    let measured: BTreeMap<&str, Vec<String>> = names
        .into_iter()
        .map(|name| (name, reasons(member(&section(name), "reasons"))))
        .collect();
    for &(name, beside, expected) in cases {
        let (found, taken) = extra(&measured, name, beside);
        let mut left = found.clone();
        for &(words, times) in expected {
            let matched = left.iter().filter(|reason| reason.contains(words)).count();
            assert_eq!(matched, times, "{name}: {words} in {found:?}");
            left.retain(|reason| !reason.contains(words));
        }
        assert!(left.is_empty(), "{name}: no further reason, not {left:?}");
        for &(words, _) in expected {
            assert!(
                !taken.iter().any(|reason| reason.contains(words)),
                "{beside}: no reason of {words}"
            );
        }
    }
}

fn shares(name: &str, section: &Object, reason: &str) -> bool {
    let found: Vec<bool> = entries(section)
        .iter()
        .map(|(_, entry)| {
            reasons(member(entry, "reasons"))
                .iter()
                .any(|r| r == reason)
        })
        .collect();
    assert!(!found.is_empty(), "{name} holds entries");
    assert!(
        found.iter().all(|&f| f == found[0]),
        "{name}: every entry or none holds {reason}"
    );
    found[0]
}

#[test]
fn each_family_and_pooled_reason_reaches_every_entry_beside_a_campaign_whose_entries_lack_it() {
    let declared =
        "the campaign's strata ['warm-takeover/idle'] are not the declared comparison strata";
    let cases = [
        (
            "no declared strata",
            "taken",
            "the statistics version declares no comparison strata, so the per-tail level has no fixed family"
                .to_owned(),
        ),
        ("an empty list of declared strata", "taken", format!("{declared} []")),
        (
            "a stratum the statistics do not declare",
            "taken",
            "the campaign's strata ['same-host-restart/idle', 'warm-takeover/idle'] are not the declared \
             comparison strata ['warm-takeover/idle']"
                .to_owned(),
        ),
        (
            "a declared stratum the campaign lacks",
            "regressing",
            format!("{declared} ['warm-takeover/idle', 'warm-takeover/scan']"),
        ),
        (
            "held-out blocks on another host set",
            "every block on one set of two hosts",
            "warm-takeover/idle's blocks run on 2 host sets, so its bounds would pool host strata".to_owned(),
        ),
    ];
    let measured: BTreeMap<&str, Object> = cases
        .iter()
        .flat_map(|(name, beside, _)| [*name, *beside])
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|name| (name, section(name)))
        .collect();
    for (name, beside, reason) in cases {
        assert!(shares(name, &measured[name], &reason), "{name}: {reason}");
        assert!(
            !shares(beside, &measured[beside], &reason),
            "{beside}: {reason}"
        );
    }
}

fn entry<'a>(section: &'a Object, key: &str) -> &'a Object {
    entries(section)
        .into_iter()
        .find(|(name, _)| name == key)
        .unwrap_or_else(|| panic!("the section holds {key}"))
        .1
}

fn blocks(entry: &Object) -> [u64; 3] {
    let blocks = members(member(entry, "blocks"));
    ["null", "pilot", "held-out"].map(|set| count(member(blocks, set)))
}

#[test]
fn a_degraded_block_gives_a_timed_member_no_contrast_and_an_untimed_member_its_contrast() {
    let (degraded, steady) = (
        section("a degraded block"),
        section("blocks on a trusted second host"),
    );
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    let timed = "warm-takeover/idle/rto";
    assert_eq!(blocks(entry(&steady, timed)), full);
    assert_eq!(blocks(entry(&degraded, timed)), [0; 3]);
    let untimed = "warm-takeover/idle/origin_demand";
    assert_eq!(blocks(entry(&steady, untimed)), full);
    assert_eq!(blocks(entry(&degraded, untimed)), full);
}

#[test]
fn a_campaign_without_a_calibration_gives_its_reason_where_the_taken_one_gives_none() {
    let calibration = |name: &str| {
        reasons(member(
            members(member(&section(name), "calibration")),
            "reasons",
        ))
    };
    assert_eq!(
        calibration("no calibration"),
        ["the campaign holds no calibration"]
    );
    assert_eq!(calibration("taken"), Vec::<String>::new());
}

#[test]
fn a_group_of_one_usable_block_counts_one_held_out_contrast() {
    let one = section("a group of one usable block");
    assert_eq!(blocks(entry(&one, "warm-takeover/idle/rto")), [0, 0, 1]);
    let faulted = section("a class outside the classes");
    assert!(
        entries(&faulted).is_empty(),
        "a class outside the classes enters no stratum"
    );
}

#[test]
fn a_class_outside_the_classes_enters_no_stratum_beside_a_known_class() {
    let (beside, taken) = (
        section("a class outside the classes beside a known one"),
        section("taken"),
    );
    assert_eq!(member(&beside, "bounds"), member(&taken, "bounds"));
    let counts = members(member(&beside, "blocks"));
    assert_eq!(
        counts.get("cold-host-loss/idle/held-out"),
        Some(&Value::Integer(json::Integer::from(1_u64)))
    );
}

#[test]
fn groups_and_strata_take_their_sorted_order_whatever_order_the_campaign_lists_them_in() {
    let (listed, sorted) = (
        section("postures out of their sorted order"),
        section("two postures"),
    );
    assert_eq!(listed, sorted);
    let keys = |object: &Object| {
        object
            .iter()
            .map(|(key, _)| key.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(members(member(&listed, "blocks"))),
        [
            "warm-takeover/idle/held-out",
            "warm-takeover/idle/null",
            "warm-takeover/idle/pilot",
            "warm-takeover/scan/held-out",
            "warm-takeover/scan/null",
            "warm-takeover/scan/pilot"
        ]
    );
    let classes = members(member(&listed, "bounds"));
    assert_eq!(keys(classes), ["warm-takeover"]);
    assert_eq!(
        keys(members(member(classes, "warm-takeover"))),
        ["idle", "scan"]
    );
}

#[test]
fn a_campaign_without_blocks_reads_as_one_whose_list_of_blocks_is_empty() {
    let absent = section("no blocks key");
    assert_eq!(absent, section("an empty list of blocks"));
    assert!(entries(&absent).is_empty());
    assert!(!entries(&section("a group of one usable block")).is_empty());
}

#[test]
fn a_lone_surrogate_in_the_seed_or_a_class_faults_where_the_same_campaign_without_it_is_measured() {
    for (name, beside) in [
        ("a seed with a lone surrogate", "taken"),
        (
            "a class with a lone surrogate",
            "a group of one usable block",
        ),
    ] {
        let refusal = run(row(name)).1.expect_err(name);
        assert_eq!(refusal.kind(), Kind::Fault, "{name}");
        assert!(
            refusal
                .sentence()
                .to_string()
                .ends_with(" holds a lone surrogate"),
            "{refusal}"
        );
        assert!(run(row(beside)).1.is_ok(), "{beside}");
    }
}

#[test]
fn a_full_campaign_of_the_support_is_the_recorded_taken_campaign() {
    let taken = row("taken");
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let place = Scratch::new("measure-full");
    let shown = shown(&place);
    let mut built = taken_comparison(&place, frame, "revision");
    built.full(&valued("noise"), "warm-takeover", "idle");
    let written = json::dump(&replaced(&built.value(), &shown, &Text::from(DIR)));
    assert_eq!(hexdigest(written.as_bytes()), word(member(taken, "digest")));
}

#[test]
fn a_null_block_of_the_cold_class_in_a_class_contrast_is_taken() {
    let taken = section("the cold control in the null set");
    assert_eq!(
        blocks(entry(&taken, "volume-loss-control/idle/rto")),
        [1, 0, 0]
    );
    let refused = section("the cold control as arm B");
    assert_eq!(
        blocks(entry(&refused, "volume-loss-control/idle/rto")),
        [0, 0, 0]
    );
}

#[test]
fn a_block_degrades_where_any_one_of_its_hosts_has_an_untrusted_clock() {
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    let steady = section("blocks on two trusted hosts");
    let untrusted = section("blocks on two hosts, one untrusted");
    assert_eq!(blocks(entry(&steady, "warm-takeover/idle/rto")), full);
    assert_eq!(blocks(entry(&untrusted, "warm-takeover/idle/rto")), [0; 3]);
    assert_eq!(
        blocks(entry(&untrusted, "warm-takeover/idle/origin_demand")),
        full
    );
}

fn bounds_without_reasons(section: &Object) -> Vec<(String, Vec<(Text, Value)>)> {
    entries(section)
        .into_iter()
        .map(|(key, entry)| {
            let kept = entry
                .iter()
                .filter(|(name, _)| *name != "reasons")
                .cloned()
                .collect();
            (key, kept)
        })
        .collect()
}

#[test]
fn the_per_tail_level_splits_over_the_campaign_s_strata_where_the_statistics_declare_none() {
    let declared = bounds_without_reasons(&section("two postures"));
    for name in [
        "no declared strata over two postures",
        "an empty list of declared strata over two postures",
    ] {
        assert_eq!(bounds_without_reasons(&section(name)), declared, "{name}");
    }
    let floor =
        |section: &Object| member(entry(section, "warm-takeover/idle/rto"), "floor").clone();
    assert_ne!(
        floor(&section("no declared strata over two postures")),
        floor(&section("no declared strata"))
    );
}

#[test]
fn a_host_fault_of_a_block_stands_ahead_of_its_positions_faults() {
    let found = section("a host fault and a position fault on one block");
    let reasons = reasons(member(&found, "reasons"));
    let at = |words: &str| {
        reasons
            .iter()
            .position(|reason| reason.starts_with(words))
            .unwrap_or_else(|| panic!("{words} in {reasons:?}"))
    };
    let stratum = "of warm-takeover/idle";
    assert!(
        at(&format!("held-out block 4 {stratum} ran on h9"))
            < at(&format!("held-out block 4 {stratum} carries run"))
    );
}

#[test]
fn a_censored_value_of_the_support_reaches_its_position_and_its_contrast() {
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let place = Scratch::new("measure-censored");
    let mut built = taken_comparison(&place, frame, "revision");
    built.blocks(
        "pilot",
        1,
        &valued("censored pilot"),
        "warm-takeover",
        "idle",
    );
    let Some(Value::Array(blocks)) = built.campaign_mut().get("blocks") else {
        panic!("the campaign holds blocks");
    };
    let block = &blocks[0];
    let first = &items(member(members(block), "positions"))[0];
    let outcome = member(members(member(members(first), "outcomes")), "rto");
    let expected = match member(members(first), "arm") {
        Value::String(arm) if *arm == "A" => censored(noise("pilot", 'A', 0, 0) * 60.0),
        _ => Value::Float(noise("pilot", 'B', 0, 0)),
    };
    assert_eq!(outcome, &expected);
    let (_, _, cut) = block_contrast(
        block,
        &Text::from("rto"),
        None,
        &Value::String(Text::from("lower")),
    )
    .expect("the block is of the shape")
    .expect("the block holds a contrast");
    assert_eq!(cut, matches!(outcome, Value::Object(_)));
}

#[test]
fn a_value_outside_the_campaign_shape_faults_with_the_library_s_sentence() {
    let cases: [(&str, Change<'_>); 13] = [
        ("the campaign's blocks 'x' are no list", &|part, _| {
            edit(
                part,
                "set",
                &[Value::String(Text::from("blocks"))],
                Some(&Value::String(Text::from("x"))),
            );
        }),
        ("the block's class 7 is no text", &|part, _| {
            let path = ["blocks", "0", "class"].map(step);
            edit(
                part,
                "set",
                &path,
                Some(&Value::Integer(json::Integer::from(7_u64))),
            );
        }),
        ("the block's hosts 'h1' are no list", &|part, _| {
            let path = ["blocks", "0", "hosts"].map(step);
            edit(part, "set", &path, Some(&Value::String(Text::from("h1"))));
        }),
        ("the comparison strata 'x' are no list", &|_, statistics| {
            let path = [step("comparison_strata")];
            edit(
                statistics,
                "set",
                &path,
                Some(&Value::String(Text::from("x"))),
            );
        }),
        ("the block's positions 'x' are no list", &|part, _| {
            let path = ["blocks", "0", "positions"].map(step);
            edit(part, "set", &path, Some(&Value::String(Text::from("x"))));
        }),
        ("the position's run 7 is no text", &|part, _| {
            let path = ["blocks", "0", "positions", "0", "run"].map(step);
            edit(
                part,
                "set",
                &path,
                Some(&Value::Integer(json::Integer::from(7_u64))),
            );
        }),
        ("the block's host 7 is no text", &|part, _| {
            let path = ["blocks", "0", "hosts", "0"].map(step);
            edit(
                part,
                "set",
                &path,
                Some(&Value::Integer(json::Integer::from(7_u64))),
            );
        }),
        ("the declared stratum 7 is no text", &|_, statistics| {
            let path = [step("comparison_strata")];
            let strata = Value::Array(vec![Value::Integer(json::Integer::from(7_u64))]);
            edit(statistics, "set", &path, Some(&strata));
        }),
        ("the block's posture 7 is no text", &|part, _| {
            let path = ["blocks", "0", "posture"].map(step);
            let seven = Value::Integer(json::Integer::from(7_u64));
            edit(part, "set", &path, Some(&seven));
        }),
        ("the block's set 7 is no text", &|part, _| {
            let path = ["blocks", "0", "set"].map(step);
            let seven = Value::Integer(json::Integer::from(7_u64));
            edit(part, "set", &path, Some(&seven));
        }),
        ("the evidence digest 7 is no text", &|part, _| {
            let path = ["blocks", "0", "positions", "0", "evidence", "sha256"].map(step);
            let seven = Value::Integer(json::Integer::from(7_u64));
            edit(part, "set", &path, Some(&seven));
        }),
        ("the position's evidence holds no sha256", &|part, _| {
            let path = ["blocks", "0", "positions", "0", "evidence", "sha256"].map(step);
            edit(part, "drop", &path, None);
        }),
        ("the block holds no order", &|part, _| {
            let path = ["blocks", "0", "order"].map(step);
            edit(part, "drop", &path, None);
        }),
    ];
    for (sentence, change) in cases {
        let refusal = run_with(row("taken"), change).1.expect_err(sentence);
        assert_eq!(refusal.kind(), Kind::Fault, "{sentence}");
        assert_eq!(refusal.sentence().to_string(), sentence);
    }
    assert!(run(row("taken")).1.is_ok());
}

fn step(name: &str) -> Value {
    match name.parse::<u64>() {
        Ok(at) => Value::Integer(json::Integer::from(at)),
        Err(_) => Value::String(Text::from(name)),
    }
}

#[test]
fn a_measure_opens_each_position_s_evidence_and_the_calibration_s_two_files_once() {
    let taken = row("taken");
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let statistics = records.get(RecordKind::Statistics).document();
    let policy = records.get(RecordKind::Policy).document();
    let place = Scratch::new("measure-opens");
    let part = campaign(members(member(taken, "recipe")), frame, &place);
    let mut opens = Opens::own(&place.0);
    measure(
        &part,
        string(member(taken, "seed")),
        &hosts(member(taken, "hosts")),
        frame,
        statistics,
        policy,
        true,
    )
    .expect("the taken campaign is measured");
    let opened = opens.counted();
    let runs = 4 * (2 * HORIZON + 3);
    let expected: BTreeMap<String, usize> = (1..=runs)
        .map(|run| format!("run-{run}"))
        .chain(["calibration-end".to_owned(), "calibration-start".to_owned()])
        .map(|name| (name, 1))
        .collect();
    assert_eq!(opened, expected);
}

fn records() -> (Value, Value, Value) {
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let document = |kind| records.get(kind).document().clone();
    (
        document(RecordKind::Frame),
        document(RecordKind::Statistics),
        document(RecordKind::Policy),
    )
}

/// `taken_comparison` starts a part from the seed, revision and baseline of the recorded row `taken`
/// for a revision contrast and of the row `the cold control in the null set` for a class contrast; a
/// null baseline becomes `None`.
fn taken_comparison<'a>(place: &'a Scratch, frame: &'a Value, contrast: &str) -> Comparison<'a> {
    let name = match contrast {
        "class" => "the cold control in the null set",
        _ => "taken",
    };
    let recipe = members(member(row(name), "recipe"));
    assert_eq!(word(member(recipe, "contrast")), contrast, "{name}");
    let baseline = member(recipe, "baseline");
    Comparison::new(
        &place.0,
        frame,
        string(member(recipe, "seed")),
        contrast,
        member(recipe, "revision").clone(),
        Some(baseline.clone()).filter(|baseline| !matches!(baseline, Value::Null)),
    )
}

#[test]
fn a_campaign_without_a_contrast_faults_ahead_of_any_evidence_read() {
    let taken = row("taken");
    let (frame, statistics, policy) = records();
    let hosts = hosts(member(taken, "hosts"));
    let seed = string(member(taken, "seed"));
    for dropped in [true, false] {
        let place = Scratch::new("measure-contrast");
        let mut part = campaign(members(member(taken, "recipe")), &frame, &place);
        if dropped {
            edit(&mut part, "drop", &[step("contrast")], None);
        }
        let mut opens = Opens::own(&place.0);
        let measured = measure(&part, seed, &hosts, &frame, &statistics, &policy, true);
        let opened = opens.present();
        if dropped {
            let refusal = measured.expect_err("a campaign without a contrast faults");
            assert_eq!(refusal.kind(), Kind::Fault);
            assert_eq!(
                refusal.sentence().to_string(),
                "the campaign holds no contrast"
            );
            assert_eq!(opened, Vec::<String>::new());
        } else {
            assert!(measured.is_ok());
            assert!(!opened.is_empty());
        }
    }
}

#[test]
fn a_usable_block_of_a_set_outside_the_sets_faults_where_a_faulted_one_gives_its_reasons() {
    let taken = row("taken");
    let (frame, statistics, policy) = records();
    let hosts = hosts(member(taken, "hosts"));
    let seed = string(member(taken, "seed"));
    let noise = valued("noise");
    let measured = |spare: bool, faulted: bool| {
        let place = Scratch::new("measure-set");
        let mut built = taken_comparison(&place, &frame, "revision");
        built.blocks("held-out", 1, &noise, "warm-takeover", "idle");
        if spare {
            built.blocks("spare", 1, &noise, "warm-takeover", "idle");
        }
        let mut part = built.value();
        if faulted {
            let path = ["blocks", "1", "order"].map(step);
            edit(
                &mut part,
                "set",
                &path,
                Some(&Value::String(Text::from("x"))),
            );
        }
        measure(&part, seed, &hosts, &frame, &statistics, &policy, true)
    };
    assert!(measured(false, false).is_ok());
    let refusal = measured(true, false).expect_err("a usable block of the set spare faults");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_string(),
        "the set spare is none of the campaign's sets"
    );
    let (section, _) = measured(true, true).expect("a faulted block of the set spare is measured");
    let found = reasons(member(&section, "reasons"));
    assert!(
        found
            .iter()
            .any(|reason| reason.starts_with("spare block 0 of warm-takeover/idle runs x, ")),
        "{found:?}"
    );
}

#[test]
fn a_block_added_behind_an_edit_of_the_contrast_takes_the_outcomes_of_the_edited_contrast() {
    let (frame, _, _) = records();
    let noise = valued("noise");
    for (built, edited) in [
        ("revision", "class"),
        ("class", "revision"),
        ("revision", "revision"),
        ("class", "class"),
    ] {
        let place = Scratch::new("measure-contrast-edit");
        let mut comparison = taken_comparison(&place, &frame, built);
        let contrast = Value::String(Text::from(edited));
        comparison.campaign_mut().insert("contrast", contrast);
        comparison.blocks("held-out", 1, &noise, "warm-takeover", "idle");
        let part = comparison.value();
        let block = &items(member(members(&part), "blocks"))[0];
        let first = &items(member(members(block), "positions"))[0];
        let outcomes = members(member(members(first), "outcomes"));
        for name in ["held_capacity", "retained_hit_recovery"] {
            assert_eq!(
                outcomes.get(name).is_some(),
                edited == "revision",
                "{built} edited to {edited}: {name}"
            );
        }
    }
}

#[test]
fn a_block_whose_second_host_fails_admission_gives_no_member_a_contrast() {
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    let refused = section("blocks on two hosts, the second not admitted");
    let steady = section("blocks on two trusted hosts");
    for key in ["warm-takeover/idle/rto", "warm-takeover/idle/origin_demand"] {
        assert_eq!(blocks(entry(&steady, key)), full, "{key}");
        assert_eq!(blocks(entry(&refused, key)), [0; 3], "{key}");
    }
    let found = reasons(member(&refused, "reasons"));
    let on = |host: &str| {
        let words = format!(" ran on {host}, which is no admitted host");
        found
            .iter()
            .filter(|reason| reason.ends_with(&words))
            .count()
    };
    assert_eq!((on("h1"), on("h2")), (0, 27));
}

#[test]
fn a_run_or_an_evidence_content_repeated_across_strata_makes_both_blocks_missing() {
    let h = u64::from(HORIZON);
    let counts = |name: &str| {
        let found = section(name);
        ["idle", "scan"]
            .map(|posture| blocks(entry(&found, &format!("warm-takeover/{posture}/rto"))))
    };
    assert_eq!(counts("two postures"), [[h, 3, h], [h, 3, h]]);
    for name in [
        "a run repeated across two postures",
        "one evidence content under two paths across two postures",
    ] {
        assert_eq!(counts(name), [[h - 1, 3, h], [h, 3, h - 1]], "{name}");
    }
    let classes = |name: &str| {
        let found = section(name);
        ["same-host-restart", "warm-takeover"]
            .map(|class| blocks(entry(&found, &format!("{class}/idle/rto"))))
    };
    assert_eq!(classes("two classes"), [[h, 3, h], [h, 3, h]]);
    for name in [
        "a run repeated across two classes",
        "one evidence content under two paths across two classes",
    ] {
        assert_eq!(classes(name), [[h, 3, h - 1], [h, 3, h - 1]], "{name}");
    }
    for name in [
        "a run repeated inside one block",
        "an evidence file repeated inside one block",
    ] {
        let found = section(name);
        assert_eq!(
            blocks(entry(&found, "warm-takeover/idle/rto")),
            [h, 3, h - 1],
            "{name}"
        );
    }
}

#[test]
fn declared_strata_in_another_order_give_the_section_of_their_sorted_order() {
    assert_eq!(
        section("declared strata in reverse order"),
        section("two postures")
    );
}

#[test]
fn calibrate_takes_every_position_s_digest_and_the_band_and_the_reservation_apart() {
    let calibration = |name: &str| {
        let (section, derived) = run(row(name))
            .1
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let found = reasons(member(members(member(&section, "calibration")), "reasons"));
        let [_, (_, (observed, drift))] = derived;
        let drift: Vec<String> = drift.iter().map(Text::to_string).collect();
        (found, observed, drift)
    };
    let none = Vec::<String>::new();
    assert_eq!(
        calibration("taken"),
        (none.clone(), Some("stable"), none.clone())
    );
    let scored = "the calibration's start evidence is a scored position's, so it is not measured apart \
                  from scored elapsed time";
    for name in [
        "a calibration on a scored position's evidence",
        "a calibration on the evidence of a block that is not usable",
        "a calibration on a held-out position's evidence",
    ] {
        let shared = vec![scored.to_owned()];
        assert_eq!(calibration(name), (shared.clone(), None, shared), "{name}");
    }
    let missing = vec![
        "calibration term volume_bandwidth lacks a positive start or end value with a non-negative \
         uncertainty"
            .to_owned(),
    ];
    assert_eq!(
        calibration("a calibration without a start term"),
        (missing.clone(), None, missing)
    );
    let (found, observed, drift) = calibration("a drift band inside the terms' range");
    assert_eq!((found, observed), (none.clone(), None));
    assert!(drift[0].ends_with(" spans the drift band"), "{drift:?}");
    let reservation = "the policy declares no foreground reservation, so the worker slots are measured under none";
    assert_eq!(
        calibration("no foreground reservation"),
        (vec![reservation.to_owned()], Some("stable"), none)
    );
}

#[test]
fn each_open_policy_input_reaches_its_own_member_s_entries_alone() {
    let percentile =
        "the policy declares no F percentile, so fill_latency's measured value is undefined";
    let taken = section("taken");
    for (name, key, reason) in [
        ("no percentile of F", "fill_latency", percentile),
        (
            "no readiness band",
            "sustained_fill_readiness",
            "the policy declares no readiness fill_band, so sustained fill readiness is undefined",
        ),
        (
            "no readiness window",
            "sustained_fill_readiness",
            "the policy declares no readiness fill_window_s, so sustained fill readiness is undefined",
        ),
    ] {
        for (found, holding) in [(&section(name), key), (&taken, "no member")] {
            for (at, entry) in entries(found) {
                let holds = reasons(member(entry, "reasons"))
                    .iter()
                    .any(|r| r == reason);
                assert_eq!(holds, at.ends_with(&format!("/{holding}")), "{name}: {at}");
            }
        }
    }
    let shared = section("an entry of family, pooled and input reasons");
    let found = reasons(member(
        entry(&shared, "warm-takeover/idle/fill_latency"),
        "reasons",
    ));
    let expected = [
        "the statistics version declares no comparison strata, so the per-tail level has no fixed family",
        "warm-takeover/idle's blocks run on 2 host sets, so its bounds would pool host strata",
        percentile,
    ];
    assert_eq!(found[..3], expected, "{found:?}");
}

#[test]
fn an_entry_reads_its_own_member_its_own_level_and_its_own_policy_row() {
    let h = u64::from(HORIZON);
    let at = |key: &str| format!("warm-takeover/idle/{key}");
    let level = section("one level apart on a held-out block");
    let recovery = |level_key: &str| at(&format!("retained_hit_recovery/{level_key}"));
    assert_eq!(blocks(entry(&level, &recovery("90"))), [h, 3, h - 1]);
    for level_key in ["50", "99"] {
        assert_eq!(blocks(entry(&level, &recovery(level_key))), [h, 3, h]);
    }
    let taken = section("taken");
    let of = |found: &Object, key: &str, name: &str| member(entry(found, &at(key)), name).clone();
    let apart = section("one member apart on a held-out block");
    assert_ne!(of(&apart, "rto", "bound"), of(&taken, "rto", "bound"));
    assert_eq!(
        of(&apart, "first_safe_hit", "bound"),
        of(&taken, "first_safe_hit", "bound")
    );
    let levels = section("three levels and two members apart");
    for (level_key, held) in [("50", h), ("90", h - 1), ("99", h - 2)] {
        assert_eq!(
            blocks(entry(&levels, &recovery(level_key))),
            [h, 3, held],
            "{level_key}"
        );
    }
    assert_ne!(
        of(&levels, "peak_ram", "bound"),
        of(&levels, "origin_demand", "bound")
    );
    assert_eq!(
        of(&levels, "origin_demand", "bound"),
        of(&taken, "origin_demand", "bound")
    );
    assert_ne!(
        of(&levels, "sustained_fill_readiness", "tolerance"),
        of(&levels, "first_safe_hit", "tolerance")
    );
    assert_eq!(
        of(&levels, "first_safe_hit", "tolerance"),
        of(&taken, "first_safe_hit", "tolerance")
    );
    let effect = section("one member's smallest effect apart");
    assert_ne!(
        of(&effect, "rto", "tolerance"),
        of(&taken, "rto", "tolerance")
    );
    assert_eq!(
        of(&effect, "first_safe_hit", "tolerance"),
        of(&taken, "first_safe_hit", "tolerance")
    );
}

#[test]
fn a_file_two_positions_name_is_read_once_for_each_of_them() {
    let (frame, statistics, policy) = records();
    for (name, times) in [("a repeated evidence file", 2), ("taken", 1)] {
        let recorded = row(name);
        let place = Scratch::new("measure-twice");
        let part = campaign(members(member(recorded, "recipe")), &frame, &place);
        let mut opens = Opens::own(&place.0);
        let seed = string(member(recorded, "seed"));
        let hosts = hosts(member(recorded, "hosts"));
        measure(&part, seed, &hosts, &frame, &statistics, &policy, true)
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let opened = opens.counted();
        let count = |file: &str| opened.get(file).copied().unwrap_or(0);
        assert_eq!(count("run-49"), times, "{name}");
        assert_eq!(count("run-89"), 2 - times, "{name}");
    }
}

#[test]
fn an_unreadable_reason_meets_its_record_through_the_whole_quoted_path_and_any_error_behind_it() {
    let expected = Text::from(
        "x run run-1 evidence '/a is unreadable: b/absent' is unreadable: [Errno 2] gone",
    );
    let path = "x run run-1 evidence '/a is unreadable: b/absent' is unreadable: ";
    assert!(matches(
        &expected,
        &Text::from(format!("{path}No such file"))
    ));
    assert!(!matches(&expected, &Text::from(path)));
    let moved = "x run run-1 evidence '/a is unreadable: c/absent' is unreadable: No such file";
    assert!(!matches(&expected, &Text::from(moved)));
    let plain = Text::from("a plain reason");
    assert!(matches(&plain, &plain));
    assert!(!matches(&plain, &Text::from("a plain reason, longer")));
    let outer = Scratch::new("measure-marker");
    let place = Scratch::under(
        &outer.0,
        "is unreadable: \u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}\u{fc}",
    );
    let name = "an absent evidence file";
    let (shown, measured) = run_at(row(name), &|_, _| {}, &place);
    assert!(shown.to_string().contains("is unreadable: "), "{shown}");
    let (section, derived) = measured.unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    let expected = replaced(member(row(name), "section"), &Text::from(DIR), &shown);
    same(&expected, &Value::Object(section), None, arm(), name);
    let expected = replaced(member(row(name), "controls"), &Text::from(DIR), &shown);
    controls(&expected, &derived, name);
}

#[test]
fn a_block_s_class_fault_stands_ahead_of_its_later_faults_and_each_position_s_in_turn() {
    let cases: [(&str, &[&str]); 2] = [
        (
            "a class outside the classes beside later faults",
            &[
                "the baseline is the campaign's own revision, ",
                "held-out block 0 of cold-host-loss/idle names no class",
                "held-out block 0 of cold-host-loss/idle runs BAAB, ",
                "held-out block 0 of cold-host-loss/idle is incomplete: ",
                "held-out block 0 of cold-host-loss/idle ran on h9, ",
                "held-out block 0 of cold-host-loss/idle run run-109 evidence ",
                "held-out block 0 of cold-host-loss/idle carries run run-65, ",
                "held-out block 1 of warm-takeover/idle carries run run-65, ",
            ],
        ),
        (
            "the cold control in the pilot set beside later faults",
            &[
                "pilot block 0 of volume-loss-control/idle runs the cold control as arm B",
                "pilot block 0 of volume-loss-control/idle ran on h9, ",
                "pilot block 0 of volume-loss-control/idle run run-109 evidence ",
                "pilot block 0 of volume-loss-control/idle carries run run-69, ",
                "held-out block 2 of warm-takeover/idle carries run run-69, ",
            ],
        ),
    ];
    for (name, expected) in cases {
        let found = reasons(member(&section(name), "reasons"));
        assert_eq!(found.len(), expected.len(), "{name}: {found:?}");
        for (reason, words) in found.iter().zip(expected) {
            assert!(reason.starts_with(words), "{name}: {reason} starts {words}");
        }
    }
}

#[test]
fn a_familywise_alpha_other_than_the_taken_one_moves_the_bounds_and_keeps_the_contrasts() {
    let measured = |name: &str| {
        run(row(name))
            .1
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"))
    };
    let ((taken, [(_, (taken_aa, _)), _]), (smaller, [(_, (smaller_aa, _)), _])) =
        (measured("taken"), measured("a smaller familywise alpha"));
    let rto = "warm-takeover/idle/rto";
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    assert_eq!(blocks(entry(&taken, rto)), full);
    assert_eq!(blocks(entry(&smaller, rto)), full);
    assert_ne!(
        member(entry(&smaller, rto), "bound"),
        member(entry(&taken, rto), "bound")
    );
    assert_eq!((taken_aa, smaller_aa), (Some("null"), None));
}

#[test]
fn a_block_s_hosts_count_in_either_order_and_the_calibration_host_may_stand_second() {
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    let degraded = section("a degraded block, the untrusted host first");
    assert_eq!(blocks(entry(&degraded, "warm-takeover/idle/rto")), [0; 3]);
    assert_eq!(
        blocks(entry(&degraded, "warm-takeover/idle/origin_demand")),
        full
    );
    let refused = section("blocks on two hosts, the first not admitted");
    assert_eq!(
        blocks(entry(&refused, "warm-takeover/idle/origin_demand")),
        [0; 3]
    );
    let found = reasons(member(&refused, "reasons"));
    assert_eq!(found.len(), 27, "{found:?}");
    assert!(
        found
            .iter()
            .all(|reason| reason.ends_with(" ran on h2, which is no admitted host")),
        "{found:?}"
    );
    let drift = |name: &str| {
        let (section, [_, (_, (observed, _))]) = run(row(name))
            .1
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let found = reasons(member(members(member(&section, "calibration")), "reasons"));
        (found.len(), observed)
    };
    assert_eq!(
        drift("blocks on two trusted hosts, the calibration host second"),
        (0, Some("stable"))
    );
    assert_eq!(drift("blocks on a trusted second host"), (1, None));
}

#[test]
fn each_stratum_takes_its_own_keys_its_own_pool_and_its_own_clocks() {
    let mixed = section("a warm and a cold class under a revision contrast");
    let keys = |class: &str| {
        entries(&mixed)
            .iter()
            .filter(|(key, _)| key.starts_with(&format!("{class}/idle/")))
            .count()
    };
    assert_eq!(
        (keys("warm-takeover"), keys("volume-loss-control")),
        (11, 7)
    );
    assert_eq!(
        reasons(member(&mixed, "reasons")),
        ["block positions name ['held_capacity'], which no block contrast reads"]
    );
    for (name, pooled) in [
        ("two postures on two host sets", None),
        ("two postures, one on two host sets", Some("scan")),
    ] {
        let found = section(name);
        for posture in ["idle", "scan"] {
            let reason = format!(
                "warm-takeover/{posture}'s blocks run on 2 host sets, so its bounds would pool host strata"
            );
            for (key, entry) in entries(&found) {
                if key.starts_with(&format!("warm-takeover/{posture}/")) {
                    let holds = reasons(member(entry, "reasons")).contains(&reason);
                    assert_eq!(holds, pooled == Some(posture), "{name}: {key}");
                }
            }
        }
    }
    let h = u64::from(HORIZON);
    let clocks = section("one untrusted held-out block of one posture");
    let at = |key: &str| blocks(entry(&clocks, key));
    assert_eq!(at("warm-takeover/scan/rto"), [h, 3, h - 1]);
    assert_eq!(at("warm-takeover/scan/origin_demand"), [h, 3, h]);
    assert_eq!(at("warm-takeover/idle/rto"), [h, 3, h]);
}

#[test]
fn blocks_of_two_groups_interleaved_in_the_campaign_give_the_section_of_the_groups_apart() {
    let recorded = row("two postures");
    let apart = run(recorded).1.expect("the two postures are measured");
    let interleaved = run_with(recorded, &|part, _| {
        let Value::Object(object) = part else {
            panic!("the part is an object");
        };
        let Some(Value::Array(blocks)) = object.get_mut("blocks") else {
            panic!("the part holds blocks");
        };
        let (idle, scan) = blocks.split_at(27);
        *blocks = idle
            .iter()
            .zip(scan)
            .flat_map(|(idle, scan)| [idle.clone(), scan.clone()])
            .collect();
    })
    .1
    .expect("the interleaved postures are measured");
    assert_eq!(interleaved, apart);
    let h = u64::from(HORIZON);
    for posture in ["idle", "scan"] {
        let key = format!("warm-takeover/{posture}/rto");
        assert_eq!(blocks(entry(&interleaved.0, &key)), [h, 3, h], "{key}");
    }
}

#[test]
fn a_campaign_or_a_host_entry_off_its_shape_faults_with_the_library_s_sentence() {
    let taken = row("taken");
    let (frame, statistics, policy) = records();
    let seed = string(member(taken, "seed"));
    let place = Scratch::new("measure-hosts");
    let part = campaign(members(member(taken, "recipe")), &frame, &place);
    let hosts = hosts(member(taken, "hosts"));
    assert!(measure(&part, seed, &hosts, &frame, &statistics, &policy, true).is_ok());
    let mut text = hosts.clone();
    text.insert("h1", Value::String(Text::from("admitted")));
    let mut unclocked = hosts.clone();
    match unclocked.get_mut("h1") {
        Some(Value::Object(entry)) => {
            entry
                .remove("clock")
                .expect("the entry of h1 holds a clock");
        }
        other => panic!("the hosts hold an entry of h1, not {other:?}"),
    }
    for (sentence, part, hosts) in [
        ("the campaign is no object", &Value::Null, &hosts),
        ("the host's admission is no object", &part, &text),
        ("the host's admission holds no clock", &part, &unclocked),
    ] {
        let refusal =
            measure(part, seed, hosts, &frame, &statistics, &policy, true).expect_err(sentence);
        assert_eq!(refusal.kind(), Kind::Fault, "{sentence}");
        assert_eq!(refusal.sentence().to_string(), sentence);
    }
}

fn listed(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{} is listed: {error}", directory.display()))
        .map(|entry| entry.expect("an entry is read").file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn the_evidence_writer_refuses_a_name_that_is_no_single_file_name_and_writes_nothing() {
    let outer = Scratch::new("measure-names");
    let inner = Scratch::under(&outer.0, "inner");
    let before = (listed(&outer.0), listed(&inner.0));
    let absolute = outer.0.join("y").display().to_string();
    for name in ["../x", absolute.as_str(), "a/b", "..", ".", ""] {
        let written = catch_unwind(|| evidence(&inner.0, name, b"x"));
        assert!(written.is_err(), "{name:?} is refused");
        assert_eq!((listed(&outer.0), listed(&inner.0)), before, "{name:?}");
    }
    let reference = evidence(&inner.0, "x", b"x");
    assert_eq!(listed(&inner.0), [std::ffi::OsString::from("x")]);
    assert_eq!(
        member(members(&reference), "sha256"),
        &Value::String(Text::from(hexdigest(b"x")))
    );
}

#[test]
fn a_warm_block_of_a_part_without_a_contrast_panics_before_its_first_run_and_a_cold_one_builds() {
    let (frame, _, _) = records();
    let noise = valued("noise");
    for (class, cold) in [("warm-takeover", false), ("volume-loss-control", true)] {
        let place = Scratch::new("measure-no-contrast");
        let mut built = taken_comparison(&place, &frame, "revision");
        built
            .campaign_mut()
            .remove("contrast")
            .expect("the part holds a contrast");
        let added = catch_unwind(AssertUnwindSafe(|| {
            built.blocks("held-out", 1, &noise, class, "idle");
        }));
        assert_eq!(added.is_ok(), cold, "{class}");
        let runs = listed(&place.0)
            .iter()
            .filter(|name| name.to_string_lossy().starts_with("run-"))
            .count();
        assert_eq!(runs, if cold { 4 } else { 0 }, "{class}");
        let part = built.value();
        let added = items(member(members(&part), "blocks"));
        assert_eq!(added.len(), usize::from(cold), "{class}");
        if let Some(block) = added.first() {
            let first = &items(member(members(block), "positions"))[0];
            let outcomes = members(member(members(first), "outcomes"));
            assert!(outcomes.get("held_capacity").is_none(), "{class}");
        }
    }
}

#[test]
fn the_recipe_editor_reads_a_negative_index_and_a_key_of_any_code_points() {
    let points = "k".chars().map(u32::from).chain([0xDC80]);
    let surrogate =
        Text::from_code_points(points).expect("a lone surrogate is a code point of a text");
    let one = |n: u64| Value::Integer(json::Integer::from(n));
    let last = Value::Integer(json::Integer::from_digits(true, "1").expect("-1 is an integer"));
    let mut value = json::parse_unique(r#"{"blocks": [{"a": 1}, {"a": 2}]}"#).expect("JSON");
    edit(
        &mut value,
        "set",
        &[step("blocks"), last.clone(), step("a")],
        Some(&one(3)),
    );
    let key = Value::String(surrogate.clone());
    edit(
        &mut value,
        "set",
        std::slice::from_ref(&key),
        Some(&Value::Object(Object::new())),
    );
    edit(&mut value, "set", &[key.clone(), step("b")], Some(&one(4)));
    let edited = members(&value);
    assert_eq!(
        items(member(edited, "blocks"))[1],
        json::parse_unique(r#"{"a": 3}"#).expect("JSON")
    );
    let nested = members(
        edited
            .get_text(&surrogate)
            .expect("the key of a lone surrogate"),
    );
    assert_eq!(nested.get("b"), Some(&one(4)));
    edit(&mut value, "drop", &[key.clone(), step("b")], None);
    edit(&mut value, "drop", std::slice::from_ref(&key), None);
    edit(&mut value, "drop", &[step("blocks"), last], None);
    assert_eq!(
        value,
        json::parse_unique(r#"{"blocks": [{"a": 1}]}"#).expect("JSON")
    );
    let dropped = catch_unwind(|| {
        let mut value = Value::Object(Object::new());
        edit(&mut value, "drop", std::slice::from_ref(&key), None);
    });
    assert!(dropped.is_err(), "a drop of an absent key fails");
}
