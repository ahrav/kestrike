use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::check_classes;
use crate::readiness::record_support::{CONTEXT, admitted_rows, edited, packages, runbook_ids};

const ROWS: &str = include_str!("items_recorded.json");

static ROWS_FILE: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn rows() -> &'static [Value] {
    items(ROWS_FILE.get("rows").expect("the rows file holds its rows"))
}

fn row(named: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| name(row) == named)
        .unwrap_or_else(|| panic!("the rows hold {named}"))
}

fn member<'a>(row: &'a Value, key: &str) -> Option<&'a Value> {
    members(row).get(key)
}

fn function(row: &Value) -> String {
    string(member(row, "function").expect("a row names its function")).to_string()
}

fn expected(row: &Value) -> &Object {
    members(member(row, "expected").expect("a row records its result"))
}

fn edit(value: &mut Value, row: &Value, key: &str) {
    if let Some(steps) = member(row, key) {
        apply(value, steps);
    }
}

fn object_of(value: Value, what: &str) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("the {what} are an object, not {other:?}"),
    }
}

/// `inputs` returns the edited record, the context and the runbook ids. Each list under `acceptance`,
/// `fis`, `gamedays`, `catalog` and `packages` edits that member of the context, and the ids come from
/// `runbook_ids` of the row when present and from the recorded context otherwise.
fn inputs(row: &Value) -> (Object, Context, BTreeSet<Text>) {
    let (record, mut ctx) = edited(row, top());
    edit(&mut ctx.acceptance, row, "acceptance");
    edit(&mut ctx.fis, row, "fis");
    let mut gamedays = ctx.gamedays.take().unwrap_or(Value::Null);
    edit(&mut gamedays, row, "gamedays");
    ctx.gamedays = (!matches!(gamedays, Value::Null)).then_some(gamedays);
    let mut catalog = Value::Object(ctx.catalog);
    edit(&mut catalog, row, "catalog");
    ctx.catalog = object_of(catalog, "catalog records");
    let mut listed = Value::Object(packages());
    edit(&mut listed, row, "packages");
    ctx.packages = match listed {
        Value::Null => None,
        listed => Some(object_of(listed, "packages")),
    };
    let ids = match member(row, "runbook_ids") {
        Some(ids) => items(ids).iter().map(string).cloned().collect(),
        None => runbook_ids(),
    };
    (record, ctx, ids)
}

fn called(row: &Value) -> Result<Value, Refusal> {
    let (record, ctx, ids) = inputs(row);
    match function(row).as_str() {
        "check_items" => check_items(&record, &ctx, &ids).map(|(report, reasons)| {
            Value::Array(vec![Value::Object(report), Value::Object(reasons)])
        }),
        "check_launch" => check_launch(&record).map(Value::Object),
        "check_classes" => check_classes(&record, &ctx).map(Value::Object),
        alone @ ("check_item" | "item_source") => {
            let [Value::Integer(at)] =
                items(member(row, "arguments").expect("a row names its item"))
            else {
                panic!("{} names one item by its index", name(row));
            };
            let at: usize = at.to_string().parse().expect("an index");
            let item = members(&items(record.get("items").expect("the record holds items"))[at]);
            let checked = if alone == "check_item" {
                check_item(item, &record, &ctx, &ids)
            } else {
                item_source(item, &record, &ctx, &ids)
            };
            checked.map(|()| Value::Null)
        }
        other => panic!("{} calls no function {other}", name(row)),
    }
}

fn at<'a>(mut value: &'a Value, path: &[Value]) -> &'a Value {
    for key in path {
        value = match (value, key) {
            (Value::Array(members), Value::Integer(at)) => {
                &members[at.to_string().parse::<usize>().expect("an index")]
            }
            (Value::Object(members), Value::String(key)) => members
                .get_text(key)
                .unwrap_or_else(|| panic!("the result holds {key:?}")),
            (value, key) => panic!("{key:?} names no member of {value:?}"),
        };
    }
    value
}

fn contains(container: &Value, wanted: &Value) -> bool {
    match (container, wanted) {
        (Value::Array(members), wanted) => members.contains(wanted),
        (Value::Object(members), Value::String(key)) => members.get_text(key).is_some(),
        (container, wanted) => panic!("{container:?} holds no {wanted:?}"),
    }
}

fn assert_outcome(row: &Value, found: &Result<Value, Refusal>) {
    let name = name(row);
    let expected = expected(row);
    match (
        expected.get("value"),
        expected.get("refusal"),
        expected.get("fault"),
        found,
    ) {
        (Some(value), None, None, Ok(found)) => assert_eq!(found, value, "{name}"),
        (None, Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), &unescaped(row, sentence), "{name}");
        }
        (None, None, Some(Value::String(_)), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (_, _, _, found) => panic!("{name}: {found:?} against the recorded {expected:?}"),
    }
}

fn unescaped(row: &Value, sentence: &Text) -> Text {
    match member(row, "escaped").map(items) {
        None => sentence.clone(),
        Some([escape, code]) => sentence.replace(string(escape), string(code)),
        Some(other) => panic!("{}: an escape is a pair, not {other:?}", name(row)),
    }
}

fn checked(row: &Value) -> Result<Value, Refusal> {
    let found = called(row);
    assert_outcome(row, &found);
    let name = name(row);
    if let Some(asserted) = member(row, "asserted") {
        let refusal = found
            .as_ref()
            .expect_err("a row with an asserted sentence refuses");
        assert!(
            refusal
                .sentence()
                .contains(&unescaped(row, string(asserted))),
            "{name}"
        );
    }
    for (key, wanted) in [
        ("part", None),
        ("holds", Some(true)),
        ("lacks", Some(false)),
    ] {
        for entry in member(row, key).map(items).unwrap_or_default() {
            let [path, value] = items(entry) else {
                panic!("{name}: a {key} entry is a path and a value");
            };
            let result = at(
                found
                    .as_ref()
                    .expect("a row with a part of the result passes"),
                items(path),
            );
            match wanted {
                None => assert_eq!(result, value, "{name}"),
                Some(held) => {
                    for one in items(value) {
                        assert_eq!(contains(result, one), held, "{name}: {one:?}");
                    }
                }
            }
        }
    }
    found
}

fn case(case: &str, count: usize) {
    let rows: Vec<&Value> = rows()
        .iter()
        .filter(|row| matches!(member(row, "case"), Some(Value::String(named)) if *named == case))
        .collect();
    assert_eq!(rows.len(), count, "{case}");
    for row in rows {
        let _outcome = checked(row);
    }
}

fn line(row: &Value) -> Option<u64> {
    member(row, "line").map(|line| match line {
        Value::Integer(line) => line.to_string().parse().expect("a line number"),
        other => panic!("a line is an integer, not {other:?}"),
    })
}

/// The row and its passing control share `function` and `arguments`, so the row's outcome comes from
/// the edits it holds beyond its control's.
fn beside_its_control(edited: &Value) -> Refusal {
    let found = checked(edited).expect_err("a row beside a control refuses");
    let control =
        row(&string(member(edited, "control").expect("the row names its control")).to_string());
    assert_eq!(function(control), function(edited), "{}", name(edited));
    assert_eq!(
        member(control, "arguments"),
        member(edited, "arguments"),
        "{}",
        name(edited)
    );
    let passed = checked(control);
    assert!(
        passed.is_ok(),
        "{}: the control {} refuses",
        name(edited),
        name(control)
    );
    found
}

#[test]
fn the_rows_hold_the_recorded_rows_and_each_row_holds_its_recorded_result() {
    assert_eq!(rows().len(), 390);
    for row in rows() {
        let _outcome = checked(row);
    }
}

#[test]
fn each_rule_site_fires_beside_a_control_that_passes() {
    let mut lines = BTreeSet::new();
    for row in rows().iter().filter(|row| line(row).is_some()) {
        let refusal = beside_its_control(row);
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(row));
        assert!(lines.insert(line(row)), "{} repeats its line", name(row));
    }
    assert_eq!(lines.len(), 43);
}

#[test]
fn each_fault_fires_beside_a_control_that_passes() {
    let faults: Vec<&Value> = rows()
        .iter()
        .filter(|row| expected(row).get("fault").is_some())
        .collect();
    assert_eq!(faults.len(), 26);
    for row in faults {
        assert_eq!(beside_its_control(row).kind(), Kind::Fault, "{}", name(row));
    }
}

#[test]
fn of_two_broken_rules_the_earlier_refuses() {
    let ordered: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "order").is_some())
        .collect();
    assert_eq!(ordered.len(), 34);
    for both in ordered {
        let refusal = checked(both).expect_err("a row of two broken rules refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(both));
        let later =
            row(&string(member(both, "later").expect("the row names its twin")).to_string());
        let alone = checked(later).expect_err("the later rule alone refuses");
        assert_eq!(alone.kind(), Kind::Refused, "{}", name(later));
        assert_ne!(alone.sentence(), refusal.sentence(), "{}", name(both));
    }
}

#[test]
fn a_null_class_reads_an_empty_class_row() {
    let _passed = checked(row(
        "census-full-safety of a null class names R7, by itself",
    ))
    .expect("an empty class row asks no requirement");
    beside_its_control(row("census-full-safety names R7, by itself"));
    let _passed = checked(row(
        "census-full-safety names R7 under a blank class requirement",
    ))
    .expect("a blank class requirement reads as false");
}

#[test]
fn a_cold_of_one_reads_as_cold_and_a_cold_of_zero_as_warm() {
    beside_its_control(row("host-loss starts cold at 1"));
    beside_its_control(row("actual-volume-loss starts cold at 0"));
    beside_its_control(row("actual-volume-loss starts cold at an empty text"));
}

#[test]
fn two_roles_read_as_one_person_under_letter_case_alone() {
    let _launch = checked(row(LAUNCH_ROW)).expect("the base plan passes");
    let _passed = checked(row("one role under another case alone")).expect("the plan passes");
    let _passed = checked(row("two roles of one letter apart")).expect("the plan passes");
}

#[test]
fn a_null_kind_and_a_null_job_read_as_none() {
    beside_its_control(row("support-model's source of a null kind"));
    beside_its_control(row("route-monotonic cites a record of a null job"));
}

const LAUNCH_ROW: &str = "the base record's launch plan";

#[test]
fn a_container_of_another_json_type_is_refused_by_its_own_rule() {
    case(
        "a_container_of_another_json_type_is_refused_by_its_own_rule",
        7,
    );
}

#[test]
fn a_rule_names_what_it_refuses_before_a_later_rule_can() {
    case("a_rule_names_what_it_refuses_before_a_later_rule_can", 2);
}

#[test]
fn an_item_with_no_criterion_is_refused() {
    case("an_item_with_no_criterion_is_refused", 3);
}

#[test]
fn a_null_max_age_prints_policy_undefined_under_evidence_age() {
    case(
        "a_null_max_age_prints_policy_undefined_under_evidence_age",
        3,
    );
}

#[test]
fn every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open() {
    case(
        "every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open",
        5,
    );
}

#[test]
fn a_not_applicable_item_is_reported_and_stays_open_until_approved() {
    case(
        "a_not_applicable_item_is_reported_and_stays_open_until_approved",
        4,
    );
}

#[test]
fn an_item_source_names_evidence_of_the_item_kind() {
    case("an_item_source_names_evidence_of_the_item_kind", 19);
}

#[test]
fn a_record_source_reads_its_job_kind() {
    case("a_record_source_reads_its_job_kind", 3);
}

#[test]
fn each_lane_job_reads_as_model_or_simulation_evidence() {
    case("each_lane_job_reads_as_model_or_simulation_evidence", 26);
}

#[test]
fn a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind() {
    case(
        "a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind",
        8,
    );
}

#[test]
fn the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms() {
    case(
        "the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms",
        9,
    );
}

#[test]
fn the_halt_and_alarm_floors_hold_an_item_of_each_named_kind() {
    case(
        "the_halt_and_alarm_floors_hold_an_item_of_each_named_kind",
        5,
    );
}

#[test]
fn two_kinds_share_one_class_floor() {
    case("two_kinds_share_one_class_floor", 1);
}

#[test]
fn a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own() {
    case(
        "a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own",
        4,
    );
}

#[test]
fn a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone() {
    case(
        "a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone",
        2,
    );
}

#[test]
fn each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item() {
    case(
        "each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item",
        1,
    );
}

#[test]
fn an_applicable_item_holds_no_kind_its_class_excludes() {
    case("an_applicable_item_holds_no_kind_its_class_excludes", 3);
}

#[test]
fn every_domain_holds_an_item_and_the_item_shape_is_fixed() {
    case("every_domain_holds_an_item_and_the_item_shape_is_fixed", 16);
}

#[test]
fn an_item_carries_every_invalidator_label_and_an_age_of_one_day() {
    case(
        "an_item_carries_every_invalidator_label_and_an_age_of_one_day",
        1,
    );
}

#[test]
fn the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner() {
    case(
        "the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner",
        1,
    );
}

#[test]
fn only_a_retention_floor_item_may_read_not_applicable() {
    case("only_a_retention_floor_item_may_read_not_applicable", 5);
}

#[test]
fn an_item_names_its_class_requirement_and_typed_fields() {
    case("an_item_names_its_class_requirement_and_typed_fields", 6);
}

#[test]
fn the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization() {
    case(
        "the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization",
        8,
    );
}

#[test]
fn a_runbook_item_of_another_kind_and_a_junk_entry_are_refused() {
    case(
        "a_runbook_item_of_another_kind_and_a_junk_entry_are_refused",
        1,
    );
}

#[test]
fn a_runbook_item_cites_an_index_entry() {
    case("a_runbook_item_cites_an_index_entry", 1);
}

#[test]
fn a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record() {
    case(
        "a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record",
        1,
    );
}

#[test]
fn a_package_grades_exactly_the_items_citing_it() {
    case("a_package_grades_exactly_the_items_citing_it", 1);
}

#[test]
fn a_malformed_item_is_refused_before_a_package_reads_it() {
    case("a_malformed_item_is_refused_before_a_package_reads_it", 2);
}

#[test]
fn a_tabletop_result_never_grades_a_staging_or_floor_item() {
    case("a_tabletop_result_never_grades_a_staging_or_floor_item", 2);
}

#[test]
fn a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin() {
    case(
        "a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin",
        2,
    );
}

#[test]
fn each_item_member_of_each_json_type_reads_as_the_script_reads_it() {
    let swept: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "swept").is_some())
        .collect();
    assert_eq!(swept.len(), ITEM_KEYS.len() * 8);
    for row in swept {
        let _outcome = checked(row);
    }
}

#[test]
fn the_class_rows_domains_floors_and_items_are_walked_in_the_scripts_order() {
    for named in [
        "census-full and attach-slots-exhausted without safety items",
        "host-loss and same-host-restart retention items waived",
        "host-loss-multi-shard without safety and retention items",
        "no security and no performance item",
        "the wave-halt and safety-alarms floors empty",
        "both safety-alarms items moved to the halt floor beside operator-training",
        "the floors in another order",
        "the roles in another order",
        "power-loss excludes every kind and the kind canary",
        "support-model cites a blank source",
        "census-full-safety and host-loss-safety off the floors",
        "host-loss-safety and host-loss-retention off the floors",
    ] {
        let refusal = checked(row(named)).expect_err("each row refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{named}");
    }
    beside_its_control(row(
        "an isolated-live-owner safety item citing the acceptance record, by itself",
    ));
    let _kept = checked(row("host-loss keeps a rehearsal safety item alone"))
        .expect("a delegated class keeps a safety item of a kind outside the acceptance record");
}

#[test]
fn a_text_with_an_unassigned_code_point_is_written_as_it_stands() {
    let escaped: Vec<&Value> = rows()
        .iter()
        .filter(|row| member(row, "escaped").is_some())
        .collect();
    assert_eq!(escaped.len(), 7);
    for row in escaped {
        let refusal = checked(row).expect_err("each row refuses");
        assert!(
            refusal.sentence().contains(&Text::from("\u{378}")),
            "{}",
            name(row)
        );
    }
}

#[test]
fn membership_in_a_text_and_equality_across_types_read_as_the_script_reads_them() {
    for named in [
        "census-full excludes a text naming staging and simulation",
        "host-loss simulation evidence a text naming safety and containment",
        "host-loss of the acceptance record without simulation evidence",
        "census-full-staging of the kind true citing a package of zero, by itself",
        "the first item with an extra member",
    ] {
        assert_eq!(
            beside_its_control(row(named)).kind(),
            Kind::Refused,
            "{named}"
        );
    }
    let _kept = checked(row(
        "host-loss-multi-shard excludes the text simulation and keeps staging safety alone",
    ))
    .expect("a text of exclusions that holds simulation stands for a simulation exclusion");
}
