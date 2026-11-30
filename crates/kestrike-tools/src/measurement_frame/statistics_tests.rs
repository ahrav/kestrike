use super::*;
use crate::measurement_frame::edits_support::{
    all_rows, apply, assert_outcome, built, line_of, name, rows_at, string,
};
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};

const LINES: [u64; 13] = [
    1061, 1063, 1065, 1069, 1072, 1076, 1079, 1084, 1088, 1090, 1091, 1093, 1097,
];

fn committed_statistics() -> &'static Value {
    committed().0.get(RecordKind::Statistics).document()
}

fn edited(row: &Value) -> Value {
    built(row).0.get(RecordKind::Statistics).document().clone()
}

fn own_items(document: &Value) -> Vec<Text> {
    let record = members(document);
    let member = |key: &str| record.get(key).unwrap_or_else(|| panic!("{key}"));
    let mut found = Vec::new();
    for key in ["familywise_alpha", "power"] {
        let choice = members(member(key));
        if string(choice.get("status").expect("a status")) == &Text::from("provisional") {
            let value = str_of(choice.get("value").expect("a value"));
            found.push(text!(
                key,
                " ",
                value,
                " is provisional, so every result is discovery, not powered confirmation"
            ));
        }
    }
    let inputs = [
        (
            "horizon block count",
            members(member("horizon")).get("blocks"),
        ),
        (
            "sample size from the power target",
            members(member("sample_size")).get("value"),
        ),
        ("plateau bands", record.get("plateau_bands")),
        ("calibration drift band", record.get("drift_band")),
        ("comparison strata", record.get("comparison_strata")),
    ];
    for (label, value) in inputs {
        if matches!(value, Some(Value::Null)) {
            found.push(text!("the statistics version declares no ", label));
        }
    }
    found.push(Text::from(
        "the statistics version declares no budget bound",
    ));
    found
}

fn texts_of(value: &Value) -> Vec<Text> {
    items(value)
        .iter()
        .map(|item| string(item).clone())
        .collect()
}

fn run(line: u64) {
    let committed_items = check_statistics(committed_statistics());
    assert_eq!(
        committed_items.as_ref().ok(),
        Some(&own_items(committed_statistics())),
        "the committed statistics pass beside the edits"
    );
    for row in rows_at("statistics", Some(line)) {
        let document = edited(row);
        let found = check_statistics(&document);
        assert_outcome(row, &found, |sentence| {
            let marker = Text::from("<fixed>");
            if !sentence.contains(&marker) {
                return sentence.clone();
            }
            sentence
                .replace(
                    &marker,
                    &Text::from(fixed(RecordKind::Statistics, &document).expect("a fixed digest")),
                )
                .replace(
                    &Text::from("<FIXED>"),
                    &Text::from(pinned().expect("the statistics digest")),
                )
        });
    }
}

#[test]
fn the_committed_statistics_give_the_items_of_their_own_nulls_and_statuses() {
    assert_eq!(
        check_statistics(committed_statistics()).expect("the committed statistics pass"),
        own_items(committed_statistics())
    );
}

#[test]
fn filling_one_input_or_accepting_one_value_removes_exactly_its_item() {
    let rows: Vec<_> = rows_at("statistics", None)
        .into_iter()
        .filter(|row| members(row).get("removes").is_some())
        .collect();
    assert!(rows.len() >= 13);
    for row in rows {
        let mut opened = committed_statistics().clone();
        apply(&mut opened, members(row).get("opens").expect("opens"));
        let base = check_statistics(&opened).expect("the opened statistics pass");
        let removes = texts_of(members(row).get("removes").expect("removes"));
        for item in &removes {
            assert!(base.contains(item), "{}: {item} stands open", name(row));
        }
        let expected: Vec<Text> = base
            .iter()
            .filter(|item| !removes.contains(item))
            .cloned()
            .collect();
        let found = check_statistics(&edited(row));
        assert_eq!(found.ok(), Some(expected), "{}", name(row));
    }
}

#[test]
fn statistics_that_set_every_status_and_input_give_the_recorded_items() {
    let rows: Vec<_> = rows_at("statistics", None)
        .into_iter()
        .filter(|row| members(row).get("items").is_some())
        .collect();
    assert!(rows.len() >= 4);
    for row in rows {
        let expected = texts_of(members(row).get("items").expect("items"));
        let found = check_statistics(&edited(row));
        assert_eq!(found.ok(), Some(expected), "{}", name(row));
    }
}

#[test]
fn the_keys_the_record_name_or_a_version_from_one_refuse_alone() {
    run(1061);
}

#[test]
fn a_prose_key_that_is_no_text_refuses_alone() {
    run(1063);
}

#[test]
fn a_rule_off_its_text_refuses_alone() {
    run(1065);
}

#[test]
fn a_choice_that_is_no_fraction_with_a_provisional_or_accepted_status_refuses_alone() {
    run(1069);
}

#[test]
fn a_provisional_value_off_its_constant_refuses_alone() {
    run(1072);
}

#[test]
fn an_alpha_whose_per_tail_level_underflows_refuses_alone() {
    run(1076);
}

#[test]
fn a_horizon_off_its_fixed_form_or_block_count_refuses_alone() {
    run(1079);
}

#[test]
fn a_sample_size_that_is_no_positive_count_refuses_alone() {
    run(1084);
}

#[test]
fn plateau_bands_that_are_no_resource_to_band_table_refuse_alone() {
    run(1088);
}

#[test]
fn a_drift_band_that_is_not_positive_refuses_alone() {
    run(1090);
}

#[test]
fn a_budget_bound_refuses_alone() {
    run(1091);
}

#[test]
fn comparison_strata_that_are_no_class_and_posture_names_refuse_alone() {
    run(1093);
}

#[test]
fn fixed_content_off_its_digest_refuses_alone() {
    run(1097);
}

#[test]
fn every_recorded_row_names_a_line_of_the_check() {
    for row in all_rows("statistics") {
        let line = line_of(row);
        assert!(line.is_none_or(|line| LINES.contains(&line)), "{line:?}");
        let row = members(row);
        assert!(
            line.is_some() || row.get("removes").is_some() || row.get("items").is_some(),
            "a passing row holds its removed items or its items"
        );
    }
}
