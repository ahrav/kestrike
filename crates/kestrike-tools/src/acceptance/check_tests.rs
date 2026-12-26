use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support::{Listed, edited, names_context, starts};
use crate::acceptance::{ROWS, SUBJECT, Table};
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::test_support::{items, members as object};
use crate::text::Text;

static VALUES: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("check_recorded.json"))
        .expect("the recorded rows are JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded rows are an object, not {other:?}"),
    }
});

/// The frame's classes with `reboot` added, which the row `the frame holds a reboot class` records.
const REBOOT: [&str; 4] = [
    "warm-takeover",
    "same-host-restart",
    "volume-loss-control",
    "reboot",
];

/// The package kinds without `residuals`, which the row `293 kinds lacking residuals` records.
const WITHOUT_RESIDUALS: [&str; 4] = ["safety", "containment", "retention", "progress"];

/// The frame's classes with `reboot` added twice, which the row `294 frame classes with reboot
/// twice` records.
const REBOOT_TWICE: [&str; 5] = [
    "warm-takeover",
    "same-host-restart",
    "volume-loss-control",
    "reboot",
    "reboot",
];

/// The package kinds without `residuals` and with `progress` twice, which the row `293 kinds
/// lacking residuals with progress twice` records.
const WITHOUT_RESIDUALS_PROGRESS_TWICE: [&str; 5] =
    ["safety", "containment", "retention", "progress", "progress"];

/// The package kinds with `progress` twice, which the row `293 kinds with progress twice pass`
/// records.
const PROGRESS_TWICE: [&str; 6] = [
    "safety",
    "containment",
    "retention",
    "progress",
    "residuals",
    "progress",
];

const PROGRESS: [&str; 9] = [
    "first_safe_hit",
    "full_load_readiness",
    "cold_refill",
    "origin_excess",
    "hit_latency",
    "fill_latency",
    "l_data_ratio",
    "candidate_validation",
    "activation_cpu",
];

/// [`ROWS`](crate::acceptance::ROWS) with the fields `side_list_peak` and `retained_hit_recovery`,
/// which have no cells, read under `progress`.
const WITHOUT_CELLS: Table = &[
    ("retention", &TERMS),
    (
        "progress",
        &[
            "first_safe_hit",
            "full_load_readiness",
            "cold_refill",
            "origin_excess",
            "hit_latency",
            "fill_latency",
            "l_data_ratio",
            "candidate_validation",
            "activation_cpu",
            "side_list_peak",
            "retained_hit_recovery",
        ],
    ),
    ("conservation", &["peak_ram", "engine_charge"]),
];

/// [`ROWS`](crate::acceptance::ROWS) with the cell `capture_duration` read under `progress`.
const CAPTURE_DURATION: Table = &[
    ("retention", &TERMS),
    (
        "progress",
        &[
            "first_safe_hit",
            "full_load_readiness",
            "cold_refill",
            "origin_excess",
            "hit_latency",
            "fill_latency",
            "l_data_ratio",
            "candidate_validation",
            "activation_cpu",
            "capture_duration",
        ],
    ),
    ("conservation", &["peak_ram", "engine_charge"]),
];

/// [`ROWS`](crate::acceptance::ROWS) with the term `certified_cut`, which has no cells, read under
/// `conservation`.
const CERTIFIED_CUT: Table = &[
    ("retention", &TERMS),
    ("progress", &PROGRESS),
    (
        "conservation",
        &["peak_ram", "engine_charge", "certified_cut"],
    ),
];

fn rows() -> &'static [Value] {
    items(VALUES.get("rows").expect("the values file holds rows"))
}

fn name(row: &Object) -> &str {
    text(row.get("row").expect("a row has a name"))
        .to_str()
        .expect("a row's name is UTF-8")
}

fn row(name_of: &str) -> &'static Object {
    rows()
        .iter()
        .map(object)
        .find(|row| name(row) == name_of)
        .unwrap_or_else(|| panic!("the values file holds the row {name_of}"))
}

/// `set_form` writes `names` in code point order, the form the values file gives a set.
fn set_form(names: &[&str]) -> Value {
    let mut names = names.to_vec();
    names.sort_unstable();
    words(&names)
}

/// `rows_form` writes a table of rows as the values file records it: each column with its fields
/// in code point order.
fn rows_form(table: Table) -> Value {
    let mut form = Object::new();
    for &(column, fields) in table {
        form.insert(column, set_form(fields));
    }
    Value::Object(form)
}

/// `sorted_rows` writes a recorded table of rows with each column's fields in code point order.
fn sorted_rows(recorded: &Value) -> Value {
    let mut form = Object::new();
    for (column, fields) in object(recorded).iter() {
        let mut names: Vec<&str> = items(fields)
            .iter()
            .map(|field| text(field).to_str().expect("a field is UTF-8"))
            .collect();
        names.sort_unstable();
        form.insert(column.clone(), words(&names));
    }
    Value::Object(form)
}

/// `context_for` returns the record and the context of `row`: its edits applied, and each table it
/// replaces set to a matching constant. `classes` and `kinds` match in order; `rows` match after
/// sorting each column's fields.
fn context_for(row: &Object) -> (Value, Context) {
    let (record, mut ctx) = edited(items(row.get("edits").expect("a row holds its edits")));
    let Some(tables) = row.get("tables") else {
        return (record, ctx);
    };
    for (table, recorded) in object(tables).iter() {
        match table.to_str() {
            Some("classes") => {
                ctx.classes = [&REBOOT[..], &REBOOT_TWICE]
                    .into_iter()
                    .find(|&classes| *recorded == words(classes))
                    .unwrap_or_else(|| panic!("{}: no constant holds the classes", name(row)));
            }
            Some("kinds") => {
                ctx.kinds = [
                    &WITHOUT_RESIDUALS[..],
                    &WITHOUT_RESIDUALS_PROGRESS_TWICE,
                    &PROGRESS_TWICE,
                ]
                .into_iter()
                .find(|&kinds| *recorded == words(kinds))
                .unwrap_or_else(|| panic!("{}: no constant holds the kinds", name(row)));
            }
            Some("rows") => {
                ctx.rows = [WITHOUT_CELLS, CERTIFIED_CUT, CAPTURE_DURATION]
                    .into_iter()
                    .find(|&table| rows_form(table) == sorted_rows(recorded))
                    .unwrap_or_else(|| panic!("{}: no constant holds the rows", name(row)));
            }
            other => panic!("{}: the table {other:?}", name(row)),
        }
    }
    (record, ctx)
}

fn lists(gates: Vec<Text>, unrun: Vec<Text>) -> Value {
    let mut lists = Object::new();
    lists.insert(
        "gates",
        Value::Array(gates.into_iter().map(Value::String).collect()),
    );
    lists.insert(
        "unrun",
        Value::Array(unrun.into_iter().map(Value::String).collect()),
    );
    Value::Object(lists)
}

const PINS: &str = "malformed acceptance record: the record pins are not the committed frame, \
                    statistics, policy and sizing worksheet";

/// The values file records only [`PINS`] when the library appends `: records.` details for missing
/// or mismatched pins.
fn recorded_sentence(sentence: &Text) -> Text {
    match sentence.to_str() {
        Some(found)
            if found
                .strip_prefix(PINS)
                .is_some_and(|named| named.starts_with(": records.")) =>
        {
            Text::from(PINS)
        }
        _ => sentence.clone(),
    }
}

/// `outcome` writes a result as the values file records it: `result` with both lists, `refused`
/// with the sentence, or `raised` for a fault, whose class the library leaves unnamed.
fn outcome(result: Result<(Vec<Text>, Vec<Text>), Refusal>) -> Value {
    let mut outcome = Object::new();
    match result {
        Ok((gates, unrun)) => outcome.insert("result", lists(gates, unrun)),
        Err(refusal) if refusal.kind() == Kind::Refused => {
            outcome.insert(
                "refused",
                Value::String(recorded_sentence(refusal.sentence())),
            );
        }
        Err(_) => outcome.insert("raised", Value::Null),
    }
    Value::Object(outcome)
}

fn result_of(row: &Object) -> Result<(Vec<Text>, Vec<Text>), Refusal> {
    let (record, ctx) = context_for(row);
    check(&record, &ctx)
}

fn run(row: &Object) -> Value {
    outcome(result_of(row))
}

/// The exception classes a recorded `raised` outcome may name; the replay compares each such
/// outcome as `{"raised": null}`.
const RAISED: [&str; 3] = ["KeyError", "TypeError", "AttributeError"];

fn expected(row: &Object) -> Value {
    let outcome = row.get("expected").expect("a row holds its outcome");
    let entries: Vec<_> = object(outcome).iter().collect();
    let [(key, value)] = entries.as_slice() else {
        panic!("{} records the outcome {outcome:?}", name(row));
    };
    match (key.to_str(), value) {
        (Some("result"), Value::Object(_)) | (Some("refused"), Value::String(_)) => outcome.clone(),
        (Some("raised"), Value::String(class)) if RAISED.iter().any(|&at| *class == at) => {
            let mut raised = Object::new();
            raised.insert("raised", Value::Null);
            Value::Object(raised)
        }
        _ => panic!("{} records the outcome {outcome:?}", name(row)),
    }
}

fn kind_of(outcome: &Value) -> &str {
    let entries: Vec<_> = object(outcome).iter().collect();
    entries[0].0.to_str().expect("an outcome's key is UTF-8")
}

fn refusal(row: &Object) -> &Text {
    let outcome = row.get("expected").expect("a row holds its outcome");
    text(
        object(outcome)
            .get("refused")
            .unwrap_or_else(|| panic!("{} records a refusal", name(row))),
    )
}

/// The library writes this row's source name with the code point U+0378 itself, where the
/// interpreter writes its escape.
const UNASSIGNED: &str = "339 an uncited source named with an unassigned code point";

/// A frame class's `cold` of `0` beside a class `cold` of `false`: the interpreter refuses it at
/// the class check, and the library's class check faults on a frame `cold` that is no boolean.
const COLD_ZERO: &str = "253 a frame class cold of 0 through check";

fn stated(row: &Object) -> bool {
    [UNASSIGNED, COLD_ZERO].contains(&name(row))
}

#[test]
fn each_row_gives_the_recorded_sentence_lists_or_fault() {
    let mut differing = Vec::new();
    for row in rows().iter().map(object) {
        if stated(row) {
            continue;
        }
        let outcome = run(row);
        if outcome != expected(row) {
            differing.push(format!("{}: {outcome:?}", name(row)));
        }
    }
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
    assert_eq!(rows().len(), 261, "the count of recorded rows");
    let names: std::collections::BTreeSet<&str> = rows().iter().map(object).map(name).collect();
    assert_eq!(names.len(), rows().len(), "each row has its own name");
}

#[test]
fn the_recorded_lists_are_those_of_the_recorded_record_and_context() {
    let recorded = VALUES
        .get("lists")
        .expect("the values file holds the lists");
    let committed = row("the committed record");
    assert!(items(committed.get("edits").expect("edits")).is_empty());
    assert_eq!(
        object(&expected(committed)).get("result"),
        Some(recorded),
        "the row of no edits records the lists"
    );
    assert_eq!(
        object(&run(committed)).get("result"),
        Some(recorded),
        "the library gives the lists"
    );
    let counted = |key: &str| items(object(recorded).get(key).expect("a list")).len();
    assert_eq!((counted("gates"), counted("unrun")), (98, 68));
}

/// For `COLD_ZERO`, the script reports a class-check refusal and the library returns
/// `Kind::Fault`; the control row of no edits, whose frame `cold` is `false`, passes in both.
#[test]
fn a_frame_class_cold_of_0_passes_through_check_as_a_fault() {
    let recorded = refusal(row(COLD_ZERO));
    assert_eq!(
        *recorded,
        "malformed acceptance record: class host-loss is cold exactly when its frame class is the \
         volume-loss control"
    );
    let fault = result_of(row(COLD_ZERO)).expect_err("the row is refused");
    assert_eq!(fault.kind(), Kind::Fault);
    assert!(result_of(row(BASE)).is_ok());
    assert_eq!(apart(row(COLD_ZERO), row(BASE)), 1);
}

/// The version's high bound is 2⁶⁴ − 1: the recorded row of 2⁶⁴ is refused, and the record with
/// the version 2⁶⁴ − 1 gives the lists of the committed record.
#[test]
fn a_version_of_2_to_the_64_is_refused_and_one_below_it_passes() {
    let version = |version: u128| {
        json::parse(&format!(r#"["set", ["record", "version"], {version}]"#)).expect("JSON")
    };
    let refused = row("282 version 2 to the 64");
    assert_eq!(edits_of(refused), [version(u128::from(u64::MAX) + 1)]);
    assert_eq!(run(refused), expected(refused));
    assert_eq!(
        *refusal(refused),
        "malformed acceptance record: record kind and version"
    );
    let (record, ctx) = edited(&[version(u128::from(u64::MAX))]);
    assert_eq!(outcome(check(&record, &ctx)), expected(row(BASE)));
}

/// The interpreter writes the unassigned code point U+0378 of a source name as `\u0378` and the
/// library writes the code point. The row of an assigned code point, U+0377, gives the recorded
/// sentence exactly.
#[test]
fn an_unassigned_code_point_in_a_source_name_is_written_as_itself() {
    let recorded = refusal(row(UNASSIGNED))
        .to_str()
        .expect("a recorded sentence is UTF-8");
    assert!(recorded.contains(r"['\u0378']"), "{recorded}");
    let library = outcome(result_of(row(UNASSIGNED)));
    let mut refused = Object::new();
    refused.insert(
        "refused",
        Value::String(Text::from(recorded.replace(r"\u0378", "\u{378}").as_str())),
    );
    assert_eq!(library, Value::Object(refused));
    let assigned = row("339 an uncited source named with an assigned code point");
    assert_eq!(run(assigned), expected(assigned));
    assert!(
        refusal(assigned)
            .to_str()
            .is_some_and(|at| at.contains("['\u{377}']"))
    );
}

/// The nine tables equal the recorded ones: the ordered tables member for member, and the three
/// that hold sets as sets.
#[test]
fn the_nine_tables_are_the_recorded_ones() {
    let recorded = VALUES
        .get("tables")
        .expect("the values file holds the tables");
    let mut frames = Object::new();
    for (class, frame_class) in FRAMES {
        frames.insert(class, Value::String(Text::from(frame_class)));
    }
    let mut tables = Object::new();
    tables.insert("PROPERTIES", set_form(&PROPERTIES));
    tables.insert("KEYS", set_form(&KEYS));
    tables.insert("FRAMES", Value::Object(frames));
    tables.insert("EXCLUSIONS", words(&EXCLUSIONS));
    tables.insert("NEVER", words(&NEVER));
    tables.insert("REOPEN", set_form(&REOPEN));
    tables.insert("INSUFFICIENT", words(&INSUFFICIENT));
    tables.insert("UNRUN", words(&UNRUN));
    tables.insert("ASSUMED", words(&ASSUMED));
    assert_eq!(Value::Object(tables), *recorded);
    for set in [&PROPERTIES[..], &KEYS, &REOPEN] {
        let mut held = set.to_vec();
        held.sort_unstable();
        held.dedup();
        assert_eq!(held.len(), set.len(), "{set:?} holds each member once");
    }
}

/// A values file that names another commit of the context fails `names_context`.
#[test]
fn the_values_file_names_the_context_file_and_its_commit() {
    names_context(&VALUES);
    let mut other = VALUES.clone();
    let Some(Value::Object(recorded)) = other.get_mut("recorded") else {
        panic!("the values file names its recording");
    };
    let Some(Value::Object(context)) = recorded.get_mut("context") else {
        panic!("the values file names its context");
    };
    context.insert("commit", Value::String(Text::from("0".repeat(40))));
    let named = std::panic::catch_unwind(|| names_context(&other));
    assert!(named.is_err(), "a values file of another commit is refused");
}

fn case_of(row: &Object) -> Option<&str> {
    row.get("case").and_then(|case| text(case).to_str())
}

/// `carried` replays the rows of one case of the self-test and returns their outcomes. Each row
/// must match its recorded outcome, and for a row with `contains`, the library's refusal sentence
/// must hold that text.
fn carried(case: &str, calls: usize) -> Vec<Value> {
    let held: Vec<&Object> = rows()
        .iter()
        .map(object)
        .filter(|row| case_of(row) == Some(case))
        .collect();
    assert_eq!(held.len(), calls, "the calls of {case}");
    let mut outcomes = Vec::new();
    for row in held {
        let outcome = run(row);
        assert_eq!(outcome, expected(row), "{case}: {}", name(row));
        let contains = row.get("contains");
        assert_eq!(
            contains.is_some(),
            object(&outcome).get("refused").is_some(),
            "{case}: {} holds the self-test's text exactly where it is refused",
            name(row)
        );
        if let Some(contains) = contains {
            let sentence = object(&outcome)
                .get("refused")
                .map(text)
                .unwrap_or_else(|| panic!("{case}: {} is refused", name(row)));
            assert!(
                sentence.contains(text(contains)),
                "{case}: {} holds {contains:?}",
                name(row)
            );
        }
        outcomes.push(outcome);
    }
    outcomes
}

#[test]
fn the_owner_items_the_unrun_list_takes_must_still_be_named() {
    carried(
        "the_owner_items_the_unrun_list_takes_must_still_be_named",
        1,
    );
}

#[test]
fn the_record_quotes_each_ticket_under_its_own_receipt_identity() {
    let record = crate::acceptance::context_support::record();
    let origins: Vec<(&str, &str)> = object(record.get("sources").expect("the record's sources"))
        .iter()
        .map(|(source, held)| {
            let origin = text(object(held).get("origin").expect("a source's origin"));
            (
                source.to_str().expect("a source name is UTF-8"),
                origin.to_str().expect("an origin is UTF-8"),
            )
        })
        .collect();
    assert_eq!(
        origins,
        [
            ("cycles", "warm-cycle-histories"),
            ("components", "cross-model-invariants"),
            ("histories", "history-evidence"),
            ("proxies", "reset-and-reboot-packages"),
            ("packages", "reset-and-reboot-packages"),
            ("volume-loss", "volume-loss-separation"),
            ("comparisons", "takeover-comparison"),
        ]
    );
    carried(
        "the_record_quotes_each_ticket_under_its_own_receipt_identity",
        7,
    );
}

#[test]
fn a_simulation_source_never_fills_a_hardware_cell() {
    carried("a_simulation_source_never_fills_a_hardware_cell", 3);
}

#[test]
fn no_class_inherits_another_class_receipt() {
    carried("no_class_inherits_another_class_receipt", 17);
}

#[test]
fn the_cold_control_claims_no_retention_and_no_warm_class_cites_it() {
    carried(
        "the_cold_control_claims_no_retention_and_no_warm_class_cites_it",
        5,
    );
}

#[test]
fn warm_hardware_retention_accounts_for_damage_and_the_unprotected_suffix() {
    carried(
        "warm_hardware_retention_accounts_for_damage_and_the_unprotected_suffix",
        2,
    );
}

#[test]
fn retention_exclusions_and_the_outcomes_that_never_preserve_are_fixed() {
    carried(
        "retention_exclusions_and_the_outcomes_that_never_preserve_are_fixed",
        3,
    );
}

#[test]
fn a_store_restore_reopen_rests_on_namespace_and_coverage_evidence_alone() {
    carried(
        "a_store_restore_reopen_rests_on_namespace_and_coverage_evidence_alone",
        8,
    );
}

#[test]
fn the_component_records_bind_their_expected_case_families() {
    carried("the_component_records_bind_their_expected_case_families", 9);
}

/// The context's classes hold `reboot` beside the three frame classes.
#[test]
fn the_classes_hold_every_frame_class_the_frame_owns() {
    carried("the_classes_hold_every_frame_class_the_frame_owns", 1);
}

#[test]
fn each_evidence_kind_is_cited_or_declared_unrun_never_both() {
    carried(
        "each_evidence_kind_is_cited_or_declared_unrun_never_both",
        2,
    );
}

#[test]
fn the_record_pins_its_records_family_and_exclusions() {
    carried("the_record_pins_its_records_family_and_exclusions", 34);
}

/// The thirteen cases make 93 calls, of which 92 are refused and the committed record passes.
#[test]
fn the_carried_cases_make_93_calls_of_which_92_are_refused() {
    let held: Vec<&Object> = rows()
        .iter()
        .map(object)
        .filter(|row| case_of(row).is_some())
        .collect();
    let cases: std::collections::BTreeSet<&str> =
        held.iter().filter_map(|row| case_of(row)).collect();
    assert_eq!((held.len(), cases.len()), (93, 13));
    let refused = held
        .iter()
        .filter(|row| object(&expected(row)).get("refused").is_some())
        .count();
    assert_eq!(refused, 92);
}

fn gates_and_unrun(row: &Object) -> (Vec<Text>, Vec<Text>) {
    result_of(row).unwrap_or_else(|refusal| panic!("{} passes: {refusal:?}", name(row)))
}

/// The unrun domains own the lines they share with the owners' open items, and a class's `cold`
/// decides whether its retention stands among the unrun domains. Each control row the case names
/// changes one input and makes such a line appear.
#[test]
fn the_committed_record_checks_and_lists_its_gates_and_unrun_domains() {
    let committed = carried(
        "the_committed_record_checks_and_lists_its_gates_and_unrun_domains",
        1,
    );
    let (gates, unrun) = gates_and_unrun(row("the committed record"));
    assert_eq!(
        object(&committed[0]).get("result"),
        Some(&lists(gates.clone(), unrun.clone()))
    );
    Listed::asserted(&gates, &unrun);
    for control in [
        "364 a leg the manifest no longer lists stands among the gates",
        "360 a phase array without blocked gives no line",
        "361 the recovery an array without blocked gives no line",
        "364 an open item that names the reopen claim stands among the gates",
    ] {
        assert!(Listed::owned(&gates_and_unrun(row(control)).0), "{control}");
    }
    let warm = gates_and_unrun(row("371 a warm class without hardware retention")).1;
    assert!(warm.contains(&Text::from(
        "class same-host-restart cites no hardware evidence under retention"
    )));
}

/// `BASE` names the row of the unedited record and context.
const BASE: &str = "the committed record";

/// Each rule of [`check`] by its line in the script, the row where it fires alone, and a control
/// row that passes and differs from it in the one member the rule reads.
const RULES: [(u32, &str, &str); 28] = [
    (281, "an extra top-level key", BASE),
    (282, "another record version", BASE),
    (290, "another sizing worksheet", BASE),
    (293, "293 kinds lacking residuals", BASE),
    (294, "the frame holds a reboot class", BASE),
    (296, "a column out of order", BASE),
    (301, "301 sources an array", BASE),
    (
        307,
        "two cold classes",
        "307 a second warm class without a frame class passes",
    ),
    (308, "two classes of one frame class", BASE),
    (310, "310 a manifest package no class names", BASE),
    (313, "313 the volume-loss source credits a warm class", BASE),
    (316, "a term removed", BASE),
    (318, "an exclusion added", BASE),
    (319, "safe miss removed", BASE),
    (321, "a quantitative map that is no list", BASE),
    (324, "a family member left out", BASE),
    (327, "another reopen owner", BASE),
    (329, "coverage dropped", BASE),
    (333, "an unknown namespace record", BASE),
    (339, "339 an uncited source", BASE),
    (341, "histories name an unused record", BASE),
    (343, "343 the histories quote another ticket", BASE),
    (345, "a dropped manifest exclusion", BASE),
    (348, "a dropped unmeasured domain", BASE),
    (351, "a dropped assumption", BASE),
    (353, "another P-N-341", BASE),
    (362, "the owner items lack the reboot leg", BASE),
    (378, "378 rows reading a field without cells", BASE),
];

fn edits_of(row: &Object) -> &[Value] {
    items(row.get("edits").expect("a row holds its edits"))
}

/// `paths` groups the edits of `row` by the path each names, in the order first named.
fn paths(row: &Object) -> Vec<(String, Vec<Value>)> {
    let mut paths: Vec<(String, Vec<Value>)> = Vec::new();
    for edit in edits_of(row) {
        let path = json::line(&items(edit)[1]);
        match paths.iter_mut().find(|(at, _)| *at == path) {
            Some((_, edits)) => edits.push(edit.clone()),
            None => paths.push((path, vec![edit.clone()])),
        }
    }
    paths
}

/// `apart` counts the paths whose edits differ between two rows and the tables one of them
/// replaces otherwise than the other.
fn apart(one: &Object, other: &Object) -> usize {
    let (held, other_held) = (paths(one), paths(other));
    let of = |paths: &[(String, Vec<Value>)], path: &String| {
        paths
            .iter()
            .find(|(at, _)| at == path)
            .map(|(_, edits)| edits.clone())
    };
    let named: std::collections::BTreeSet<&String> = held
        .iter()
        .chain(&other_held)
        .map(|(path, _)| path)
        .collect();
    let edits = named
        .into_iter()
        .filter(|path| of(&held, path) != of(&other_held, path))
        .count();
    let table = |row: &Object, key: &str| {
        row.get("tables")
            .and_then(|at| object(at).get(key))
            .cloned()
    };
    let tables = ["classes", "kinds", "rows"]
        .into_iter()
        .filter(|&key| table(one, key) != table(other, key))
        .count();
    edits + tables
}

fn subject(line: u32) -> &'static str {
    match line {
        293 | 294 | 378 => "judge",
        362 => "owner report",
        _ => SUBJECT,
    }
}

/// Each rule gives the recorded sentence under its subject in its own row, its control row one
/// member apart passes, and each rule gives a sentence of its own.
#[test]
fn each_rule_fires_alone_beside_a_control_that_passes() {
    let mut sentences = std::collections::BTreeSet::new();
    for (line, refused, control) in RULES {
        let (refused, control) = (row(refused), row(control));
        assert_eq!(run(refused), expected(refused), "line {line}");
        let sentence = refusal(refused);
        let malformed = Text::from(format!("malformed {}: ", subject(line)).as_str());
        assert!(
            sentence.starts_with(&malformed),
            "line {line}: {sentence:?}"
        );
        assert!(
            sentences.insert(sentence.clone()),
            "line {line} has its own sentence"
        );
        assert!(
            result_of(control).is_ok(),
            "line {line}: {} passes",
            name(control)
        );
        assert_eq!(apart(refused, control), 1, "line {line}: {}", name(refused));
    }
}

#[test]
fn each_fault_fires_beside_a_control() {
    let with = |kind: &str| -> Vec<&Object> {
        rows()
            .iter()
            .map(object)
            .filter(|row| !stated(row) && kind_of(&expected(row)) == kind)
            .collect()
    };
    let (passing, refusing) = (with("result"), with("refused"));
    let faults = with("raised");
    for fault in &faults {
        assert_eq!(
            result_of(fault).map_err(|refusal| refusal.kind()),
            Err(Kind::Fault),
            "{} faults",
            name(fault)
        );
        let sentence = result_of(fault).expect_err("a fault row is refused");
        let pinned = ["the frame", "the statistics", "the policy"]
            .map(|kind| Text::from(format!("{kind} record holds no version").as_str()));
        assert!(
            sentence
                .sentence()
                .starts_with(&Text::from("the acceptance check "))
                || pinned.contains(sentence.sentence()),
            "{} names the acceptance check or the record pin",
            name(fault)
        );
        let controls = if name(fault).starts_with("order ") {
            &refusing
        } else {
            &passing
        };
        assert!(
            controls.iter().any(|control| apart(fault, control) == 1),
            "{} stands one member from a control",
            name(fault)
        );
    }
    assert_eq!(faults.len(), 40, "the count of fault rows");
}

/// Each row named `order` breaks two adjacent rules with the edits of their single rows, and
/// gives the outcome of the earlier rule's row.
const ORDER: [(&str, &str); 43] = [
    ("an extra top-level key", "another record version"),
    ("another sizing worksheet", "293 kinds lacking residuals"),
    (
        "293 kinds lacking residuals",
        "the frame holds a reboot class",
    ),
    ("the frame holds a reboot class", "a column out of order"),
    ("a column out of order", "301 no classes"),
    ("301 no classes", "packages quote cross-model-invariants"),
    (
        "packages quote cross-model-invariants",
        "an unknown frame class",
    ),
    ("an unknown frame class", "two cold classes"),
    ("two cold classes", "two classes of one frame class"),
    (
        "two classes of one frame class",
        "310 a manifest package no class names",
    ),
    (
        "310 a manifest package no class names",
        "313 the volume-loss source credits a warm class",
    ),
    (
        "313 the volume-loss source credits a warm class",
        "a term removed",
    ),
    ("a term removed", "an exclusion added"),
    ("an exclusion added", "safe miss removed"),
    ("safe miss removed", "a quantitative map that is no list"),
    (
        "a quantitative map that is no list",
        "a family member left out",
    ),
    ("a family member left out", "another reopen owner"),
    ("another reopen owner", "a table_id requirement"),
    ("a table_id requirement", "an unknown namespace record"),
    ("an unknown namespace record", "339 an uncited source"),
    ("339 an uncited source", "histories name an unused record"),
    (
        "histories name an unused record",
        "343 the histories quote another ticket",
    ),
    (
        "343 the histories quote another ticket",
        "a dropped manifest exclusion",
    ),
    (
        "a dropped manifest exclusion",
        "a dropped unmeasured domain",
    ),
    ("a dropped unmeasured domain", "an empty assumption"),
    ("an empty assumption", "another P-N-341"),
    ("another P-N-341", "the owner items lack the reboot leg"),
    (
        "the owner items lack the reboot leg",
        "378 rows reading a field without cells",
    ),
    ("another P-N-341", "354 a manifest package without unrun"),
    (
        "357 the qualification absent",
        "the owner items lack the reboot leg",
    ),
    (
        "the owner items lack the reboot leg",
        "365 the blocked cases absent",
    ),
    (
        "365 the blocked cases a list",
        "378 rows reading a field without cells",
    ),
    (
        "proxies relabelled hardware",
        "packages quote cross-model-invariants",
    ),
    (
        "an unknown frame class",
        "another package verdict under a column",
    ),
    ("an extra top-level key", "290 policy without version"),
    ("345 manifest exclusions absent", "345 excluded an array"),
    ("353 frame properties absent", "353 properties an array"),
    ("345 excluded an array", "345 manifest exclusions a number"),
    (
        "a quantitative map that is no list",
        "324 the policy family a number",
    ),
    (
        "345 an empty exclusion text",
        "345 manifest exclusions a number",
    ),
    ("a class excluded", "345 manifest exclusions a number"),
    ("345 manifest exclusions a number", "dropped staging owners"),
    (
        "a quantitative map that is no list",
        "324 the policy family absent",
    ),
];

fn tables_of(row: &Object) -> Object {
    row.get("tables")
        .map_or_else(Object::new, |at| object(at).clone())
}

#[test]
fn each_order_row_gives_the_earlier_rule_of_two_it_breaks() {
    let ordered: Vec<&Object> = rows()
        .iter()
        .map(object)
        .filter(|row| name(row).starts_with("order "))
        .collect();
    assert_eq!(ordered.len(), ORDER.len(), "each order row is listed");
    for (order, (earlier, later)) in ordered.into_iter().zip(ORDER) {
        let (earlier, later) = (row(earlier), row(later));
        let mut edits = edits_of(earlier).to_vec();
        edits.extend_from_slice(edits_of(later));
        assert_eq!(edits_of(order), edits.as_slice(), "{}", name(order));
        let mut tables = tables_of(earlier);
        for (key, table) in tables_of(later).iter() {
            tables.insert(key.clone(), table.clone());
        }
        assert_eq!(tables_of(order), tables, "{}", name(order));
        assert_eq!(run(order), expected(earlier), "{}", name(order));
        assert_ne!(expected(earlier), expected(later), "{}", name(order));
    }
}

fn count(lines: &[Text], line: &str) -> usize {
    lines.iter().filter(|&at| *at == line).count()
}

#[test]
fn each_state_gives_its_gates_and_unrun_domains() {
    let (gates, unrun) = gates_and_unrun(row(BASE));
    let twice = gates_and_unrun(row("364 an open item twice")).0;
    assert_eq!(count(&twice, "the protocol declares no blocks"), 2);
    assert_eq!(count(&gates, "the protocol declares no blocks"), 1);
    assert_eq!(
        gates_and_unrun(row("364 a listed open item twice")).0,
        gates
    );
    let empty = gates_and_unrun(row(
        "362 an empty open beside a manifest that lists no leg, phase or recovery",
    ));
    let open = crate::acceptance::context_support::context().open;
    let unopened: Vec<Text> = gates
        .iter()
        .filter(|&gate| !open.contains(gate))
        .cloned()
        .collect();
    assert_eq!(empty.0, unopened);
    assert!(starts(&unrun, "hit-gate phase ") && starts(&unrun, "package PK-1 leg "));
    assert!(!starts(&empty.1, "hit-gate phase ") && !starts(&empty.1, "package PK-1 leg "));
    let blocked = |name_of: &str| {
        gates_and_unrun(row(name_of))
            .0
            .into_iter()
            .filter(|gate| gate.contains(&Text::from(" model cases are blocked on ")))
            .collect::<Vec<_>>()
    };
    assert_eq!(blocked(BASE).len(), 2);
    assert!(blocked("365 no blocked case gives no line").is_empty());
    assert_eq!(
        blocked("365 blocked reasons true and 1 stand as one"),
        [Text::from("2 model cases are blocked on True")]
    );
    assert_eq!(
        blocked("365 blocked reasons stand in sorted order"),
        [
            Text::from("1 model cases are blocked on A"),
            Text::from("2 model cases are blocked on Z")
        ]
    );
    let read = "comparison row capture_duration is read under no column";
    assert_eq!(count(&unrun, read), 1);
    let cell = gates_and_unrun(row("382 rows reading a cell drop its unrun line")).1;
    assert_eq!(count(&cell, read), 0);
    let unscored = |gates: &[Text]| starts(gates, "class ");
    assert!(unscored(&gates));
    let framed = "every class has a frame class beside a manifest without packages";
    assert!(!unscored(&gates_and_unrun(row(framed)).0));
    let closed = |row_name: &str| {
        let unrun = gates_and_unrun(row(row_name)).1;
        ["namespace", "coverage"].map(|key| {
            count(
                &unrun,
                &format!("the reopen claim is closed: no {key} record of store-qualification"),
            )
        })
    };
    assert_eq!(closed(BASE), [1, 1]);
    assert_eq!(closed("383 the namespace requirement a list"), [0, 1]);
    assert_eq!(closed("383 both requirements lists"), [0, 0]);
    let line = "certified_cut is no comparison row, so no hardware citation measures it";
    let staged = gates_and_unrun(row(
        "380 a name that is a field and a stage stands once at its field's place",
    ))
    .1;
    assert_eq!(count(&staged, line), 1);
    let place = |unrun: &[Text]| unrun.iter().position(|at| *at == line);
    assert_eq!(place(&staged), place(&unrun));
}

const PROGRESS_THEN_CAPTURE: Table = &[ROWS[0], ROWS[1], ROWS[2], CAPTURE_DURATION[1]];

const CAPTURE_THEN_PROGRESS: Table = &[ROWS[0], CAPTURE_DURATION[1], ROWS[2], ROWS[1]];

const PROGRESS_THEN_WITHOUT_CELLS: Table = &[ROWS[0], ROWS[1], ROWS[2], WITHOUT_CELLS[1]];

const WITHOUT_CELLS_THEN_PROGRESS: Table = &[ROWS[0], WITHOUT_CELLS[1], ROWS[2], ROWS[1]];

fn with_rows(rows: Table) -> Value {
    let (record, mut ctx) = context_for(row(BASE));
    ctx.rows = rows;
    outcome(check(&record, &ctx))
}

/// Of two entries of one column in `ctx.rows`, `check` reads the first alone, for the unrun cells
/// and for rule 378.
#[test]
fn a_column_named_twice_in_the_rows_is_read_at_its_first_entry() {
    let base = expected(row(BASE));
    assert_eq!(with_rows(PROGRESS_THEN_CAPTURE), base);
    assert_eq!(
        with_rows(CAPTURE_THEN_PROGRESS),
        expected(row("382 rows reading a cell drop its unrun line"))
    );
    assert_eq!(with_rows(PROGRESS_THEN_WITHOUT_CELLS), base);
    assert_eq!(
        with_rows(WITHOUT_CELLS_THEN_PROGRESS),
        expected(row("378 rows reading a field without cells"))
    );
}

/// Rule 293 accepts a repeated `progress` when `ctx.kinds` includes `residuals`; when `residuals`
/// is missing, the refusal lists `progress` twice.
#[test]
fn a_repeated_class_stands_once_and_a_repeated_kind_twice() {
    for name_of in [
        "294 frame classes with reboot twice",
        "293 kinds lacking residuals with progress twice",
        "293 kinds with progress twice pass",
    ] {
        assert_eq!(run(row(name_of)), expected(row(name_of)), "{name_of}");
    }
    assert_eq!(
        refusal(row("294 frame classes with reboot twice")),
        refusal(row("the frame holds a reboot class"))
    );
    assert!(
        refusal(row("293 kinds lacking residuals with progress twice"))
            .contains(&Text::from("'progress', 'progress'"))
    );
    assert_eq!(
        expected(row("293 kinds with progress twice pass")),
        expected(row(BASE))
    );
}

/// A catalog record that another source's citation names as its item, a package verdict or a
/// comparison row, counts as cited, and a manifest exclusion whose owner is `null` passes while
/// `excluded` lacks its key. Rules 341 and 345 refuse a record that no citation names and an
/// exclusion with an owner dropped from `excluded`.
#[test]
fn the_kept_rows_of_341_and_345_pass_beside_a_row_that_refuses() {
    for (kept, refusing) in [
        (
            "341 a record named as a package verdict counts as cited",
            "histories name an unused record",
        ),
        (
            "341 a record named as a comparison item counts as cited",
            "histories name an unused record",
        ),
        (
            "345 a null manifest exclusion the record lacks passes",
            "a dropped manifest exclusion",
        ),
    ] {
        let (kept, refusing) = (row(kept), row(refusing));
        assert_eq!(run(kept), expected(kept), "{}", name(kept));
        assert_eq!(kind_of(&expected(kept)), "result", "{}", name(kept));
        assert_eq!(run(refusing), expected(refusing), "{}", name(refusing));
        assert_eq!(
            kind_of(&expected(refusing)),
            "refused",
            "{}",
            name(refusing)
        );
    }
}

fn own_fault(record: &Object, ctx: &Context) -> Refusal {
    let mut owner = Object::new();
    for (name, source) in object(record.get("sources").expect("sources")).iter() {
        if let Err(refusal) = check_source(name, source, record, ctx, &mut owner) {
            return refusal;
        }
    }
    for (name, class) in object(record.get("classes").expect("classes")).iter() {
        if let Err(refusal) = check_class(name, class, record, ctx) {
            return refusal;
        }
    }
    panic!("a source or a class of the record is refused");
}

#[test]
fn a_fault_of_a_source_or_a_class_is_the_refusal_check_returns() {
    for (edit, sentence) in [
        (
            r#"["delete", ["ctx", "quint", "tests"]]"#,
            "the acceptance check reads member 'tests' of the Quint manifest, which is no object or \
             holds no such member",
        ),
        (
            r#"["delete", ["ctx", "records", "frame", 0, "classes", "warm-takeover", "cold"]]"#,
            "the acceptance check reads member 'cold' of a frame class, which is no object or \
             holds no such member",
        ),
    ] {
        let (record, ctx) = edited(&[json::parse(edit).expect("JSON")]);
        let own = own_fault(object(&record), &ctx);
        assert_eq!(own.kind(), Kind::Fault, "{edit}");
        assert_eq!(own.sentence().to_str(), Some(sentence), "{edit}");
        assert_eq!(check(&record, &ctx), Err(own), "{edit}");
    }
}

/// Six recorded rows reach their read through `check`. An earlier rule of `check` stops at the
/// other three values, so the case calls the rule that holds each of those reads.
#[test]
fn a_value_that_a_rule_cannot_iterate_or_search_gives_the_fault_that_names_it() {
    let of = |named: &str| result_of(row(named)).err();
    let parsed = |document: &str| json::parse(document).expect("JSON");
    let none = Object::new();
    let sources = parsed(r#"{"s": {"judge": "obligation", "classes": 5}}"#);
    let classes = parsed(r#"{"c": {"evidence": {"model": {"safety": 5}}}}"#);
    let frame = parsed(r#"{"comparison": {"cells": 5}}"#);
    let (_, ctx) = edited(&[]);
    for (fault, read) in [
        (
            of("310 manifest packages a number beside classes without packages"),
            "iterates the manifest's packages",
        ),
        (
            obligations_apart(object(&sources), &none).err(),
            "iterates a source's classes",
        ),
        (
            of("324 the policy family a number"),
            "iterates the policy's family",
        ),
        (
            of("332 a namespace requirement of 5"),
            "iterates a reopen requirement",
        ),
        (
            cited(&none, object(&classes), &none, &[]).err(),
            "iterates a column's citations",
        ),
        (
            of("345 manifest exclusions a number"),
            "iterates the manifest's exclusions",
        ),
        (of("360 a phase that is a number"), "searches a phase"),
        (of("361 the recovery a number"), "searches the recovery"),
        (
            unread(&frame, &ctx, &mut Vec::new()).err(),
            "iterates the comparison's cells",
        ),
    ] {
        let sentence = format!("the acceptance check {read}, which is no text, array or object");
        let fault = fault.unwrap_or_else(|| panic!("{read} faults"));
        assert_eq!(
            (fault.kind(), fault.sentence().to_str()),
            (Kind::Fault, Some(sentence.as_str()))
        );
    }
}

#[test]
fn members_that_do_not_order_fault_ahead_of_the_policy_family_s_fault() {
    let unordered = edits_of(row("324 a member that is a number"));
    for (family, read) in [
        (
            "324 the policy family absent",
            "reads member 'family' of the policy, which is no object or holds no such member",
        ),
        (
            "324 the policy family a number",
            "iterates the policy's family, which is no text, array or object",
        ),
    ] {
        let family = edits_of(row(family));
        for (edits, read) in [
            (
                [unordered, family].concat(),
                "sorts the quantitative map's members, whose members do not order",
            ),
            (family.to_vec(), read),
        ] {
            let (record, ctx) = edited(&edits);
            let fault = check(&record, &ctx).expect_err(read);
            let sentence = format!("the acceptance check {read}");
            assert_eq!(
                (fault.kind(), fault.sentence().to_str()),
                (Kind::Fault, Some(sentence.as_str())),
                "{edits:?}"
            );
        }
    }
}

#[test]
fn unread_finds_a_field_in_text_cells_as_a_substring_and_in_array_cells_as_a_member() {
    let (_, mut ctx) = edited(&[]);
    ctx.rows = &[];
    let lines = |cells: &str| {
        let fields = r#""fields": {"ab": 1, "xab": 1, "q": 1}, "stages": {}"#;
        let frame = format!(r#"{{"comparison": {{"cells": {cells}}}, {fields}}}"#);
        let mut unrun = Vec::new();
        unread(&json::parse(&frame).expect("JSON"), &ctx, &mut unrun).expect("the cells are read");
        let lines: Vec<String> = unrun.iter().map(Text::to_string).collect();
        lines.join("; ")
    };
    let none = "is no comparison row, so no hardware citation measures it";
    let row = |name: &str| format!("comparison row {name} is read under no column");
    let text = format!("q {none}; {}; {}; {}", row("x"), row("a"), row("b"));
    assert_eq!(lines(r#""xab""#), text);
    let array = format!("ab {none}; q {none}; {}", row("xab"));
    assert_eq!(lines(r#"["xab"]"#), array);
}

fn set(path: &[&str], value: Value) -> Value {
    let path = path.iter().map(|step| Value::String(Text::from(*step)));
    Value::Array(vec![
        Value::String(Text::from("set")),
        Value::Array(path.collect()),
        value,
    ])
}

fn pin_refusal(edits: &[Value]) -> (String, Context) {
    let (record, ctx) = edited(edits);
    let refusal = check(&record, &ctx).expect_err("the pins are refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    (refusal.sentence().to_string(), ctx)
}

#[test]
fn a_moved_sizing_pin_is_refused_with_its_member_and_the_digest_to_write() {
    let zeros = Value::String(Text::from("0".repeat(64)));
    let (sentence, ctx) = pin_refusal(&[set(&["record", "records", "sizing"], zeros)]);
    assert_eq!(
        sentence,
        format!("{PINS}: records.sizing takes \"{}\"", ctx.sizing_sha256)
    );
}

#[test]
fn each_moved_pin_is_named_in_the_order_of_the_record_kinds_then_the_worksheet() {
    let zeros = Value::String(Text::from("0".repeat(64)));
    let (sentence, ctx) = pin_refusal(&[
        set(&["record", "records", "sizing"], zeros),
        set(
            &["record", "records", "policy", "version"],
            Value::Integer(crate::json::Integer::from(1_u64)),
        ),
    ]);
    let policy = mf::pin(&ctx.records, RecordKind::Policy).expect("the policy pins");
    assert_eq!(
        sentence,
        format!(
            "{PINS}: records.policy takes {}, records.sizing takes \"{}\"",
            json::line(&policy),
            ctx.sizing_sha256
        )
    );
}

#[test]
fn records_that_are_no_object_name_every_pin() {
    let (sentence, _) = pin_refusal(&[set(&["record", "records"], Value::Null)]);
    for name in ["frame", "statistics", "policy", "sizing"] {
        assert!(
            sentence.contains(&format!("records.{name} takes ")),
            "{sentence}"
        );
    }
}

#[test]
fn a_member_beside_the_four_pins_is_refused_with_the_rule_s_sentence_alone() {
    let extra = Value::String(Text::from("kept"));
    let (sentence, _) = pin_refusal(&[set(&["record", "records", "other"], extra)]);
    assert_eq!(sentence, PINS);
}
