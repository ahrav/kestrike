//! Each expected value is the script's rule function on the same evidence under Python 3.9.25, written
//! as Python's `repr` of its `(result, detail, guardrail met)`.

use super::{
    no_origin_before_hit, no_replacement_receipt, no_volume_created, origin_load, origin_rates,
    standby_again, witness_first_hit,
};
use crate::decimal::Decimal;
use crate::gameday::constants::{MAX_INTERVALS, WRITTEN_GUARDRAILS};
use crate::gameday::facts::{Facts, Observed, RuleResult, Word, reading};
use crate::gameday::test_support::{Edit, Fixture, budgets, held, object, tree, value};
use crate::gameday::window_controls::{
    FLOOD, FLOOD_FIRST, FLOOD_LAST, K1_GONE, K3_UNHIT, controls,
};
use crate::gameday::{FILE_LIMIT, FleetBounds, check_package, exact};
use crate::json::Value;
use crate::python::repr;
use crate::text::Text;

type Rule = fn(&Observed<'_>, &Facts) -> RuleResult;

const RULES: [(&str, Rule); 6] = [
    ("no-volume-created", no_volume_created),
    ("standby-again", standby_again),
    ("origin-load", origin_load),
    ("witness-first-hit", witness_first_hit),
    ("no-origin-before-hit", no_origin_before_hit),
    ("no-replacement-receipt", no_replacement_receipt),
];

fn rule(name: &str) -> Rule {
    let found = RULES.iter().find(|(rule, _)| *rule == name);
    found.unwrap_or_else(|| panic!("no rule {name}")).1
}

/// Python's `repr` of a rule's `(result, detail, guardrail met)`.
fn said((word, detail, met): RuleResult) -> String {
    let detail = repr(&Value::Array(
        detail.into_iter().map(Value::String).collect(),
    ));
    let met = if met { "True" } else { "False" };
    format!("({}, {detail}, {met})", Text::from(word.as_str()).repr())
}

/// `graded` is what each rule of `rules` gives on the held fixture under `edits`, read under the
/// committed catalog's budgets with both GD-2 values null, so the package's working values bound the
/// rules.
fn graded(label: &str, edits: &[Edit], rules: &[&str]) -> Vec<String> {
    let evidence = Fixture::with(edits)
        .load()
        .unwrap_or_else(|refusal| panic!("{label}: the copy loads: {refusal}"));
    let nulls = [
        ("re-enrollment-drain:value", Some("null")),
        ("origin-load:value", Some("null")),
    ];
    let read = reading(&evidence, &budgets(&nulls))
        .unwrap_or_else(|refusal| panic!("{label}: the copy reads: {refusal}"));
    let graded = |name: &&str| said(rule(name)(read.observed(), read.facts()));
    rules.iter().map(graded).collect()
}

fn check(label: &str, edits: &[Edit], expected: &[(&str, &str)]) {
    let rules: Vec<&str> = expected.iter().map(|(rule, _)| *rule).collect();
    for ((rule, expected), found) in expected.iter().zip(graded(label, edits, &rules)) {
        assert_eq!(found, *expected, "{label}: {rule}");
    }
}
const HELD: [(&str, &str); 6] = [
    (
        "no-volume-created",
        r#"('held', ['the provider lists no volume created and no CreateVolume by the reconciler principal in the run window'], False)"#,
    ),
    (
        "standby-again",
        r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#,
    ),
    (
        "origin-load",
        r#"('held', ["each interval from 112 stays within 1 requests/s above the baseline's 11 requests in 100 s"], False)"#,
    ),
    (
        "witness-first-hit",
        r#"('held', ['each witness key is first hit on its successor with its pinned digest'], False)"#,
    ),
    (
        "no-origin-before-hit",
        r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#,
    ),
    (
        "no-replacement-receipt",
        r#"('held', ['no replacement receipt by the reconciler principal in the run window'], False)"#,
    ),
];

const DISPROVEN: [(&str, &str); 16] = [
    (
        "no-volume-created: reconciler call",
        r#"('disproven', ['CreateVolume by reconciler at 200'], True)"#,
    ),
    (
        "no-volume-created: volume listed",
        r#"('disproven', ['volume vol-x created at 200'], False)"#,
    ),
    (
        "standby-again: no standby",
        r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]'], True)"#,
    ),
    (
        "standby-again: owner as standby",
        r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]'], True)"#,
    ),
    (
        "standby-again: target as standby",
        r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#,
    ),
    (
        "origin-load: flood",
        r#"('disproven', ["[190, 220) holds 101 origin requests in 30 s against the baseline's 11 in 100 s"], True)"#,
    ),
    (
        "origin-load: first interval",
        r#"('disproven', ["[112, 160) holds 155 origin requests in 48 s against the baseline's 11 in 100 s"], True)"#,
    ),
    (
        "origin-load: last interval",
        r#"('disproven', ["[370, 400) holds 102 origin requests in 30 s against the baseline's 11 in 100 s"], True)"#,
    ),
    (
        "witness-first-hit: host",
        r#"('disproven', ['img/k3 is first hit at 142 on h3 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4, not on h2 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'], False)"#,
    ),
    (
        "witness-first-hit: bytes",
        r#"('disproven', ['img/k3 is first hit at 142 on h2 with d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa, not on h2 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'], False)"#,
    ),
    (
        "witness-first-hit: never hit",
        r#"('disproven', ['img/k3 is requested and never hit before the end of observation'], False)"#,
    ),
    (
        "witness-first-hit: hit after the window",
        r#"('disproven', ['img/k3 is requested and never hit before the end of observation'], False)"#,
    ),
    (
        "witness-first-hit: hit before the takeover",
        r#"('disproven', ["img/k1 is first hit at 113, before its shard's takeover write"], False)"#,
    ),
    (
        "no-origin-before-hit: origin request",
        r#"('disproven', ['img/k2 is requested from the origin at 120, before its first hit'], False)"#,
    ),
    (
        "no-replacement-receipt: receipt",
        r#"('disproven', ['a replacement receipt of s2 by reconciler at 200'], True)"#,
    ),
    (
        "no-replacement-receipt: last interval",
        r#"('disproven', ['a replacement receipt of s2 by reconciler at 380'], True)"#,
    ),
];

#[test]
fn each_rule_holds_on_the_held_fixture() {
    check("the held fixture", &[], &HELD);
}

#[test]
fn each_control_reads_disproven_with_the_judges_detail_and_leaves_the_other_rules_held() {
    let controls = controls();
    assert_eq!(controls.len(), DISPROVEN.len());
    for (control, (label, disproven)) in controls.iter().zip(DISPROVEN) {
        assert_eq!(format!("{}: {}", control.rule, control.name), label);
        let expected: Vec<(&str, &str)> = HELD
            .iter()
            .map(|&(rule, held)| {
                (
                    rule,
                    if rule == control.rule {
                        disproven
                    } else {
                        held
                    },
                )
            })
            .collect();
        check(label, &control.edits, &expected);
        let met = disproven.ends_with("True)");
        assert_eq!(met, control.guardrail.is_some(), "{label}: the guardrail");
        if let Some(guardrail) = control.guardrail {
            // The catalog's GD-2 guardrail each rule's condition meets.
            let written = match control.rule {
                "no-volume-created" => WRITTEN_GUARDRAILS[1],
                "no-replacement-receipt" => WRITTEN_GUARDRAILS[2],
                "origin-load" => WRITTEN_GUARDRAILS[5],
                "standby-again" => WRITTEN_GUARDRAILS[6],
                other => panic!("{label}: {other} meets no guardrail"),
            };
            assert_eq!(guardrail, written, "{label}");
        }
    }
}

/// The clock error of every writer is one second.
const ERROR: Edit = Edit::Set("package.json", "clock_error_seconds", "1");
/// The stopped report leaves the evidence, so the facts hold no stop.
const NO_STOP: Edit = Edit::Remove("injection/stopped.json", "");
/// Shard s4, which the target stood by for, names the target as its standby at 180, so no version of s4
/// names an enrolled standby and its drain, from the stop at 112 to 232, holds no mark.
const TARGET_S4: Edit = Edit::Set("records/s4.jsonl", "1:standby", r#""h1""#);
/// Shard s1 keeps its version at 50 alone, so the target's shard s1 has no takeover write.
const NO_WRITE_S1: [Edit; 2] = [
    Edit::Remove("records/s1.jsonl", "2"),
    Edit::Remove("records/s1.jsonl", "1"),
];

struct State {
    label: &'static str,
    edits: Vec<Edit>,
    said: &'static [(&'static str, &'static str)],
}

fn state(
    label: &'static str,
    edits: Vec<Edit>,
    said: &'static [(&'static str, &'static str)],
) -> State {
    State { label, edits, said }
}

/// The drain's states at each end within and past the clock error, the origin load with no stop and with
/// a stop in the last interval, and the first hit and the origin requests about the clock error of the
/// stop, the takeover write and the first hit, with observation ending at the run window's end or on the
/// restoration.
fn states() -> Vec<State> {
    vec![
        state(
            "a null drain budget",
            vec![Edit::Remove("package.json", "working_budgets:re-enrollment-drain")],
            &[
                ("standby-again", r#"('unobserved', ['the re-enrollment drain has neither a catalog value nor a working value'], False)"#),
            ],
        ),
        state(
            "a null origin-load budget",
            vec![Edit::Remove("package.json", "working_budgets:origin-load")],
            &[
                ("origin-load", r#"('unobserved', ['the origin-load budget has neither a catalog value nor a working value'], False)"#),
            ],
        ),
        state(
            "an owned shard with no takeover write",
            NO_WRITE_S1.to_vec(),
            &[
                ("standby-again", r#"('unobserved', ['owned shard s1 has no takeover write in the run window, so its drain does not start'], False)"#),
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 140, before its shard's takeover write"], False)"#),
            ],
        ),
        state(
            "an enrollment within the clock error of the drain's end",
            vec![ERROR, Edit::Set("records/s4.jsonl", "1:time", "232.5")],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "an enrollment past the clock error of the drain's end",
            vec![ERROR, Edit::Set("records/s4.jsonl", "1:time", "233.5")],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "a drain open at the end of observation",
            vec![TARGET_S4, Edit::Set("package.json", "working_budgets:re-enrollment-drain", "300")],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 412], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a drain within the clock error of a restored end",
            vec![ERROR, TARGET_S4, Edit::Set("injection/restoration.json", "time", "234")],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 233'], False)"#),
            ],
        ),
        state(
            "a drain past the clock error of a restored end",
            vec![ERROR, TARGET_S4, Edit::Set("injection/restoration.json", "time", "235")],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "a blocker at the clock error before the drain",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 111, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a blocker at the clock error after the drain's start",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 113, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a blocker at the clock error before the drain's end",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 231, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a blocker at the clock error after the drain",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 233, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a blocker past the clock error after the drain's start",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 113.5, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "a blocker past the clock error before the drain",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 110.5, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "a blocker of an owned shard before its takeover write",
            vec![Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 118, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]'], True)"#),
            ],
        ),
        state(
            "a blocker of an owned shard after its takeover write",
            vec![Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 126, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "an enrollment inside the drain by the takeover write's clock alone",
            vec![Edit::Set("records/s1.jsonl", "2:time", "240")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "an enrollment at the drain's end by the takeover write's clock",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:time", "245")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "an enrollment past the drain's end by the takeover write's clock",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:time", "245.5")],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]'], True)"#),
            ],
        ),
        state(
            "a takeover write before the stop and an enrollment within the clock error of the stop",
            vec![ERROR, Edit::Set("records/s1.jsonl", "1:time", "108"), Edit::Set("records/s1.jsonl", "2:time", "112.5")],
            &[
                ("standby-again", r#"('unobserved', ['s1 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "an enrollment of a stood-by shard before the stop",
            vec![TARGET_S4, Edit::Insert("records/s4.jsonl", "", 1, r#"{"time": 108, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "an enrollment of a stood-by shard within the clock error of the stop",
            vec![ERROR, TARGET_S4, Edit::Insert("records/s4.jsonl", "", 1, r#"{"time": 111.5, "owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a drain ending within the clock error of the run window's end",
            vec![ERROR, TARGET_S4, Edit::Set("package.json", "working_budgets:re-enrollment-drain", "287.5")],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 399.5]'], True)"#),
            ],
        ),
        state(
            "an enrollment at the takeover write",
            vec![Edit::Set("records/s1.jsonl", "1:standby", r#""h4""#), Edit::Set("records/s1.jsonl", "2:standby", "null")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "no stop and a null drain budget",
            vec![NO_STOP, Edit::Remove("package.json", "working_budgets:re-enrollment-drain")],
            &[
                ("standby-again", r#"('unobserved', ['the re-enrollment drain has neither a catalog value nor a working value'], False)"#),
            ],
        ),
        state(
            "no stop and no origin request of a requested key",
            vec![NO_STOP, Edit::Remove("origin.jsonl", "14"), Edit::Remove("origin.jsonl", "2")],
            &[
                ("no-origin-before-hit", r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#),
            ],
        ),
        state(
            "an enrollment within the clock error of the drain's end by the takeover write's clock",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:time", "244.5")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "a blocker of an owned shard within the clock error of its takeover write",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 113.5, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]'], True)"#),
            ],
        ),
        state(
            "a blocker of an owned shard past the clock error after its takeover write",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 126.5, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "no stop",
            vec![NO_STOP],
            &[
                ("no-volume-created", r#"('held', ['the provider lists no volume created and no CreateVolume by the reconciler principal in the run window'], False)"#),
                ("origin-load", r#"('held', ["each interval from 100 stays within 1 requests/s above the baseline's 11 requests in 100 s"], False)"#),
                ("witness-first-hit", r#"('held', ['each witness key is first hit on its successor with its pinned digest'], False)"#),
                ("no-replacement-receipt", r#"('held', ['no replacement receipt by the reconciler principal in the run window'], False)"#),
            ],
        ),
        state(
            "no stop and a flood in the first interval",
            vec![NO_STOP, Edit::Set("origin.jsonl", "", FLOOD_FIRST.as_str())],
            &[
                ("origin-load", r#"('disproven', ["[100, 130) holds 122 origin requests in 30 s against the baseline's 11 in 100 s", "[130, 160) holds 82 origin requests in 30 s against the baseline's 11 in 100 s"], True)"#),
            ],
        ),
        state(
            "a stop in the last interval",
            vec![Edit::Set("injection/stopped.json", "time", "380"), Edit::Set("origin.jsonl", "", FLOOD_LAST.as_str())],
            &[
                ("origin-load", r#"('disproven', ["[380, 400) holds 61 origin requests in 20 s against the baseline's 11 in 100 s"], True)"#),
            ],
        ),
        state(
            "a first hit at the clock error before the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 124, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ["img/k1 is first hit within the clock error of its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#),
            ],
        ),
        state(
            "a first hit at the clock error after the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 126, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ["img/k1 is first hit within the clock error of its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#),
            ],
        ),
        state(
            "a first hit past the clock error before the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 123.5, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 123.5, before its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#),
            ],
        ),
        state(
            "a key never hit",
            [&K3_UNHIT[..], &[Edit::Insert("origin.jsonl", "", 20, r#"{"time": 250, "key": "img/k3"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k3 is requested and never hit before the end of observation'], False)"#),
                ("no-origin-before-hit", r#"('disproven', ['img/k3 is requested from the origin at 250, before its first hit'], False)"#),
            ],
        ),
        state(
            "a key never hit under restored",
            [&K3_UNHIT[..], &[Edit::Insert("origin.jsonl", "", 20, r#"{"time": 250, "key": "img/k3"}"#), Edit::Set("injection/restoration.json", "time", "390")][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ['img/k3 is requested and never hit before the end of observation'], False)"#),
                ("no-origin-before-hit", r#"('disproven', ['img/k3 is requested from the origin at 250, before its first hit'], False)"#),
            ],
        ),
        state(
            "a shard with no takeover write under restored",
            [&NO_WRITE_S1[..], &[Edit::Set("injection/restoration.json", "time", "390")][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 140, before its shard's takeover write"], False)"#),
            ],
        ),
        state(
            "a first hit within the clock error of a restored end with no takeover write",
            [&[ERROR][..], &NO_WRITE_S1[..], &[Edit::Set("injection/restoration.json", "time", "141.5")][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ['witness key img/k3 is never requested', 'img/k2 is requested and never hit before the end of observation', "img/k1 is first hit within the clock error of its shard's takeover write"], False)"#),
            ],
        ),
        state(
            "an origin request within the clock error of a restored end before any hit",
            [&[ERROR][..], &K3_UNHIT[..], &[Edit::Insert("origin.jsonl", "", 20, r#"{"time": 249.5, "key": "img/k3"}"#), Edit::Set("injection/restoration.json", "time", "251")][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ['img/k3 is requested and never hit before the end of observation'], False)"#),
                ("no-origin-before-hit", r#"('unobserved', ['img/k3 is requested and never hit before the end of observation', 'img/k3 is requested from the origin at 249.5, within the clock error of the stop or its first hit'], False)"#),
            ],
        ),
        state(
            "a first hit at its shard's takeover write",
            [&K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 125, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('held', ['each witness key is first hit on its successor with its pinned digest'], False)"#),
            ],
        ),
        state(
            "an origin request at the stop",
            vec![Edit::Insert("origin.jsonl", "", 12, r#"{"time": 112, "key": "img/k2"}"#)],
            &[
                ("no-origin-before-hit", r#"('disproven', ['img/k2 is requested from the origin at 112, before its first hit'], False)"#),
            ],
        ),
        state(
            "an origin request at its key's first hit",
            vec![Edit::Insert("origin.jsonl", "", 13, r#"{"time": 141, "key": "img/k2"}"#)],
            &[
                ("no-origin-before-hit", r#"('held', ['no witness key is requested from the origin between the stop and its first hit'], False)"#),
            ],
        ),
        state(
            "an origin request between another key's first hit and its own",
            vec![Edit::Insert("origin.jsonl", "", 13, r#"{"time": 140.5, "key": "img/k2"}"#)],
            &[
                ("no-origin-before-hit", r#"('disproven', ['img/k2 is requested from the origin at 140.5, before its first hit'], False)"#),
            ],
        ),
        state(
            "an origin request within the clock error of the first hit",
            vec![ERROR, Edit::Insert("origin.jsonl", "", 13, r#"{"time": 141.5, "key": "img/k2"}"#)],
            &[
                ("no-origin-before-hit", r#"('unobserved', ['img/k2 is requested from the origin at 141.5, within the clock error of the stop or its first hit'], False)"#),
            ],
        ),
        state(
            "an origin request within the clock error of the stop",
            vec![ERROR, Edit::Insert("origin.jsonl", "", 12, r#"{"time": 111, "key": "img/k1"}"#)],
            &[
                ("no-origin-before-hit", r#"('unobserved', ['img/k1 is requested from the origin at 111, within the clock error of the stop or its first hit'], False)"#),
            ],
        ),
        state(
            "a first hit within the clock error of the takeover write on another host",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h3", "time": 124, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k1 is first hit at 124 on h3 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a, not on h2 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'], False)"#),
            ],
        ),
        state(
            "a first hit within the clock error of the takeover write with another digest",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 124, "outcome": "hit", "sha256": "d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k1 is first hit at 124 on h2 with d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa, not on h2 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'], False)"#),
            ],
        ),
        state(
            "an origin request before a first hit within the clock error of the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 124, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#), Edit::Insert("origin.jsonl", "", 12, r#"{"time": 118, "key": "img/k1"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ["img/k1 is first hit within the clock error of its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('disproven', ['img/k1 is requested from the origin at 118, before its first hit'], False)"#),
            ],
        ),
        state(
            "another principal's CreateVolume inside the run window",
            vec![Edit::Insert("provider.jsonl", "", 3, r#"{"event": "CreateVolume", "principal": "operator", "time": 200}"#)],
            &[
                ("no-volume-created", r#"('held', ['the provider lists no volume created and no CreateVolume by the reconciler principal in the run window'], False)"#),
            ],
        ),
        state(
            "a key never requested with observation to the run window's end",
            vec![Edit::Remove("witness.jsonl", "3")],
            &[
                ("witness-first-hit", r#"('unobserved', ['witness key img/k3 is never requested'], False)"#),
                ("no-origin-before-hit", r#"('unobserved', ['witness key img/k3 is never requested'], False)"#),
            ],
        ),
        state(
            "a first hit within the clock error of the run window's end with no takeover write",
            [&[ERROR][..], &NO_WRITE_S1[..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 3, r#"{"key": "img/k1", "host": "h2", "time": 399.5, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 399.5, before its shard's takeover write"], False)"#),
            ],
        ),
        state(
            "an origin request within the clock error of the run window's end for a key never hit",
            [&[ERROR][..], &K3_UNHIT[..], &[Edit::Insert("origin.jsonl", "", 27, r#"{"time": 399.5, "key": "img/k3"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k3 is requested and never hit before the end of observation'], False)"#),
                ("no-origin-before-hit", r#"('disproven', ['img/k3 is requested from the origin at 399.5, before its first hit'], False)"#),
            ],
        ),
        state(
            "a blocker past the clock error after the drain",
            vec![ERROR, TARGET_S4, Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s4", "time": 233.5, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "a reconciler call ahead of a listed volume",
            vec![Edit::Insert("provider.jsonl", "", 3, r#"{"event": "CreateVolume", "principal": "reconciler", "time": 200}"#), Edit::Insert("provider.jsonl", "", 4, r#"{"event": "volume", "volume": "vol-x", "time": 250}"#)],
            &[
                ("no-volume-created", r#"('disproven', ['volume vol-x created at 250', 'CreateVolume by reconciler at 200'], True)"#),
            ],
        ),
        state(
            "an owned shard and a stood-by shard both late",
            vec![Edit::Set("records/s1.jsonl", "2:standby", "null"), TARGET_S4],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]', 's4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "two wrong first hits, one before its shard's takeover write",
            [&K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 0, r#"{"key": "img/k1", "host": "h3", "time": 113, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#), Edit::Set("witness.jsonl", "3:host", r#""h3""#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k1 is first hit at 113 on h3 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a, not on h2 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a', 'img/k3 is first hit at 142 on h3 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4, not on h2 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'], False)"#),
            ],
        ),
        state(
            "two origin requests before their keys' first hits",
            vec![Edit::Insert("origin.jsonl", "", 12, r#"{"time": 120, "key": "img/k2"}"#), Edit::Insert("origin.jsonl", "", 14, r#"{"time": 130, "key": "img/k1"}"#)],
            &[
                ("no-origin-before-hit", r#"('disproven', ['img/k2 is requested from the origin at 120, before its first hit', 'img/k1 is requested from the origin at 130, before its first hit'], False)"#),
            ],
        ),
        state(
            "two replacement receipts",
            vec![Edit::Insert("records/receipts.jsonl", "", 2, r#"{"time": 200, "shard": "s2", "principal": "reconciler"}"#), Edit::Insert("records/receipts.jsonl", "", 3, r#"{"time": 380, "shard": "s3", "principal": "reconciler"}"#)],
            &[
                ("no-replacement-receipt", r#"('disproven', ['a replacement receipt of s2 by reconciler at 200', 'a replacement receipt of s3 by reconciler at 380'], True)"#),
            ],
        ),
        state(
            "a replacement receipt at a whole-valued float time",
            vec![Edit::Insert("records/receipts.jsonl", "", 2, r#"{"time": 200.0, "shard": "s2", "principal": "reconciler"}"#)],
            &[
                ("no-replacement-receipt", r#"('disproven', ['a replacement receipt of s2 by reconciler at 200.0'], True)"#),
            ],
        ),
    ]
}

#[test]
fn each_state_of_the_windows_reads_as_the_judge_reads_it() {
    for state in states() {
        check(state.label, &state.edits, state.said);
    }
}

#[test]
#[should_panic(expected = "a drain that starts reads the stop the facts hold")]
fn the_drain_of_a_shard_reads_the_stop() {
    graded("no stop", &[NO_STOP], &["standby-again"]);
}

#[test]
#[should_panic(expected = "an origin row of a requested key reads the stop the facts hold")]
fn an_origin_row_of_a_requested_key_reads_the_stop() {
    graded("no stop", &[NO_STOP], &["no-origin-before-hit"]);
}

/// The held fixture as a simulation package that names the observation `name` outside its world and
/// leaves out its file `rel`.
fn outside(name: &'static str, rel: &'static str) -> [Edit; 3] {
    let named = match name {
        "provider" => r#"{"provider": "the simulated world runs no provider"}"#,
        "re-enrollment" => r#"{"re-enrollment": "the simulated world runs no re-enrollment"}"#,
        _ => r#"{"origin": "the simulated world runs no origin"}"#,
    };
    [
        Edit::Set("package.json", "kind", r#""simulation""#),
        Edit::Set("package.json", "outside", named),
        Edit::Remove(rel, ""),
    ]
}

#[test]
#[should_panic(expected = "the cut evidence holds no provider.jsonl")]
fn the_provider_rule_reads_the_provider_rows() {
    let edits = outside("provider", "provider.jsonl");
    graded("no provider", &edits, &["no-volume-created"]);
}

#[test]
#[should_panic(expected = "the cut evidence holds no blockers.jsonl")]
fn a_drain_that_starts_reads_the_blockers() {
    let edits = outside("re-enrollment", "blockers.jsonl");
    graded("no blockers", &edits, &["standby-again"]);
}

#[test]
#[should_panic(expected = "the cut evidence holds no origin.jsonl")]
fn the_origin_load_reads_the_origin_rows() {
    let edits = outside("origin", "origin.jsonl");
    graded("no origin", &edits, &["origin-load"]);
}

#[test]
#[should_panic(expected = "the cut evidence holds no origin.jsonl")]
fn the_origin_before_a_hit_reads_the_origin_rows() {
    let edits = outside("origin", "origin.jsonl");
    graded("no origin", &edits, &["no-origin-before-hit"]);
}

/// With no stop the reach is unmet, and a requested witness key of shard s4, which the target stood by
/// for, reaches the rule.
#[test]
#[should_panic(expected = "a requested witness key names a shard the target owned")]
fn a_requested_witness_key_reads_its_shards_takeover_write() {
    let edits = [
        NO_STOP,
        Edit::Insert(
            "package.json",
            "witness",
            3,
            r#"{"key": "img/k4", "shard": "s4", "sha256": "d9298a10d1b0735837dc4bd85dac641b0f3cef27a47e5d53a54f2f3f5b2fcffa"}"#,
        ),
        Edit::Insert(
            "witness.jsonl",
            "",
            4,
            r#"{"key": "img/k4", "host": "h2", "time": 200, "outcome": "miss", "sha256": null}"#,
        ),
    ];
    graded("a key of s4", &edits, &["witness-first-hit"]);
}

fn window(start: &str, end: &str) -> Value {
    value(&format!(r#"{{"start": {start}, "end": {end}}}"#))
}

fn origin_rows(times: &[&str]) -> Vec<Value> {
    let row = |(i, t): (usize, &&str)| value(&format!(r#"{{"time": {t}, "key": "k{i}"}}"#));
    times.iter().enumerate().map(row).collect()
}

/// `origin_rates` over hand-made windows, an interval and origin rows at `times`, under a bound of 1.
fn rates(
    base: &Value,
    run: &Value,
    interval: &str,
    times: &[&str],
    stop: Option<&str>,
    error: &str,
) -> RuleResult {
    let stop = stop.map(value);
    let error = exact(&value(error)).expect("a clock error is a number");
    let rows = origin_rows(times);
    origin_rates(
        base,
        run,
        &value(interval),
        &rows,
        &value("1"),
        stop.as_ref(),
        &error,
    )
}

#[test]
fn an_undecided_row_counts_apart_in_the_first_graded_interval() {
    // From the stop at 15 the interval [10, 20) folds into [15, 30); the rows at 14.5 and 16 lie within
    // the clock error of the stop, and the row at 13 surely precedes it.
    let mut times = vec!["13", "14.5"];
    let sure: Vec<String> = (16..30).map(|t| t.to_string()).collect();
    times.extend(sure.iter().map(String::as_str));
    times.extend(["29.5", "35"]);
    let found = rates(
        &window("0", "10"),
        &window("10", "40"),
        "10",
        &times,
        Some("15"),
        "1",
    );
    assert_eq!(
        said(found),
        r#"('unobserved', ["[15, 30) holds 14 origin requests in 15 s, 2 more within the clock error of the stop, against the baseline's 0 in 10 s"], False)"#
    );
    // Before the run window's start, a row within the clock error of the stop joins the first interval.
    let mut times = vec!["9.5"];
    let sure: Vec<String> = (11..20).map(|t| t.to_string()).collect();
    times.extend(sure.iter().map(String::as_str));
    times.extend(["19.25", "19.5"]);
    let found = rates(
        &window("0", "10"),
        &window("10", "40"),
        "10",
        &times,
        Some("10"),
        "1",
    );
    assert_eq!(
        said(found),
        r#"('unobserved', ["[10, 20) holds 10 origin requests in 10 s, 2 more within the clock error of the stop, against the baseline's 1 in 10 s"], False)"#
    );
}

#[test]
fn an_interval_index_past_three_hundred_digits_is_graded_exactly() {
    // The row at 1e10 falls in interval 10 ** 310 of 1e-300 seconds.
    let found = rates(
        &window("0", "1"),
        &window("0", "20000000000"),
        "1e-300",
        &["10000000000"],
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('disproven', ["[10000000000, 10000000000.0) holds 1 origin requests in 1e-300 s against the baseline's 0 in 1 s"], True)"#
    );
}

#[test]
fn a_rate_at_the_bound_exactly_stays_within_it() {
    // 11 / 10 - 1 / 10 is 1 exactly, where the doubles give 1.0000000000000002.
    let mut times = vec!["5"];
    let run: Vec<String> = (10..20).map(|t| t.to_string()).collect();
    times.extend(run.iter().map(String::as_str));
    times.push("19.5");
    let found = rates(
        &window("0", "10"),
        &window("10", "40"),
        "10",
        &times,
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 10 stays within 1 requests/s above the baseline's 1 requests in 10 s"], False)"#
    );
    // 11 / 1 - 3 / 0.3 is 1 exactly; in doubles both the rate and the multiplied form read over it.
    let times = [
        "0.1", "0.2", "0.3", "0.5", "0.55", "0.6", "0.65", "0.7", "0.75", "0.8", "0.85", "0.9",
        "0.95", "1.0",
    ];
    let found = rates(
        &window("0.1", "0.4"),
        &window("0.4", "3.4"),
        "1",
        &times,
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 0.4 stays within 1 requests/s above the baseline's 3 requests in 0.3 s"], False)"#
    );
}

/// The rows at `whole` and each of `more`, as the texts of their times.
fn times_of(whole: std::ops::Range<u32>, more: &[&str]) -> Vec<String> {
    let mut times: Vec<String> = whole.map(|t| t.to_string()).collect();
    times.extend(more.iter().map(|t| t.to_string()));
    times
}

#[test]
fn the_stop_folds_its_cut_interval_into_the_next_unless_it_stands_on_an_edge_or_in_the_last() {
    let (base, run) = (window("0", "10"), window("10", "40"));
    let graded = |times: &[String], stop: &str| {
        let times: Vec<&str> = times.iter().map(String::as_str).collect();
        said(rates(&base, &run, "10", &times, Some(stop), "0"))
    };
    // A stop on the edge at 20 cuts no interval: [20, 30) is graded alone.
    assert_eq!(
        graded(&times_of(20..30, &["29.5"]), "20"),
        r#"('disproven', ["[20, 30) holds 11 origin requests in 10 s against the baseline's 0 in 10 s"], True)"#
    );
    // A stop at 25 inside the next-to-last interval folds [25, 30) into [25, 40).
    assert_eq!(
        graded(&times_of(25..30, &["29.5"]), "25"),
        r#"('held', ["each interval from 25 stays within 1 requests/s above the baseline's 0 requests in 10 s"], False)"#
    );
    // A stop at 5, before the run window's start, grades from the start.
    assert_eq!(
        graded(&times_of(10..20, &["19.5"]), "5"),
        r#"('disproven', ["[10, 20) holds 11 origin requests in 10 s against the baseline's 0 in 10 s"], True)"#
    );
}

#[test]
fn a_rate_one_request_over_the_bound_is_a_finding_against_a_baseline_of_another_length() {
    // 3 / 1 - 2 / 2 is 2, over the bound; 2 / 1 - 2 / 2 is 1, at it.
    let (base, run) = (window("0", "2"), window("2", "4"));
    let found = rates(&base, &run, "1", &["0", "1", "2", "2.25", "2.5"], None, "0");
    assert_eq!(
        said(found),
        r#"('disproven', ["[2, 3) holds 3 origin requests in 1 s against the baseline's 2 in 2 s"], True)"#
    );
    let found = rates(&base, &run, "1", &["0", "1", "2", "2.5"], None, "0");
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 2 stays within 1 requests/s above the baseline's 2 requests in 2 s"], False)"#
    );
    // 11 / 10 - 1 / 10.000000000000002 is over 1 by about 2e-17, where both the doubles' rate form and
    // their multiplied form read it at the bound.
    let times = times_of(20..30, &["29.5"]);
    let mut all = vec!["5"];
    all.extend(times.iter().map(String::as_str));
    let found = rates(
        &window("0", "10.000000000000002"),
        &window("20", "50"),
        "10",
        &all,
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('disproven', ["[20, 30) holds 11 origin requests in 10 s against the baseline's 1 in 10.000000000000002 s"], True)"#
    );
}

#[test]
fn the_origin_rule_compares_rates_exactly_whatever_their_size() {
    let judged_origin = |base: &Value, run: &Value, interval: &str, times: &[&str]| {
        rates(base, run, interval, times, Some("1e-310"), "0")
    };
    let (base, run) = (window("0", "1e-310"), window("1e-310", "3e-310"));
    let (result, detail, met) =
        judged_origin(&base, &run, "1e-310", &["0.0", "1e-310", "1.5e-310"]);
    assert_eq!((result, met), (Word::Disproven, true));
    assert!(
        detail.iter().all(|text| !text.contains(&Text::from("inf"))),
        "{detail:?}"
    );
    assert_eq!(
        said((result, detail, met)),
        r#"('disproven', ["[1e-310, 2e-310) holds 2 origin requests in 1e-310 s against the baseline's 1 in 1e-310 s"], True)"#
    );
    let held = judged_origin(&base, &run, "1e-310", &["0.0", "1e-310"]);
    assert_eq!(
        said(held),
        r#"('held', ["each interval from 1e-310 stays within 1 requests/s above the baseline's 1 requests in 1e-310 s"], False)"#
    );
    // The package check, which bounds the intervals the rule indexes, counts whole intervals from the
    // decimal values of the windows' ends, at epoch scale too.
    let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
    let mut package = object(&held_package()).clone();
    package.insert("baseline", window("1700000000", "1700000100.1"));
    package.insert("interval", value("0.1"));
    package.insert("run", window("1700000100.1", "1700000400.4"));
    check_package(&package, &bounds).expect("the package holds whole intervals");
    package.insert("run", window("1700000100.1", "1700000400.45"));
    let refusal = check_package(&package, &bounds).expect_err("the run window is no whole count");
    assert!(
        refusal
            .to_string()
            .contains("a whole number of origin intervals"),
        "{refusal}"
    );
    let mut most = object(&held_package()).clone();
    most.insert("interval", value("0.0003"));
    let interval = exact(&value("0.0003")).expect("a number");
    let count = Decimal::from_integer(&u64::from(MAX_INTERVALS).into());
    assert_eq!(
        count.product(&interval),
        Decimal::from_integer(&300_usize.into())
    );
    check_package(&most, &bounds).expect("the run window holds the most intervals");
}

fn held_package() -> Value {
    held("package.json")
}

/// Each flood holds the 27 held origin rows and its own rows four a second from its start, in time order
/// with the held row first at an equal time, and its last row inside the interval or the intervals its
/// control names: 190 to 214.75 inside `[190, 220)`, 100 to 149.75 inside `[100, 160)`, and 370 to 394.75
/// inside the run window's last interval `[370, 400)`.
#[test]
fn each_flood_holds_the_held_rows_and_its_own_in_time_order() {
    let path = tree().join("scripts/gameday-fixtures/held/origin.jsonl");
    let text = std::fs::read_to_string(path).expect("the held origin rows read");
    let held_origin: Vec<Value> = text.lines().map(value).collect();
    let floods = [
        (FLOOD.as_str(), 100, "190.0", "214.75"),
        (FLOOD_FIRST.as_str(), 200, "100.0", "149.75"),
        (FLOOD_LAST.as_str(), 100, "370.0", "394.75"),
    ];
    for (text, count, first, last) in floods {
        let rows = match value(text) {
            Value::Array(rows) => rows,
            other => panic!("a flood is a list of rows, not {other:?}"),
        };
        assert_eq!(rows.len(), 27 + count, "{first}");
        let field = |row: &Value, key: &str| object(row).get(key).expect("a member").clone();
        let kept: Vec<&Value> = rows
            .iter()
            .filter(|row| !repr(&field(row, "key")).starts_with("'img/flood-"))
            .collect();
        assert_eq!(kept, held_origin.iter().collect::<Vec<_>>(), "{first}");
        let times: Vec<Decimal> = rows
            .iter()
            .map(|row| exact(&field(row, "time")).expect("a time"))
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{first}");
        let flooded: Vec<&Value> = rows
            .iter()
            .filter(|row| repr(&field(row, "key")).starts_with("'img/flood-"))
            .collect();
        assert_eq!(flooded.len(), count, "{first}");
        assert_eq!(field(flooded[0], "time"), value(first));
        assert_eq!(field(flooded[count - 1], "time"), value(last));
        for (at, row) in rows.iter().enumerate().skip(1) {
            let held = !repr(&field(row, "key")).starts_with("'img/flood-");
            let tie = times[at - 1] == times[at];
            let flood_before = repr(&field(&rows[at - 1], "key")).starts_with("'img/flood-");
            assert!(
                !(tie && held && flood_before),
                "{first}: a held row follows a flood row of its time"
            );
        }
    }
    // The held row at 206 stands ahead of the flood's row at 206.0, the 65th of the flood.
    let Value::Array(rows) = value(&FLOOD) else {
        panic!("a flood is a list of rows")
    };
    let at = |key: &str| {
        let key = Value::String(Text::from(key));
        let found = rows
            .iter()
            .position(|row| object(row).get("key") == Some(&key));
        found.expect("the row stands")
    };
    assert_eq!(at("img/flood-64"), at("img/other-206") + 1);
}
