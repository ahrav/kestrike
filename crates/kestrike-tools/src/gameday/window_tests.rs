//! Each expected value is the script's rule function on the same evidence under Python 3.9.25, written
//! as Python's `repr` of its `(result, detail, guardrail met)`, but where the library differs from the
//! script. The highest interval that ends the `held` sentence of `origin-load`, and the `held` sentence of
//! `no-origin-before-hit`, are the library's alone and are worked by hand. The script counts no part of the
//! baseline window as missing, so the results over such a part are the library's alone as well: the small grid
//! takes them from whole-number arithmetic of its own, and the other cases work theirs by hand.

use std::collections::BTreeSet;

use super::{
    Baseline, Rates, no_origin_before_hit, no_replacement_receipt, no_volume_created, origin_load,
    origin_rates, standby_again, witness_first_hit,
};
use crate::decimal::Decimal;
use crate::gameday::constants::{MAX_INTERVALS, WRITTEN_GUARDRAILS};
use crate::gameday::facts::{Facts, Observed, RuleResult, Word, reading};
use crate::gameday::test_support::{Edit, Fixture, RECORDED, budgets, held, object, tree, value};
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
    graded_under(&[], label, edits, rules)
}

/// [`graded`] under the catalog's budgets with both GD-2 values null, then `catalog` applied.
fn graded_under(
    catalog: &[(&str, Option<&str>)],
    label: &str,
    edits: &[Edit],
    rules: &[&str],
) -> Vec<String> {
    let evidence = Fixture::with(edits)
        .load()
        .unwrap_or_else(|refusal| panic!("{label}: the copy loads: {refusal}"));
    let read = reading(&evidence, &budgets(catalog))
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
        r#"('held', ["each interval from 112 stays within 1 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [160, 190) holds 2 origin requests in 30 s"], False)"#,
    ),
    (
        "witness-first-hit",
        r#"('held', ['each witness key is first hit on its successor with its pinned digest'], False)"#,
    ),
    (
        "no-origin-before-hit",
        r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#,
    ),
    (
        "no-replacement-receipt",
        r#"('held', ['no replacement receipt by the reconciler principal in the run window'], False)"#,
    ),
];

const ORIGIN_REQUEST: &str = "no-origin-before-hit: origin request";
const HELD_WITH_ORIGIN_REQUEST: &str = r#"('held', ["each interval from 112 stays within 1 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [112, 160) holds 4 origin requests in 48 s"], False)"#;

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
        ORIGIN_REQUEST,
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
                    } else if (label, rule) == (ORIGIN_REQUEST, "origin-load") {
                        // The control's request at 120 is the fourth of [112, 160): 4 / 48 is over 2 / 30.
                        HELD_WITH_ORIGIN_REQUEST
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
                ("no-origin-before-hit", r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#),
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
            "a blocker of an owned shard past the clock error after the stop and before its takeover write",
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
                ("origin-load", r#"('held', ["each interval from 100 stays within 1 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [100, 130) holds 2 origin requests in 30 s"], False)"#),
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
                ("no-origin-before-hit", r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#),
            ],
        ),
        state(
            "a first hit at the clock error after the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 126, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('unobserved', ["img/k1 is first hit within the clock error of its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#),
            ],
        ),
        state(
            "a first hit past the clock error before the takeover write",
            [&[ERROR][..], &K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 1, r#"{"key": "img/k1", "host": "h2", "time": 123.5, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 123.5, before its shard's takeover write"], False)"#),
                ("no-origin-before-hit", r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#),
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
                ("no-origin-before-hit", r#"('unobserved', ['witness key img/k3 is never requested', 'img/k2 is requested and never hit before the end of observation'], False)"#),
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
                ("no-origin-before-hit", r#"('held', ['by send order, no origin request for a witness key is stamped between the stop and the client send time of its first hit, or the end of observation if no hit was seen; delivery order is unobserved'], False)"#),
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
        state(
            "a blocker between a takeover write before the stop and the stop",
            vec![Edit::Set("records/s1.jsonl", "1:time", "108"), Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 110, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "a blocker of an owned shard at the clock error after its takeover write",
            vec![ERROR, Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 126, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('unobserved', ['s1 names no enrolled standby and no blocker surely inside [125, 245], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a blocker of an owned shard at its takeover write",
            vec![Edit::Set("records/s1.jsonl", "2:standby", "null"), Edit::Insert("blockers.jsonl", "", 1, r#"{"shard": "s1", "time": 125, "name": "a blocker"}"#)],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "a key never requested with an origin row of it after the stop",
            vec![Edit::Remove("witness.jsonl", "3"), Edit::Insert("origin.jsonl", "", 12, r#"{"time": 120, "key": "img/k3"}"#)],
            &[
                ("witness-first-hit", r#"('unobserved', ['witness key img/k3 is never requested'], False)"#),
                ("no-origin-before-hit", r#"('unobserved', ['witness key img/k3 is never requested'], False)"#),
            ],
        ),
        state(
            "the blocker of a shard with no role on the target past the drain",
            vec![Edit::Set("blockers.jsonl", "0:time", "300")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120 s'], False)"#),
            ],
        ),
        state(
            "a restoration that cuts the stood-by shard's enrollment",
            vec![ERROR, Edit::Set("injection/restoration.json", "time", "181")],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 232], observation ending at 180'], False)"#),
            ],
        ),
        state(
            "a drain ending at the end of observation",
            vec![TARGET_S4, Edit::Set("package.json", "working_budgets:re-enrollment-drain", "288")],
            &[
                ("standby-again", r#"('unobserved', ['s4 names no enrolled standby and no blocker surely inside [112, 400], observation ending at 400'], False)"#),
            ],
        ),
        state(
            "a flood about the stop under a clock error",
            vec![ERROR, Edit::Set("origin.jsonl", "", FLOOD_FIRST.as_str())],
            &[
                ("origin-load", r#"('disproven', ["[112, 160) holds 150 origin requests in 48 s, 9 more within the clock error of the stop, against the baseline's 11 in 100 s"], True)"#),
            ],
        ),
        state(
            "a takeover write to another host than the roles mark's standby",
            vec![Edit::Set("records/s1.jsonl", "1:owner", r#""h3""#), Edit::Set("records/s1.jsonl", "2:owner", r#""h3""#)],
            &[
                ("witness-first-hit", r#"('held', ['each witness key is first hit on its successor with its pinned digest'], False)"#),
            ],
        ),
        state(
            "a first hit before its own shard's takeover write and after the others'",
            vec![Edit::Set("records/s2.jsonl", "1:time", "145")],
            &[
                ("witness-first-hit", r#"('disproven', ["img/k2 is first hit at 141, before its shard's takeover write"], False)"#),
            ],
        ),
        state(
            "an owned shard and a stood-by shard both late, the stood-by one listed first",
            vec![Edit::Set("records/s1.jsonl", "2:standby", "null"), TARGET_S4, Edit::Set("package.json", "shards", r#"["s4", "s1", "s2", "s3", "s5"]"#)],
            &[
                ("standby-again", r#"('disproven', ['s1 names no enrolled standby and no blocker in [125, 245]', 's4 names no enrolled standby and no blocker in [112, 232]'], True)"#),
            ],
        ),
        state(
            "two wrong first hits, the later key listed first",
            [&K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 0, r#"{"key": "img/k1", "host": "h3", "time": 113, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#), Edit::Set("witness.jsonl", "3:host", r#""h3""#), Edit::Set("package.json", "witness", r#"[{"key": "img/k3", "shard": "s3", "sha256": "539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4"}, {"key": "img/k2", "shard": "s2", "sha256": "5d8b797eff177514cd327c001becad8535136460a433893b35166f647425aeef"}, {"key": "img/k1", "shard": "s1", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}]"#)][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ['img/k3 is first hit at 142 on h3 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4, not on h2 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4', 'img/k1 is first hit at 113 on h3 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a, not on h2 with 2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a'], False)"#),
            ],
        ),
        state(
            "two replacement receipts in neither time nor shard order",
            vec![Edit::Insert("records/receipts.jsonl", "", 2, r#"{"time": 380, "shard": "s3", "principal": "reconciler"}"#), Edit::Insert("records/receipts.jsonl", "", 3, r#"{"time": 200, "shard": "s2", "principal": "reconciler"}"#)],
            &[
                ("no-replacement-receipt", r#"('disproven', ['a replacement receipt of s3 by reconciler at 380', 'a replacement receipt of s2 by reconciler at 200'], True)"#),
            ],
        ),
        state(
            "two origin requests in neither time nor key order",
            vec![Edit::Insert("origin.jsonl", "", 12, r#"{"time": 130, "key": "img/k2"}"#), Edit::Insert("origin.jsonl", "", 13, r#"{"time": 120, "key": "img/k1"}"#)],
            &[
                ("no-origin-before-hit", r#"('disproven', ['img/k2 is requested from the origin at 130, before its first hit', 'img/k1 is requested from the origin at 120, before its first hit'], False)"#),
            ],
        ),
        state(
            "a listed volume and a reconciler call at whole-valued float times",
            vec![Edit::Insert("provider.jsonl", "", 3, r#"{"event": "CreateVolume", "principal": "reconciler", "time": 200.0}"#), Edit::Insert("provider.jsonl", "", 4, r#"{"event": "volume", "volume": "vol-x", "time": 250.0}"#)],
            &[
                ("no-volume-created", r#"('disproven', ['volume vol-x created at 250.0', 'CreateVolume by reconciler at 200.0'], True)"#),
            ],
        ),
        state(
            "first hits at whole-valued float times",
            [&K1_GONE[..], &[Edit::Insert("witness.jsonl", "", 0, r#"{"key": "img/k1", "host": "h2", "time": 113.0, "outcome": "hit", "sha256": "2a3cea95b4092de8543406854a74486a6510c938c8357f5052b93e018e3c818a"}"#), Edit::Set("witness.jsonl", "3:host", r#""h3""#), Edit::Set("witness.jsonl", "3:time", "142.0")][..]].concat(),
            &[
                ("witness-first-hit", r#"('disproven', ["img/k1 is first hit at 113.0, before its shard's takeover write", 'img/k3 is first hit at 142.0 on h3 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4, not on h2 with 539e522350c27f5d10e7f079d70f03c08b0846f1259773e2396435716b3841f4'], False)"#),
            ],
        ),
        state(
            "an origin request at a whole-valued float time",
            vec![Edit::Insert("origin.jsonl", "", 12, r#"{"time": 120.0, "key": "img/k2"}"#)],
            &[
                ("no-origin-before-hit", r#"('disproven', ['img/k2 is requested from the origin at 120.0, before its first hit'], False)"#),
            ],
        ),
        state(
            "working budgets at whole-valued float values",
            vec![Edit::Set("package.json", "working_budgets:re-enrollment-drain", "120.0"), Edit::Set("package.json", "working_budgets:origin-load", "1.0")],
            &[
                ("standby-again", r#"('held', ['each shard the target owned or stood by for has an enrolled standby or a blocker within 120.0 s'], False)"#),
                ("origin-load", r#"('held', ["each interval from 112 stays within 1.0 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [160, 190) holds 2 origin requests in 30 s"], False)"#),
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

/// A catalog value of a GD-2 budget bounds its rule in place of the package's working value: a drain
/// of 50 s makes s4, enrolled at 180, late from the stop at 112, where the working 120 s holds it, and a
/// load of 4.0 requests/s holds the flood of `[190, 220)`, which the working 1 request/s disproves.
#[test]
fn a_catalog_budget_bounds_its_rule_in_place_of_the_working_value() {
    let edits = [Edit::Set("origin.jsonl", "", FLOOD.as_str())];
    let rules = ["standby-again", "origin-load"];
    assert_eq!(
        graded("the flood under the working values", &edits, &rules),
        [
            HELD[1].1,
            r#"('disproven', ["[190, 220) holds 101 origin requests in 30 s against the baseline's 11 in 100 s"], True)"#,
        ]
    );
    let catalog = [
        ("re-enrollment-drain:value", Some("50")),
        ("origin-load:value", Some("4.0")),
    ];
    assert_eq!(
        graded_under(
            &catalog,
            "the flood under the catalog's values",
            &edits,
            &rules
        ),
        [
            r#"('disproven', ['s4 names no enrolled standby and no blocker in [112, 162]'], True)"#,
            r#"('held', ["each interval from 112 stays within 4.0 requests/s above the baseline's 11 requests in 100 s; the highest observed interval [190, 220) holds 101 origin requests in 30 s"], False)"#,
        ]
    );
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

fn origin_rows<T: AsRef<str>>(times: &[T]) -> Vec<Value> {
    let row = |(i, t): (usize, &T)| value(&format!(r#"{{"time": {}, "key": "k{i}"}}"#, t.as_ref()));
    times.iter().enumerate().map(row).collect()
}

/// `origin_rates` over hand-made windows, an interval and origin rows at `times`, under the bound
/// `bound`, with no request of the baseline window missing.
fn rates_by(
    bound: &str,
    (base, run): (&Value, &Value),
    interval: &str,
    times: &[impl AsRef<str>],
    stop: Option<&str>,
    error: &str,
) -> RuleResult {
    let base = Baseline {
        window: base,
        outside: Vec::new(),
        cut: None,
    };
    rates_over(bound, (&base, run), interval, times, stop, error)
}

fn rates_over(
    bound: &str,
    windows: (&Baseline<'_>, &Value),
    interval: &str,
    times: &[impl AsRef<str>],
    stop: Option<&str>,
    error: &str,
) -> RuleResult {
    rates_of(bound, windows, interval, times, stop, error).result()
}

fn rates_of(
    bound: &str,
    (base, run): (&Baseline<'_>, &Value),
    interval: &str,
    times: &[impl AsRef<str>],
    stop: Option<&str>,
    error: &str,
) -> Rates {
    let stop = stop.map(value);
    let error = exact(&value(error)).expect("a clock error is a number");
    let rows = origin_rows(times);
    origin_rates(
        base,
        run,
        &value(interval),
        &rows,
        &value(bound),
        stop.as_ref(),
        &error,
    )
}

/// [`rates_by`] under a bound of 1.
fn rates(
    base: &Value,
    run: &Value,
    interval: &str,
    times: &[impl AsRef<str>],
    stop: Option<&str>,
    error: &str,
) -> RuleResult {
    rates_by("1", (base, run), interval, times, stop, error)
}

/// The rows at each of `before`, at each whole second of `whole` and at each of `after`, as the texts
/// of their times.
fn times_of(before: &[&str], whole: std::ops::Range<u32>, after: &[&str]) -> Vec<String> {
    let mut times: Vec<String> = before.iter().map(|t| t.to_string()).collect();
    times.extend(whole.map(|t| t.to_string()));
    times.extend(after.iter().map(|t| t.to_string()));
    times
}

/// `count` times as floats, `every` quarter seconds apart from `from` quarter seconds, written as
/// Python writes each: `190.0`, `190.25`, `190.5`, `190.75`.
fn quarters(from: u32, count: u32, every: u32) -> Vec<String> {
    let part = ["0", "25", "5", "75"];
    let at = |q: u32| format!("{}.{}", q / 4, part[(q % 4) as usize]);
    (0..count).map(|i| at(from + i * every)).collect()
}

#[test]
fn an_undecided_row_counts_apart_in_the_first_graded_interval() {
    // From the stop at 15 the interval [10, 20) folds into [15, 30); the rows at 14.5 and 16 lie within
    // the clock error of the stop, and the row at 13 surely precedes it.
    let times = times_of(&["13", "14.5"], 16..30, &["29.5", "35"]);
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
    // The recorder stores the rule's return value at `recorded.calls[call]` in `rules_recorded.json`.
    let times = times_of(&["9.5"], 11..20, &["19.25", "19.5"]);
    let found = rates(
        &window("0", "10"),
        &window("10", "40"),
        "10",
        &times,
        Some("10"),
        "1",
    );
    let calls = object(object(&RECORDED).get("recorded").expect("a head"))
        .get("calls")
        .expect("the recorded calls");
    let call = "origin_load, a row at 9.5 inside the baseline window and within the clock error of \
                the stop at 10";
    let expected = r#"('unobserved', ["[10, 20) holds 10 origin requests in 10 s, 2 more within the clock error of the stop, against the baseline's 1 in 10 s, 1 of them within the clock error of the stop"], False)"#;
    assert_eq!(
        object(calls).get(call),
        Some(&Value::String(Text::from(expected)))
    );
    assert_eq!(said(found), expected);
    // An interval that holds one undecided row and no sure one: 1 / 0.5 is over the bound.
    let found = rates(
        &window("0", "10"),
        &window("10", "20"),
        "0.5",
        &["10.25"],
        Some("10"),
        "1",
    );
    assert_eq!(
        said(found),
        r#"('unobserved', ["[10, 10.5) holds 0 origin requests in 0.5 s, 1 more within the clock error of the stop, against the baseline's 0 in 10 s"], False)"#
    );
}

#[test]
fn an_interval_index_past_three_hundred_digits_is_graded_exactly() {
    // The row at 1e10 falls in interval 10 ** 310 of 1e-300 seconds, whose end rounds to the double of its start.
    let found = rates(
        &window("0", "1"),
        &window("0", "20000000000"),
        "1e-300",
        &["10000000000"],
        None,
        "0",
    );
    let index = format!("1{}", "0".repeat(310));
    assert_eq!(
        said(found),
        format!(
            r#"('disproven', ["[10000000000, 10000000000.0), interval {index} with its edges rounded, holds 1 origin requests in 1e-300 s against the baseline's 0 in 1 s"], True)"#
        )
    );
}

#[test]
fn a_rate_at_the_bound_exactly_stays_within_it() {
    // 11 / 10 - 1 / 10 is 1 exactly, and the doubles read 1.0 too: the strict comparison holds at the
    // bound.
    let times = times_of(&["5"], 10..20, &["19.5"]);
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
        r#"('held', ["each interval from 10 stays within 1 requests/s above the baseline's 1 requests in 10 s; the highest observed interval [10, 20) holds 11 origin requests in 10 s"], False)"#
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
        r#"('held', ["each interval from 0.4 stays within 1 requests/s above the baseline's 3 requests in 0.3 s; the highest observed interval [0.4, 1.4) holds 11 origin requests in 1 s"], False)"#
    );
}

#[test]
fn the_stop_folds_its_cut_interval_into_the_next_unless_it_stands_on_an_edge_or_in_the_last() {
    let (base, run) = (window("0", "10"), window("10", "40"));
    let graded =
        |times: &[String], stop: &str| said(rates(&base, &run, "10", times, Some(stop), "0"));
    // A stop on the edge at 20 cuts no interval: [20, 30) is graded alone.
    assert_eq!(
        graded(&times_of(&[], 20..30, &["29.5"]), "20"),
        r#"('disproven', ["[20, 30) holds 11 origin requests in 10 s against the baseline's 0 in 10 s"], True)"#
    );
    // A stop at 25 inside the next-to-last interval folds [25, 30) into [25, 40): six rows in 15 s.
    assert_eq!(
        graded(&times_of(&[], 25..30, &["29.5"]), "25"),
        r#"('held', ["each interval from 25 stays within 1 requests/s above the baseline's 0 requests in 10 s; the highest observed interval [25, 40) holds 6 origin requests in 15 s"], False)"#
    );
    // The same six rows and ten more from 30 make sixteen in [25, 40), over the bound; the ten alone in
    // [30, 40), or the six alone in [25, 30), stay within it.
    let both = [times_of(&[], 25..30, &["29.5"]), times_of(&[], 30..40, &[])].concat();
    assert_eq!(
        graded(&both, "25"),
        r#"('disproven', ["[25, 40) holds 16 origin requests in 15 s against the baseline's 0 in 10 s"], True)"#
    );
    // A stop at 35 inside the last interval [30, 40) grades [35, 40) alone.
    assert_eq!(
        graded(&times_of(&[], 35..40, &["39.5"]), "35"),
        r#"('disproven', ["[35, 40) holds 6 origin requests in 5 s against the baseline's 0 in 10 s"], True)"#
    );
    // A stop at 5, before the run window's start, grades from the start.
    assert_eq!(
        graded(&times_of(&[], 10..20, &["19.5"]), "5"),
        r#"('disproven', ["[10, 20) holds 11 origin requests in 10 s against the baseline's 0 in 10 s"], True)"#
    );
}

#[test]
fn rows_on_both_sides_of_a_fractional_edge_fall_in_their_own_intervals() {
    // (0.3 - 0.1) / 0.1 is 2 exactly, so the row at 0.3 opens [0.3, 0.4) and the row at 0.29 stays in
    // [0.2, 0.3): one request in 0.1 s each, at the baseline's rate. The doubles give 1.9999999999999998
    // and floor it to 1, which joins the two rows in one interval, over the bound.
    let found = rates(
        &window("0", "0.1"),
        &window("0.1", "1.1"),
        "0.1",
        &["0.05", "0.29", "0.3"],
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 0.1 stays within 1 requests/s above the baseline's 1 requests in 0.1 s; the highest observed interval [0.2, 0.3) holds 1 origin requests in 0.1 s"], False)"#
    );
}

/// The run window is [10, 40) in intervals of 10 s, over an empty baseline window [0, 10) and a bound of 1
/// request/s. Each row names its rates as requests over seconds, in the order of the intervals.
#[test]
fn the_held_sentence_names_the_graded_interval_of_the_highest_rate_and_the_earliest_of_equals() {
    let (base, run) = (window("0", "10"), window("10", "40"));
    let rows: [(&str, Vec<String>, &str, &str, &str); 7] = [
        (
            "5 over the 15 s that the stop's interval joins, then 4 over 10 s",
            times_of(&[], 16..21, &["31", "32", "33", "34"]),
            "15",
            "0",
            "the highest observed interval [30, 40) holds 4 origin requests in 10 s",
        ),
        (
            "7 over the 15 s that the stop's interval joins, then 4 over 10 s",
            times_of(&[], 16..23, &["31", "32", "33", "34"]),
            "15",
            "0",
            "the highest observed interval [15, 30) holds 7 origin requests in 15 s",
        ),
        (
            "6 over 15 s and 4 over 10 s, which are equal",
            times_of(&[], 16..22, &["31", "32", "33", "34"]),
            "15",
            "0",
            "the highest observed interval [15, 30) holds 6 origin requests in 15 s",
        ),
        (
            "2 over the 5 s behind a stop in the last interval",
            times_of(&["20", "21", "22"], 36..38, &[]),
            "35",
            "0",
            "the highest observed interval [35, 40) holds 2 origin requests in 5 s",
        ),
        (
            "no request behind the stop",
            times_of(&[], 11..15, &[]),
            "15",
            "0",
            "no interval holds an origin request",
        ),
        (
            "2 over 10 s with 3 more that may precede the stop, then 4 over 10 s",
            times_of(
                &["19.25", "19.5", "20.5"],
                22..24,
                &["31", "32", "33", "34"],
            ),
            "20",
            "1",
            "the highest observed interval [20, 30) holds 2 origin requests in 10 s, 3 more within the \
             clock error of the stop",
        ),
        (
            "1 over 10 s that may precede the stop, and no other",
            times_of(&["19.5"], 0..0, &[]),
            "20",
            "1",
            "the highest observed interval [20, 30) holds 0 origin requests in 10 s, 1 more within the \
             clock error of the stop",
        ),
    ];
    for (name, times, stop, error, clause) in rows {
        let found = rates(&base, &run, "10", &times, Some(stop), error);
        let held = format!(
            "each interval from {stop} stays within 1 requests/s above the baseline's 0 requests in \
             10 s; {clause}"
        );
        assert_eq!(
            found,
            (Word::Held, vec![Text::from(held.as_str())], false),
            "{name}"
        );
    }
    // The two equal rates of the third row, with the requests of the later interval ahead in the file.
    let later_first = times_of(&["31", "32", "33", "34"], 16..22, &[]);
    assert_eq!(
        said(rates(&base, &run, "10", &later_first, Some("15"), "0")),
        r#"('held', ["each interval from 15 stays within 1 requests/s above the baseline's 0 requests in 10 s; the highest observed interval [15, 30) holds 6 origin requests in 15 s"], False)"#
    );
    // The stop at -1e-20 joins the rest of [-1, 0) to [0, 1). One request in 1 + 1e-20 s is a lower rate than
    // one in the 1 s of [1, 2), and the doubles of the two lengths are equal.
    let nearly_equal = rates(
        &window("-2", "-1"),
        &window("-1", "2"),
        "1",
        &["0.5", "1.5"],
        Some("-1e-20"),
        "0",
    );
    assert_eq!(
        said(nearly_equal),
        r#"('held', ["each interval from -1e-20 stays within 1 requests/s above the baseline's 0 requests in 1 s; the highest observed interval [1, 2) holds 1 origin requests in 1 s"], False)"#
    );
}

/// The baseline window [2, 6) of the small grid, in quarters of a second.
const GRID_BASE: (i64, i64) = (8, 24);

/// One plan of the small grid: its run window, its interval, its stop and its clock error, each in quarters of a
/// second. Every edge lies on a whole second.
struct Plan {
    run: (i64, i64),
    step: i64,
    stop: Option<i64>,
    error: i64,
}

impl Plan {
    /// The graded intervals: those that end behind the stop, the stop's own joined to the next where the stop cuts
    /// it and a next one stands.
    fn intervals(&self) -> Vec<(i64, i64)> {
        let (start, end) = self.run;
        let since = self.stop.map_or(start, |stop| stop.max(start));
        let mut intervals: Vec<(i64, i64)> = (0..(end - start) / self.step)
            .map(|i| (start + i * self.step, start + (i + 1) * self.step))
            .filter(|(_, hi)| *hi > since)
            .collect();
        let joined = intervals[0].0 < since && intervals.len() > 1;
        if joined {
            intervals.remove(0);
        }
        intervals[0].0 = if joined {
            since
        } else {
            intervals[0].0.max(since)
        };
        intervals
    }

    fn surely_behind_the_stop(&self, at: i64) -> bool {
        self.stop.is_none_or(|stop| match self.error {
            0 => at >= stop,
            error => at - stop > error,
        })
    }

    /// The intervals above a bound of 1/2 request a second over `rows`, by whole numbers: `n` requests in `len`
    /// quarters less `b` in the 16 of the baseline window is `4 n / len - b / 4`, which is above 1/2 where
    /// `16 n - len b > 2 len`.
    fn above(&self, rows: &[i64]) -> BTreeSet<(i64, i64)> {
        let (low, high) = GRID_BASE;
        let count = |of: &dyn Fn(i64) -> bool| rows.iter().filter(|at| of(**at)).count() as i64;
        let b = count(&|at| low <= at && at < high);
        let mut intervals = self.intervals();
        intervals.retain(|(lo, hi)| {
            let n = count(&|at| *lo <= at && at < *hi && self.surely_behind_the_stop(at));
            let len = hi - lo;
            16 * n - len * b > 2 * len
        });
        intervals.into_iter().collect()
    }
}

/// Each list of at most `most` of `stamps`, in order and with repeats.
fn placements(stamps: &[i64], most: usize) -> Vec<Vec<i64>> {
    let mut all = vec![Vec::new()];
    let mut longest = all.clone();
    for _ in 0..most {
        longest = longest
            .iter()
            .flat_map(|made: &Vec<i64>| {
                let from = made.last().copied().unwrap_or(i64::MIN);
                let next = stamps.iter().filter(move |at| **at >= from);
                next.map(|at| [made.as_slice(), &[*at]].concat())
            })
            .collect();
        all.extend(longest.iter().cloned());
    }
    all
}

/// A finding over evidence that may lack requests of the baseline window is an interval that stays above the bound
/// with each count of them, wherever in the window the evidence may lack one. The expected intervals come from the
/// whole-number arithmetic of [`Plan`] over the completed rows and take nothing from the library.
///
/// The edges, the stops and the clock error are whole seconds, so a whole second and the half behind it stand for
/// every stamp to the next. Where nothing caps the requests, none and 24 at one stamp decide: a margin of `n`
/// requests is at most `4 n`, 24 for the most of 6, and a request that lowers it takes at least 1. Where the rows
/// that are not read cap them, each placement of at most that many is a completion.
#[test]
fn a_finding_is_an_interval_that_no_completion_of_the_baseline_window_brings_within_the_bound() {
    let seconds = |at: i64| at as f64 / 4.0;
    let window_of =
        |(start, end): (i64, i64)| window(&seconds(start).to_string(), &seconds(end).to_string());
    let base_window = window_of(GRID_BASE);
    let halves: Vec<i64> = (GRID_BASE.0..GRID_BASE.1).step_by(2).collect();
    // The collection's first and last second, both included. A `to` just below a whole second leaves that second
    // itself uncollected.
    let spans = [
        (1.0, 20.0),
        (3.0, 20.0),
        (4.0, 20.0),
        (1.0, 4.0_f64.next_down()),
        (1.0, 4.0),
        (1.0, 5.0_f64.next_down()),
        (3.0, 5.0_f64.next_down()),
        (7.0, 20.0),
        (1.0, 1.5),
    ];
    // The end of observation in quarters, and the count of the collected rows that are not read.
    let ends = [(80, 0), (20, 0), (20, 1), (20, 2), (16, 2)];
    let mut plans = Vec::new();
    for (start, step) in [0, 8, 16, 20]
        .into_iter()
        .flat_map(|start| [4, 16, 24].map(|step| (start, step)))
    {
        let steps = (32 - start + step - 1) / step;
        for stop in [None, Some(8), Some(12), Some(20)] {
            plans.extend([0, 4].map(|error| Plan {
                run: (start, start + step * steps),
                step,
                stop,
                error,
            }));
        }
    }
    let (mut stood, mut undone) = (0, 0);
    for ((from, to), (end, dropped)) in spans
        .into_iter()
        .flat_map(|span| ends.map(|end| (span, end)))
    {
        let span = value(&format!(r#"{{"from": {from}, "to": {to}}}"#));
        let observed_to = exact(&value(&seconds(end).to_string())).expect("a time is a number");
        let base = Baseline::over(&base_window, &span, &observed_to, dropped);
        let outside = |at: &i64| seconds(*at) < from || seconds(*at) > to;
        let uncapped = halves.iter().copied().filter(outside);
        let uncapped: Vec<Vec<i64>> = std::iter::once(Vec::new())
            .chain(uncapped.map(|at| vec![at; 24]))
            .collect();
        let unread = halves
            .iter()
            .copied()
            .filter(|at| !outside(at) && *at >= end);
        let capped = placements(&unread.collect::<Vec<i64>>(), dropped);
        for plan in &plans {
            for (at, count) in [6, 10, 14, 18, 22, 26, 30]
                .into_iter()
                .filter(|at| *at < end)
                .flat_map(|at| [2, 6].map(|count| (at, count)))
            {
                let read = vec![at; count];
                let above = plan.above(&read);
                let mut kept = above.clone();
                for more in &uncapped {
                    for unread in &capped {
                        let completed =
                            plan.above(&[&read, more, unread].map(Vec::as_slice).concat());
                        kept.retain(|interval| completed.contains(interval));
                    }
                }
                let named = |intervals: &BTreeSet<(i64, i64)>| -> Vec<String> {
                    let name = |(lo, hi): &(i64, i64)| format!("[{}, {})", lo / 4, hi / 4);
                    intervals.iter().map(name).collect()
                };
                let times: Vec<String> = read.iter().map(|at| seconds(*at).to_string()).collect();
                let stop = plan.stop.map(|stop| seconds(stop).to_string());
                let rates = rates_of(
                    "0.5",
                    (&base, &window_of(plan.run)),
                    &seconds(plan.step).to_string(),
                    &times,
                    stop.as_deref(),
                    &seconds(plan.error).to_string(),
                );
                let found = |lines: &[Text], ahead: &str, behind: &str| -> Vec<String> {
                    let name = |line: &Text| {
                        let line = line.to_string();
                        let rest = line.strip_prefix(ahead).expect("a line opens so");
                        let (name, _) = rest.split_once(behind).expect("a line names its interval");
                        name.to_owned()
                    };
                    lines.iter().map(name).collect()
                };
                let withheld: BTreeSet<(i64, i64)> = above.difference(&kept).copied().collect();
                assert_eq!(
                    (
                        found(&rates.over, "", " holds "),
                        found(&rates.withheld, "an excess of ", " above "),
                    ),
                    (named(&kept), named(&withheld)),
                    "{count} requests at {}, collected from {from} to {to}, observed to {} with {dropped} \
                     rows unread, run {:?} in steps of {}, stop {:?}, clock error {}, in quarters",
                    seconds(at),
                    seconds(end),
                    plan.run,
                    plan.step,
                    plan.stop,
                    plan.error
                );
                stood += kept.len();
                undone += withheld.len();
            }
        }
    }
    assert!(stood > 0 && undone > 0, "{stood} stood, {undone} undone");
}

/// The run window [4, 8) is one interval, which the stop at 5 cuts to [5, 8), over the baseline window [2, 6)
/// without [5, 6). Two requests in 3 s are 2/3 a second. With no clock error a request at 5 follows the stop, and
/// each one there adds 1/3 to the interval's rate and 1/4 to the baseline's. Under a clock error of 1 it may
/// precede the stop, and one leaves 2/3 - 1/4, which is 5/12 and below 1/2.
#[test]
fn a_request_that_may_precede_the_stop_raises_the_baselines_rate_alone() {
    let (base, run) = (window("2", "6"), window("4", "8"));
    let span = value(r#"{"from": 1, "to": 4.999999999999999}"#);
    let base = Baseline::over(&base, &span, &Decimal::from_integer(&8_u64.into()), 0);
    let graded =
        |error: &str| rates_over("0.5", (&base, &run), "4", &["6.5", "6.5"], Some("5"), error);
    assert_eq!(
        said(graded("0")),
        r#"('disproven', ["[5, 8) holds 2 observed origin requests in 3 s against the baseline's 0 observed in 4 s"], True)"#
    );
    assert_eq!(
        said(graded("1")),
        r#"('unobserved', ["an excess of [5, 8) above the baseline's rate is not established: the collection of origin.jsonl leaves out (4.999999999999999, 6) of the baseline window [2, 6), and requests at 5 would undo it, with no cap on their count"], False)"#
    );
}

/// The rows that are not read cap the requests at every stamp behind the end of observation together. The run
/// window [0, 30) is graded in intervals of 10 s over the baseline window [8, 13), and observation ends at 9. Four
/// requests at 1 leave [0, 10) a margin of 5 x 4 - 0.1 x 10 x 5, which is 15. A request in [9, 10) takes 10 - 5
/// from it and one in [10, 13) takes 10.
#[test]
fn the_rows_that_are_not_read_cap_the_requests_of_every_stamp_together() {
    let (base, run) = (window("8", "13"), window("0", "30"));
    let graded = |bound: &str, dropped: usize| {
        let end = Decimal::from_integer(&9_u64.into());
        let base = Baseline::over(&base, &value(r#"{"from": 0, "to": 30}"#), &end, dropped);
        said(rates_over(bound, (&base, &run), "10", &["1"; 4], None, "0"))
    };
    let whole = r#"('disproven', ["[0, 10) holds 4 origin requests in 10 s against the baseline's 0 in 5 s"], True)"#;
    let partial = r#"('disproven', ["[0, 10) holds 4 observed origin requests in 10 s against the baseline's 0 observed in 5 s"], True)"#;
    let undone = |cap: usize| {
        format!(
            r#"('unobserved', ["an excess of [0, 10) above the baseline's rate is not established: the end of observation leaves out [9, 13) of the baseline window [8, 13), and requests at 12.999999999999998 would undo it, with a cap of {cap} on their count"], False)"#
        )
    };
    assert_eq!(graded("0.1", 0), whole);
    assert_eq!(graded("0.1", 1), partial, "15 less 10");
    assert_eq!(graded("0.1", 2), undone(2), "15 less 20");
    // A bound of 0.2 leaves a margin of 10, which one request brings to 0: the rate is then at the bound.
    assert_eq!(graded("0.2", 0), whole);
    assert_eq!(graded("0.2", 1), undone(1), "10 less 10");
}

/// The smallest positive stamp is 5e-324, so none lies between it and 0. The baseline window [-5e-324, 5e-324)
/// holds the stamps -5e-324 and 0, and 0 and -0.0 are one of them.
#[test]
fn a_stretch_of_the_baseline_window_that_holds_no_stamp_lacks_no_request() {
    let (base, run) = (window("-5e-324", "5e-324"), window("-1e-323", "1e-323"));
    let graded = |to: &str| {
        let span = value(&format!(r#"{{"from": -1, "to": {to}}}"#));
        let base = Baseline::over(&base, &span, &Decimal::from_integer(&1_u64.into()), 0);
        said(rates_over(
            "1",
            (&base, &run),
            "5e-324",
            &["-1e-323"],
            None,
            "0",
        ))
    };
    let whole = r#"('disproven', ["[-1e-323, -5e-324) holds 1 origin requests in 5e-324 s against the baseline's 0 in 1e-323 s"], True)"#;
    assert_eq!(graded("0"), whole);
    assert_eq!(graded("-0.0"), whole);
    assert_eq!(
        graded("-5e-324"),
        r#"('unobserved', ["an excess of [-1e-323, -5e-324) above the baseline's rate is not established: the collection of origin.jsonl leaves out (-5e-324, 5e-324) of the baseline window [-5e-324, 5e-324), and requests at 0 would undo it, with no cap on their count"], False)"#
    );
}

/// From 2^52 on, two edges a quarter of a second apart round to one double, so a sentence names the interval by its
/// index. Four requests in the second ahead of 2^52 are the baseline's 4 a second, and one in a quarter is as many.
#[test]
fn an_interval_with_a_rounded_edge_is_named_by_its_index() {
    let (base, run) = (
        window("4503599627370495", "4503599627370496"),
        window("4503599627370496", "4503599627370497"),
    );
    let times = [["4503599627370495"; 4].as_slice(), &["4503599627370496"]].concat();
    assert_eq!(
        said(rates(&base, &run, "0.25", &times, None, "0")),
        r#"('held', ["each interval from 4503599627370496 stays within 1 requests/s above the baseline's 4 requests in 1 s; the highest observed interval [4503599627370496, 4503599627370496.0), interval 0 with its edges rounded, holds 1 origin requests in 0.25 s"], False)"#
    );
}

#[test]
fn the_origin_load_budget_decides_at_its_own_value() {
    // 31 / 100 - 1 / 50 is 0.29 exactly, at a bound of 0.29, where the doubles' multiplied form reads
    // 1450 against 1449.9999999999998; a 32nd request is over it, and both stay within a bound of 1.
    let (base, run) = (window("0", "50"), window("50", "150"));
    let found = rates_by(
        "0.29",
        (&base, &run),
        "100",
        &times_of(&["10"], 50..81, &[]),
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 50 stays within 0.29 requests/s above the baseline's 1 requests in 50 s; the highest observed interval [50, 150) holds 31 origin requests in 100 s"], False)"#
    );
    let found = rates_by(
        "0.29",
        (&base, &run),
        "100",
        &times_of(&["10"], 50..82, &[]),
        None,
        "0",
    );
    assert_eq!(
        said(found),
        r#"('disproven', ["[50, 150) holds 32 origin requests in 100 s against the baseline's 1 in 50 s"], True)"#
    );
    // 15 requests in 10 s stay within a bound of 2, over a bound of 1; 25 are over it.
    let (base, run) = (window("0", "10"), window("10", "20"));
    let found = rates_by("2", (&base, &run), "10", &quarters(40, 15, 2), None, "0");
    assert_eq!(
        said(found),
        r#"('held', ["each interval from 10 stays within 2 requests/s above the baseline's 0 requests in 10 s; the highest observed interval [10, 20) holds 15 origin requests in 10 s"], False)"#
    );
    let found = rates_by("2", (&base, &run), "10", &quarters(40, 25, 1), None, "0");
    assert_eq!(
        said(found),
        r#"('disproven', ["[10, 20) holds 25 origin requests in 10 s against the baseline's 0 in 10 s"], True)"#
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
        r#"('held', ["each interval from 2 stays within 1 requests/s above the baseline's 2 requests in 2 s; the highest observed interval [2, 3) holds 2 origin requests in 1 s"], False)"#
    );
    // 11 / 10 - 1 / 10.000000000000002 is over 1 by about 2e-17, where both the doubles' rate form and
    // their multiplied form read it at the bound.
    let found = rates(
        &window("0", "10.000000000000002"),
        &window("20", "50"),
        "10",
        &times_of(&["5"], 20..30, &["29.5"]),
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
        r#"('held', ["each interval from 1e-310 stays within 1 requests/s above the baseline's 1 requests in 1e-310 s; the highest observed interval [1e-310, 2e-310) holds 1 origin requests in 1e-310 s"], False)"#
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
/// with the held row first at an equal time: `img/flood-<i>` at 190 + i / 4 for i below 100, inside
/// `[190, 220)`; at 100 + i / 4 for i below 200, inside `[100, 160)`; and at 370 + i / 4 for i below 100,
/// inside the run window's last interval `[370, 400)`. Each time is a float, written as Python writes it.
#[test]
fn each_flood_holds_the_held_rows_and_its_own_in_time_order() {
    let path = tree().join("scripts/gameday-fixtures/held/origin.jsonl");
    let text = std::fs::read_to_string(path).expect("the held origin rows read");
    let held_origin: Vec<Value> = text.lines().map(value).collect();
    let floods = [
        (FLOOD.as_str(), 190, 100),
        (FLOOD_FIRST.as_str(), 100, 200),
        (FLOOD_LAST.as_str(), 370, 100),
    ];
    let field = |row: &Value, key: &str| object(row).get(key).expect("a member").clone();
    let is_flood = |row: &Value| repr(&field(row, "key")).starts_with("'img/flood-");
    for (text, start, count) in floods {
        let rows = match value(text) {
            Value::Array(rows) => rows,
            other => panic!("a flood is a list of rows, not {other:?}"),
        };
        let (flooded, kept): (Vec<&Value>, Vec<&Value>) =
            rows.iter().partition(|row| is_flood(row));
        assert_eq!(kept, held_origin.iter().collect::<Vec<_>>(), "{start}");
        let expected: Vec<(Value, Value)> = quarters(start * 4, count, 1)
            .iter()
            .enumerate()
            .map(|(i, at)| (value(&format!(r#""img/flood-{i}""#)), value(at)))
            .collect();
        let found: Vec<(Value, Value)> = flooded
            .iter()
            .map(|row| (field(row, "key"), field(row, "time")))
            .collect();
        assert_eq!(found, expected, "{start}");
        let times: Vec<Decimal> = rows
            .iter()
            .map(|row| exact(&field(row, "time")).expect("a time"))
            .collect();
        assert!(times.windows(2).all(|pair| pair[0] <= pair[1]), "{start}");
        for (at, row) in rows.iter().enumerate().skip(1) {
            let tie = times[at - 1] == times[at];
            assert!(
                !(tie && !is_flood(row) && is_flood(&rows[at - 1])),
                "{start}: a held row follows a flood row of its time"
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
