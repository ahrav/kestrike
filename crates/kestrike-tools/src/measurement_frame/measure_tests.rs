use std::sync::LazyLock;

use super::measure;
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::Derived;
use crate::measurement_frame::measure_support::{
    Comparison, HORIZON, Valued, noise, regressing, scored,
};
use crate::measurement_frame::numbers_support::{Comparison as Arm, comparison, meets};
use crate::measurement_frame::records::RecordKind;
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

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

fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn word(value: &Value) -> &str {
    string(value).to_str().expect("a text of UTF-8")
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count of a u64"),
        other => panic!("a count, not {other:?}"),
    }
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

/// `unread` returns `sentence` through the first `"is unreadable: "`, inclusive, or the whole
/// sentence where it holds none. The runtime supplies the error text behind those words.
fn unread(sentence: &Text) -> String {
    let sentence = sentence.to_string();
    let reason = "is unreadable: ";
    sentence.find(reason).map_or(sentence.clone(), |at| {
        sentence[..at + reason.len()].to_owned()
    })
}

fn valued(name: &str) -> Valued {
    match name {
        "noise" => noise,
        "regressing" => regressing,
        other => panic!("a value function of the support, not {other}"),
    }
}

fn child<'a>(value: &'a mut Value, key: &Value) -> &'a mut Value {
    match (value, key) {
        (Value::Array(items), Value::Integer(at)) => {
            let at = usize::try_from(count(&Value::Integer(at.clone()))).expect("an index");
            &mut items[at]
        }
        (Value::Object(object), Value::String(name)) => object
            .get_mut(name.to_str().expect("a key of UTF-8"))
            .unwrap_or_else(|| panic!("the edited object holds {name}")),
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
            apply(child(value, &key), rest, act);
        }
    }
}

fn edit(value: &mut Value, op: &str, path: &[Value], argument: Option<&Value>) {
    apply(value, path, &mut |parent, key| match op {
        "set" => match (parent, key) {
            (Value::Object(object), Value::String(name)) => {
                object.insert(name.clone(), argument.expect("a value to set").clone());
            }
            (parent, key) => *child(parent, key) = argument.expect("a value to set").clone(),
        },
        "drop" => match (parent, key) {
            (Value::Object(object), Value::String(name)) => {
                object.remove(name.to_str().expect("a key of UTF-8"));
            }
            (Value::Array(items), key) => {
                items.remove(usize::try_from(count(key)).expect("an index"));
            }
            (parent, key) => panic!("no step {key:?} to drop from {parent:?}"),
        },
        "map" => {
            let slot = child(parent, key);
            let table = members(argument.expect("a table to map by"));
            *slot = table
                .get_text(string(slot))
                .unwrap_or_else(|| panic!("the table maps {slot:?}"))
                .clone();
        }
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
            valued(word(value)),
            word(class),
            word(posture),
        );
    }
    let mut value = built.value();
    for step in items(field("edits")) {
        let step = items(step);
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

fn run(row: &Object) -> (Text, Measured) {
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let policy = records.get(RecordKind::Policy).document();
    let mut statistics = records.get(RecordKind::Statistics).document().clone();
    match &mut statistics {
        Value::Object(record) => record.insert("comparison_strata", member(row, "strata").clone()),
        other => panic!("the statistics record is an object, not {other:?}"),
    }
    let place = Scratch::new("measure");
    let shown = shown(&place);
    let part = campaign(members(member(row, "recipe")), frame, &place);
    let written = json::dump(&replaced(&part, &shown, &Text::from(DIR)));
    assert_eq!(
        hexdigest(written.as_bytes()),
        word(member(row, "digest")),
        "the support builds the recorder's campaign for {:?}",
        member(row, "name")
    );
    let Value::Object(hosts) = replaced(member(row, "hosts"), &Text::from(DIR), &shown) else {
        panic!("the hosts are an object");
    };
    let seed = string(member(row, "seed"));
    (
        shown,
        measure(&part, seed, &hosts, frame, &statistics, policy),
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
            assert_eq!(unread(got), unread(expected), "{at}");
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
        let recorded_reasons: Vec<String> = items(recorded_reasons)
            .iter()
            .map(|r| unread(string(r)))
            .collect();
        let reasons: Vec<String> = reasons.iter().map(unread).collect();
        assert_eq!(reasons, recorded_reasons, "{at}: {name}");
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
    assert!(outcomes[0] > 30 && outcomes[1] == 2, "{outcomes:?}");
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
        assert_eq!(found, word(member(recorded, kind)), "{kind}");
    }
}

fn extra(name: &str, beside: &str) -> Vec<String> {
    let (with, without) = (section(name), section(beside));
    let (with, without) = (
        reasons(member(&with, "reasons")),
        reasons(member(&without, "reasons")),
    );
    assert!(
        without.iter().all(|reason| with.contains(reason)),
        "{name}: {with:?} holds {without:?}"
    );
    with.into_iter()
        .filter(|reason| !without.contains(reason))
        .collect()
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
            &[(&format!("held-out block 5 {stratum} run "), 1)],
        ),
        (
            "an absent evidence file",
            "taken",
            &[(&format!("held-out block 0 {stratum} run "), 1)],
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
                (&format!("held-out block 7 {stratum} run "), 1),
                (&format!("pilot block 0 {stratum} run "), 1),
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
            "an undeclared level, clean",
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
    ];
    for &(name, beside, expected) in cases {
        let found = extra(name, beside);
        let mut left = found.clone();
        for &(words, times) in expected {
            let matched = left.iter().filter(|reason| reason.contains(words)).count();
            assert_eq!(matched, times, "{name}: {words} in {found:?}");
            left.retain(|reason| !reason.contains(words));
        }
        assert!(left.is_empty(), "{name}: no further reason, not {left:?}");
        let taken = reasons(member(&section(beside), "reasons"));
        for &(words, _) in expected {
            assert!(
                !taken.iter().any(|reason| reason.contains(words)),
                "{beside}: no reason of {words}"
            );
        }
    }
}

fn shares(name: &str, reason: &str) -> bool {
    let section = section(name);
    let found: Vec<bool> = entries(&section)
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
    for (name, beside, reason) in cases {
        assert!(shares(name, &reason), "{name}: {reason}");
        assert!(!shares(beside, &reason), "{beside}: {reason}");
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
    let (degraded, trusted) = (
        section("a degraded block"),
        section("blocks on a trusted second host"),
    );
    let full = [u64::from(HORIZON), 3, u64::from(HORIZON)];
    let timed = "warm-takeover/idle/rto";
    assert_eq!(blocks(entry(&trusted, timed)), full);
    assert_eq!(blocks(entry(&degraded, timed)), [0; 3]);
    let untimed = "warm-takeover/idle/origin_demand";
    assert_eq!(blocks(entry(&trusted, untimed)), full);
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
    assert_eq!(section("no blocks key"), section("an empty list of blocks"));
    assert!(entries(&section("no blocks key")).is_empty());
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
    let recipe = members(member(taken, "recipe"));
    let (records, _) = scored(None, &["warm-takeover/idle"]);
    let frame = records.get(RecordKind::Frame).document();
    let place = Scratch::new("measure-full");
    let shown = shown(&place);
    let mut built = Comparison::new(
        &place.0,
        frame,
        string(member(recipe, "seed")),
        "revision",
        member(recipe, "revision").clone(),
        Some(member(recipe, "baseline").clone()),
    );
    built.full(noise, "warm-takeover", "idle");
    let written = json::dump(&replaced(&built.value(), &shown, &Text::from(DIR)));
    assert_eq!(hexdigest(written.as_bytes()), word(member(taken, "digest")));
}
