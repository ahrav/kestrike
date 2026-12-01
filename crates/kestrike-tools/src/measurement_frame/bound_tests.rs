use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::{
    Sets, Stratum, aa_control, bound_entries, decide, inputs, member_bound, member_keys,
    outcome_keys, timed,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::numbers_support::{Comparison, comparison, meets};
use crate::measurement_frame::power::{exceedance, pilot_floor, sign_power};
use crate::measurement_frame::power_support::count;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{
    COLD, FAMILY, MAX_CELLS, PASS, REGRESSION, RETAINED, SETS, UNDECIDED, WARM_ONLY, order_rank,
};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_bound.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn rows(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {name}, not {other:?}"),
    }
}

fn arm() -> Comparison {
    comparison(RECORDED.get("recorded").expect("the recording is named"))
}

fn bits(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        Value::String(digits) => {
            let digits = digits.to_str().expect("hexadecimal digits");
            assert_eq!(digits.len(), 16, "sixteen hexadecimal digits, not {digits}");
            Some(u64::from_str_radix(digits, 16).expect("hexadecimal digits"))
        }
        other => panic!("a double's bits or null, not {other:?}"),
    }
}

fn read(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        Value::Float(x) => Some(x.to_bits()),
        other => panic!("a double or null, not {other:?}"),
    }
}

fn texts(value: &Value) -> Vec<Text> {
    items(value)
        .iter()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            other => panic!("a text, not {other:?}"),
        })
        .collect()
}

fn raises(expected: &Value) -> bool {
    matches!(expected, Value::Object(members) if members.get("raises").is_some())
}

fn faulted<T: std::fmt::Debug>(result: Result<T, Refusal>, row: &Value) -> Text {
    let refusal = result.expect_err("the script raises, so the library faults");
    assert_eq!(refusal.kind(), Kind::Fault, "{row:?}");
    refusal.sentence().clone()
}

fn value(text: &str) -> Value {
    json::parse(text).expect("the case's JSON parses")
}

#[test]
fn each_recorded_unit_gives_the_recorded_timing() {
    let mut outcomes = [false; 3];
    for row in rows("timed") {
        let [unit, expected] = items(row) else {
            panic!("a unit and its result, not {row:?}");
        };
        match expected {
            Value::Bool(flag) => {
                assert_eq!(timed(unit).expect("a unit of a set"), *flag, "{row:?}");
                outcomes[usize::from(*flag)] = true;
            }
            _ if raises(expected) => {
                faulted(timed(unit), row);
                outcomes[2] = true;
            }
            other => panic!("a timing or a raise, not {other:?}"),
        }
    }
    assert_eq!(outcomes, [true; 3], "the rows hold each outcome");
}

#[test]
fn each_recorded_frame_gives_the_recorded_member_keys() {
    for row in rows("member_keys") {
        let [_, frame, class, contrast, expected] = items(row) else {
            panic!("a frame, a class, a contrast and the keys, not {row:?}");
        };
        let found = member_keys(frame, class, contrast);
        if raises(expected) {
            faulted(found, row);
        } else {
            assert_eq!(
                found.expect("a frame of the shape"),
                texts(expected),
                "{row:?}"
            );
        }
    }
}

#[test]
fn each_recorded_outcome_table_gives_the_recorded_keys() {
    for row in rows("outcome_keys") {
        let [fields, outcomes, expected] = items(row) else {
            panic!("fields, outcomes and the keys, not {row:?}");
        };
        let found = outcome_keys(fields, outcomes);
        if raises(expected) {
            faulted(found, row);
        } else {
            let found: Vec<Text> = found.expect("tables of the shape").into_iter().collect();
            assert_eq!(found, texts(expected), "{row:?}");
        }
    }
}

#[test]
fn each_recorded_policy_gives_the_recorded_inputs() {
    for row in rows("inputs") {
        let [Value::String(member), policy, expected] = items(row) else {
            panic!("a member, a policy and the reasons, not {row:?}");
        };
        let found = inputs(member, policy);
        if raises(expected) {
            faulted(found, row);
        } else {
            assert_eq!(
                found.expect("a policy of the shape"),
                texts(expected),
                "{row:?}"
            );
        }
    }
}

fn sets_of(recorded: &Value) -> Sets<'_> {
    let recorded = members(recorded);
    SETS.map(|kind| {
        items(
            recorded
                .get(kind)
                .expect("the recorded sets hold each kind"),
        )
        .iter()
        .map(|pair| match items(pair) {
            [block, Value::Bool(degraded)] => (block, *degraded),
            other => panic!("a block and its degraded flag, not {other:?}"),
        })
        .collect()
    })
}

fn pair(value: &Value) -> Option<[Option<u64>; 2]> {
    match value {
        Value::Null => None,
        _ => match items(value) {
            [low, high] => Some([bits(low), bits(high)]),
            other => panic!("a pair, not {other:?}"),
        },
    }
}

fn found_pair(value: &Value) -> Option<[Option<u64>; 2]> {
    match value {
        Value::Null => None,
        _ => match items(value) {
            [low, high] => Some([read(low), read(high)]),
            other => panic!("a pair, not {other:?}"),
        },
    }
}

/// `bound_of` calls `member_bound` with the row's sets, member, level, field, outcome row, tail and
/// stratum.
fn bound_of(row: &Value) -> Result<Object, Refusal> {
    let [
        _,
        sets,
        Value::String(member),
        at,
        field,
        outcome,
        tail,
        horizon,
        supplied,
        power,
        Value::String(name),
        shared,
        _,
    ] = items(row)
    else {
        panic!("a member bound's arguments and its entry, not {row:?}");
    };
    let tail = f64::from_bits(bits(tail).expect("a tail"));
    let shared = texts(shared);
    let stratum = Stratum {
        horizon,
        supplied: count(supplied),
        power,
        name,
        shared: &shared,
    };
    let at = (!matches!(at, Value::Null)).then_some(at);
    member_bound(&sets_of(sets), member, at, field, outcome, tail, &stratum)
}

fn assert_entry(expected: &Value, found: &Object, row: &Value, arm: Comparison) {
    let expected = members(expected);
    let keys: Vec<String> = found.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        ["blocks", "bound", "aa", "tolerance", "floor", "reasons"],
        "{row:?}"
    );
    let at = |key: &str| found.get(key).expect("the entry holds each key");
    let wanted = |key: &str| {
        expected
            .get(key)
            .expect("the recorded entry holds each key")
    };
    assert_eq!(at("blocks"), wanted("blocks"), "{row:?}");
    assert_eq!(found_pair(at("bound")), pair(wanted("bound")), "{row:?}");
    assert_eq!(found_pair(at("aa")), pair(wanted("aa")), "{row:?}");
    let tolerance = read(at("tolerance")).map(f64::from_bits);
    assert!(
        meets(bits(wanted("tolerance")), tolerance, arm),
        "{row:?} gives the tolerance {tolerance:?} under the comparison {arm:?}"
    );
    assert_eq!(at("floor"), wanted("floor"), "{row:?}");
    assert_eq!(texts(at("reasons")), texts(wanted("reasons")), "{row:?}");
}

#[test]
fn each_recorded_stratum_gives_the_recorded_bound_entry_under_the_hosts_comparison() {
    let arm = arm();
    let (mut entries, mut faults) = (0, 0);
    for row in rows("member_bound") {
        let expected = items(row).last().expect("a row ends with its entry");
        if raises(expected) {
            faulted(bound_of(row), row);
            faults += 1;
        } else {
            assert_entry(
                expected,
                &bound_of(row).expect("a stratum of the shape"),
                row,
                arm,
            );
            entries += 1;
        }
    }
    assert!(
        entries > 0 && faults > 0,
        "the rows hold entries and faults"
    );
}

#[test]
fn each_stratum_whose_horizon_or_power_is_no_such_number_is_a_fault_where_the_script_gives_an_entry()
 {
    let mut kinds = [false; 2];
    for row in rows("differences") {
        let expected = items(row).last().expect("a row ends with its entry");
        assert!(!raises(expected), "the script gives an entry: {row:?}");
        let sentence = faulted(bound_of(row), row).to_string();
        let kind = ["the horizon block count ", "the declared power "]
            .iter()
            .position(|start| sentence.starts_with(start));
        let Some(kind) = kind else {
            panic!("a fault of the horizon or the power, not {sentence}");
        };
        kinds[kind] = true;
    }
    assert_eq!(kinds, [true; 2], "the rows hold both kinds of fault");
}

#[test]
fn each_recorded_entry_gives_the_recorded_verdict() {
    for row in rows("decide") {
        let [entry, expected] = items(row) else {
            panic!("an entry and its verdict, not {row:?}");
        };
        match expected {
            Value::String(verdict) => {
                assert_eq!(
                    decide(entry).expect("an entry of the shape"),
                    verdict.to_string(),
                    "{row:?}"
                );
            }
            _ => {
                assert!(raises(expected), "a verdict or a raise, not {expected:?}");
                faulted(decide(entry), row);
            }
        }
    }
}

#[test]
fn decide_reads_its_bound_against_the_tolerance_at_both_equalities() {
    let at = |bound: &str, reasons: &str| {
        decide(&value(&format!(
            r#"{{"bound": {bound}, "tolerance": 0.1, "reasons": {reasons}}}"#
        )))
        .expect("an entry of the shape")
    };
    assert_eq!(at("[-0.2, 0.1]", "[]"), PASS);
    assert_eq!(at("[0.1, 0.3]", "[]"), UNDECIDED);
    assert_eq!(at("[0.10000001, 0.3]", "[]"), REGRESSION);
    assert_eq!(at("[-0.2, null]", "[]"), UNDECIDED);
    assert_eq!(at("[null, 0.05]", "[]"), PASS);
    assert_eq!(at("[null, 0.3]", "[]"), UNDECIDED);
    assert_eq!(at("[0.5, 0.6]", r#"["a reason"]"#), UNDECIDED);
    let untoleranced = value(r#"{"bound": [0.5, 0.6], "tolerance": null, "reasons": []}"#);
    assert_eq!(
        decide(&untoleranced).expect("an entry of the shape"),
        UNDECIDED
    );
}

#[test]
fn each_recorded_comparison_gives_the_recorded_entries_in_order() {
    for row in rows("bound_entries") {
        let [bounds, expected] = items(row) else {
            panic!("bounds and their entries, not {row:?}");
        };
        if raises(expected) {
            faulted(bound_entries(bounds), row);
            continue;
        }
        let found: Vec<Value> = bound_entries(bounds)
            .expect("bounds of the shape")
            .iter()
            .map(|(key, entry)| Value::Array(vec![Value::String(key.clone()), entry.clone()]))
            .collect();
        assert_eq!(found, items(expected), "{row:?}");
    }
}

fn control(found: (Option<&'static str>, Vec<Text>)) -> Value {
    let (observed, reasons) = found;
    Value::Array(vec![
        observed.map_or(Value::Null, |word| Value::String(Text::from(word))),
        Value::Array(reasons.into_iter().map(Value::String).collect()),
    ])
}

#[test]
fn each_recorded_comparison_gives_the_recorded_aa_control() {
    for row in rows("aa_control") {
        let [_, bounds, expected] = items(row) else {
            panic!("a name, bounds and the control, not {row:?}");
        };
        if raises(expected) {
            faulted(aa_control(bounds), row);
        } else {
            let found = aa_control(bounds).expect("bounds of the shape");
            assert_eq!(control(found), *expected, "{row:?}");
        }
    }
}

fn tail() -> f64 {
    0.05 / (2.0 * FAMILY.len() as f64)
}

fn block(d: f64, arms: &str) -> Value {
    let positions: Vec<String> = arms
        .chars()
        .map(|arm| {
            let x = if arm == 'A' { 1.0 } else { d.exp() };
            format!(r#"{{"arm": "{arm}", "outcomes": {{"rto": {x:?}}}}}"#)
        })
        .collect();
    value(&format!(r#"{{"positions": [{}]}}"#, positions.join(", ")))
}

fn missing() -> Value {
    value(r#"{"positions": [{"arm": "A", "outcomes": {}}]}"#)
}

struct Blocks {
    null: Vec<Value>,
    pilot: Vec<Value>,
    held_out: Vec<Value>,
    degraded: usize,
}

impl Blocks {
    fn new(horizon: usize) -> Self {
        Self {
            null: Vec::new(),
            pilot: [-1.0, 0.0, 1.0].map(|d| block(d, "ABBA")).to_vec(),
            held_out: vec![block(0.0, "ABBA"); horizon],
            degraded: 0,
        }
    }

    fn sets(&self) -> Sets<'_> {
        fn plain(blocks: &[Value]) -> Vec<(&Value, bool)> {
            blocks.iter().map(|block| (block, false)).collect()
        }
        let held_out = self
            .held_out
            .iter()
            .enumerate()
            .map(|(at, block)| (block, at < self.degraded))
            .collect();
        [plain(&self.null), plain(&self.pilot), held_out]
    }

    fn entry(&self, field: &str, row: &str, horizon: u64, tail: f64) -> Result<Object, Refusal> {
        let (field, row) = (value(field), value(row));
        let horizon = Value::Integer(horizon.into());
        let stratum = Stratum {
            horizon: &horizon,
            supplied: self.held_out.len() as u64,
            power: &Value::Float(0.9),
            name: &Text::from("s"),
            shared: &[],
        };
        let rto = Text::from("rto");
        member_bound(&self.sets(), &rto, None, &field, &row, tail, &stratum)
    }

    fn bound(&self, field: &str, row: &str, horizon: u64) -> Object {
        self.entry(field, row, horizon, tail())
            .expect("a stratum of the shape")
    }
}

const LOWER: &str = r#"{"unit": "s", "direction": "lower"}"#;

fn effect_row(unit: &str) -> String {
    format!(
        r#"{{"unit": "{unit}", "smallest_effect": {:?}}}"#,
        2.3f64.exp_m1()
    )
}

fn reasons(entry: &Object) -> Vec<String> {
    texts(entry.get("reasons").expect("an entry holds its reasons"))
        .iter()
        .map(Text::to_string)
        .collect()
}

#[test]
fn the_fixed_horizon_must_reach_the_planning_power_itself() {
    let tail = tail();
    assert_eq!(pilot_floor(tail, 0.9, 1.0, 2.3).expect("a floor"), Some(9));
    let q = exceedance(1.0, 2.3);
    let power = |n| sign_power(n, order_rank(n, tail).expect("a rank"), q).expect("a power");
    assert!(power(12) < 0.9);
    assert!(power(13) >= 0.9);
    for (horizon, flagged) in [(12, true), (13, false)] {
        let found = Blocks::new(horizon).bound(LOWER, &effect_row("s"), horizon as u64);
        assert_eq!(found.get("floor"), Some(&Value::Integer(9u64.into())));
        let Some(Value::Float(tolerance)) = found.get("tolerance") else {
            panic!("a tolerance, not {found:?}");
        };
        assert!((tolerance - 2.3).abs() < 5e-8, "{tolerance}");
        let reached = reasons(&found).iter().any(|r| r.contains("planning power"));
        assert_eq!(reached, flagged, "{horizon}: {found:?}");
    }
}

fn held_out_count(entry: &Object) -> &Value {
    let Some(Value::Object(blocks)) = entry.get("blocks") else {
        panic!("an entry holds its block counts, not {entry:?}");
    };
    blocks.get("held-out").expect("a held-out count")
}

/// A degraded block keeps its contrast where neither the field's nor the row's unit is timed, and the row's
/// timed unit alone drops it.
#[test]
fn a_degraded_block_of_an_untimed_member_keeps_its_contrast() {
    let mut blocks = Blocks::new(13);
    blocks.degraded = 1;
    let untimed = r#"{"unit": "requests", "direction": "lower"}"#;
    let kept = blocks.bound(untimed, &effect_row("requests"), 13);
    assert_eq!(held_out_count(&kept), &Value::Integer(13u64.into()));
    assert_eq!(reasons(&kept), Vec::<String>::new());
    let dropped = blocks.bound(untimed, &effect_row("s"), 13);
    assert_eq!(held_out_count(&dropped), &Value::Integer(12u64.into()));
    assert_eq!(
        reasons(&dropped),
        ["12 of the fixed horizon's 13 held-out blocks hold a usable value"]
    );
}

/// The A/A bound is two nulls where a usable null block holds no value, and the order bound of the null
/// contrasts where each holds one.
#[test]
fn the_aa_bound_is_two_nulls_where_a_null_block_holds_no_usable_value() {
    let mut blocks = Blocks::new(13);
    blocks.null = (0..10)
        .map(|i| block(0.01 * (i - 5) as f64, "ABBA"))
        .collect();
    let bounded = blocks.bound(LOWER, &effect_row("s"), 13);
    assert!(
        matches!(bounded.get("aa"), Some(Value::Array(sides)) if matches!(sides.as_slice(), [Value::Float(_), Value::Float(_)])),
        "{bounded:?}"
    );
    blocks.null[0] = missing();
    let short = blocks.bound(LOWER, &effect_row("s"), 13);
    assert_eq!(short.get("aa"), Some(&value("[null, null]")));
    assert_eq!(
        reasons(&short),
        ["9 of the 10 usable null blocks hold a usable value"]
    );
}

/// Pilot blocks whose positions all run arm B give contrasts and no arm A value, so the tolerance stays
/// unset with that reason alone.
#[test]
fn pilot_contrasts_without_an_arm_a_value_set_no_tolerance() {
    let mut blocks = Blocks::new(13);
    let taken = blocks.bound(LOWER, &effect_row("s"), 13);
    assert!(
        matches!(taken.get("tolerance"), Some(Value::Float(_))),
        "{taken:?}"
    );
    assert_eq!(reasons(&taken), Vec::<String>::new());
    blocks.pilot = [-1.0, 0.0, 1.0].map(|d| block(d, "BBBB")).to_vec();
    let found = blocks.bound(LOWER, &effect_row("s"), 13);
    assert_eq!(found.get("tolerance"), Some(&Value::Null));
    assert_eq!(
        reasons(&found),
        ["no exact pilot arm A value sets the tolerance"]
    );
}

#[test]
fn a_horizon_above_max_cells_is_a_fault_and_one_at_it_gives_its_entry() {
    let blocks = Blocks::new(13);
    let at = blocks
        .entry(LOWER, &effect_row("s"), MAX_CELLS, tail())
        .expect("a horizon of MAX_CELLS");
    assert_eq!(
        reasons(&at),
        ["s holds 13 held-out blocks, not the fixed horizon's 4096"]
    );
    let above = blocks
        .entry(LOWER, &effect_row("s"), MAX_CELLS + 1, tail())
        .expect_err("a horizon above MAX_CELLS");
    assert_eq!(
        (above.kind(), above.sentence().to_string()),
        (
            Kind::Fault,
            "the horizon block count 4097 is above 4096".to_owned()
        )
    );
    let untoleranced = r#"{"unit": "s", "smallest_effect": null}"#;
    for horizon in [MAX_CELLS + 1, u64::MAX] {
        let above = blocks
            .entry(LOWER, untoleranced, horizon, tail())
            .expect_err("a horizon above MAX_CELLS and no tolerance");
        assert_eq!(
            (above.kind(), above.sentence().to_string()),
            (
                Kind::Fault,
                format!("the horizon block count {horizon} is above 4096")
            )
        );
    }
}

#[test]
fn a_fault_of_a_called_function_leaves_the_bound_with_its_sentence() {
    let same = |found: Result<Object, Refusal>, called: Refusal| {
        let found = found.expect_err("the called function's fault");
        assert_eq!(
            (found.kind(), found.sentence()),
            (Kind::Fault, called.sentence())
        );
    };
    let mut blocks = Blocks::new(13);
    blocks.held_out[0] = value(r#"{"positions": 1}"#);
    let rto = Text::from("rto");
    let direction = Value::String(Text::from("lower"));
    let called = super::block_contrast(&blocks.held_out[0], &rto, None, &direction)
        .expect_err("a block outside the shape");
    same(blocks.entry(LOWER, &effect_row("s"), 13, tail()), called);
    let blocks = Blocks::new(13);
    let text_effect = r#"{"unit": "s", "smallest_effect": "0.5"}"#;
    let called = super::tolerance_of(&Value::String(Text::from("0.5")), 1.0, &direction)
        .expect_err("an effect of text");
    same(blocks.entry(LOWER, text_effect, 13, tail()), called);
    let unscored = r#"{"unit": "s", "smallest_effect": null}"#;
    let called = super::order_bound(&[(0.0, 0.0)], f64::NAN).expect_err("a tail of NaN");
    same(blocks.entry(LOWER, unscored, 13, f64::NAN), called);
    assert!(blocks.entry(LOWER, unscored, 13, tail()).is_ok());
}

fn nested(entries: &[(&str, &str)]) -> Value {
    let rows: Vec<String> = entries
        .iter()
        .map(|(key, entry)| format!(r#""{key}": {entry}"#))
        .collect();
    value(&format!(
        r#"{{"warm-takeover": {{"idle": {{{}}}}}}}"#,
        rows.join(", ")
    ))
}

fn aa_entry(aa: &str) -> String {
    format!(r#"{{"aa": {aa}, "tolerance": 0.1, "blocks": {{"held-out": 12}}}}"#)
}

#[test]
fn a_comparison_without_an_aa_bound_leaves_the_aa_control_unreached() {
    let none = nested(&[("rto", &aa_entry("null")), ("goodput", &aa_entry("null"))]);
    assert_eq!(
        aa_control(&none).expect("bounds of the shape"),
        (
            None,
            vec![Text::from(
                "the campaign holds no A/A null block with a usable value"
            )]
        )
    );
    let one = nested(&[
        ("rto", &aa_entry("[0.0, 0.05]")),
        ("goodput", &aa_entry("null")),
    ]);
    let (observed, reasons) = aa_control(&one).expect("bounds of the shape");
    assert_eq!(observed, None);
    assert_eq!(
        reasons,
        ["the entries ['warm-takeover/idle/goodput'] hold held-out contrasts but no A/A contrast"]
    );
    let one = nested(&[("rto", &aa_entry("[0.0, 0.05]"))]);
    assert_eq!(
        aa_control(&one).expect("bounds of the shape"),
        (Some("null"), vec![])
    );
}

#[test]
fn the_aa_control_reads_each_bound_against_zero_and_the_tolerance_at_both_edges() {
    for (aa, expected) in [
        ("[0.0, 0.05]", Some("null")),
        ("[-0.05, 0.0]", Some("null")),
        ("[-0.05, -0.01]", Some("not-null")),
        ("[0.01, 0.05]", Some("not-null")),
        ("[-0.1, 0.1]", Some("null")),
        ("[-0.1, 0.10000001]", None),
    ] {
        let bounds = nested(&[("rto", &aa_entry(aa))]);
        let (observed, _) = aa_control(&bounds).expect("bounds of the shape");
        assert_eq!(observed, expected, "{aa}");
    }
}

fn committed_frame() -> &'static Value {
    let row = rows("member_keys").first().expect("a row");
    match items(row) {
        [Value::String(name), frame, ..] if *name == "committed" => frame,
        other => panic!("the first row reads the committed frame, not {other:?}"),
    }
}

fn keys_of(class: &str, contrast: &str) -> BTreeSet<String> {
    let (class, contrast) = (Value::String(class.into()), Value::String(contrast.into()));
    member_keys(committed_frame(), &class, &contrast)
        .expect("the committed frame")
        .iter()
        .map(Text::to_string)
        .collect()
}

#[test]
fn a_class_contrast_bounds_no_warm_only_member_on_a_warm_class() {
    let cold: BTreeSet<String> = [
        "first_safe_hit",
        "sustained_fill_readiness",
        "rto",
        "origin_demand",
        "goodput",
        "peak_ram",
        "fill_latency",
    ]
    .map(String::from)
    .into();
    assert_eq!(keys_of(COLD, "revision"), cold);
    let warm = keys_of("warm-takeover", "revision");
    let only: BTreeSet<String> = warm.difference(&cold).cloned().collect();
    let levels = ["50", "90", "99"].map(|level| format!("{RETAINED}/{level}"));
    let expected: BTreeSet<String> = levels
        .into_iter()
        .chain([WARM_ONLY[1].to_owned()])
        .collect();
    assert_eq!(only, expected);
    assert_eq!(keys_of("warm-takeover", "class"), cold);
}

fn fired(name: &str) -> Vec<Vec<String>> {
    rows(name)
        .iter()
        .filter_map(|row| {
            let expected = items(row).last().expect("a row ends with its result");
            let reasons = match (name, expected) {
                (_, Value::Object(found)) if found.get("raises").is_some() => return None,
                ("member_bound", Value::Object(found)) => found.get("reasons")?,
                ("aa_control", Value::Array(control)) => control.get(1)?,
                _ => return None,
            };
            Some(texts(reasons).iter().map(Text::to_string).collect())
        })
        .collect()
}

fn alone(name: &str, start: &str) {
    assert!(
        fired(name)
            .iter()
            .any(|reasons| reasons.len() == 1 && reasons[0].starts_with(start)),
        "no row of {name} holds a reason starting {start:?} alone"
    );
}

#[test]
fn each_reason_of_a_bound_and_of_the_aa_control_fires_alone_in_a_recorded_row() {
    for start in [
        "9 of the 10 usable null blocks",
        "3 of the 4 usable pilot blocks",
        "the statistics version declares no horizon block count",
        "warm-takeover/idle holds 12 held-out blocks, not the fixed horizon's 13",
        "12 of the fixed horizon's 13 held-out blocks",
        "the policy declares no smallest effect for rto",
        "a censored pilot value",
        "no exact pilot arm A value",
        "the smallest effect -0.5 makes no finite positive tolerance",
        "fewer than two exact pilot contrasts",
        "no horizon up to 4096 blocks",
        "the fixed horizon of 8 blocks is under the pilot floor of 9",
        "the fixed horizon of 12 blocks reaches a planning power of 0.8786, under the declared 0.9",
    ] {
        alone("member_bound", start);
    }
    for start in [
        "the campaign holds no A/A null block",
        "the entries [",
        "the A/A bounds on ['warm-takeover/idle/rto'] are unbounded",
        "the A/A bounds on ['warm-takeover/idle/rto'] reach past",
    ] {
        alone("aa_control", start);
    }
}
