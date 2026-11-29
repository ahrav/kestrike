use super::*;
use crate::hit_gate::Kind;
use crate::measurement_frame::edits_support::{
    all_rows, assert_outcome, built, line_of, prior, rows_at, string,
};
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};

const LINES: [u64; 4] = [1209, 1212, 1215, 1220];

fn kind_named(name: &Text) -> RecordKind {
    RecordKind::ALL
        .into_iter()
        .find(|kind| *name == kind.name())
        .unwrap_or_else(|| panic!("a kind, not {name}"))
}

fn run(line: Option<u64>) -> usize {
    let rows: Vec<_> = rows_at("log", line)
        .into_iter()
        .filter(|row| members(row).get("raises").is_none())
        .collect();
    for row in &rows {
        let (records, log) = built(row);
        let prior = prior(row);
        let found = check_log(&records, &log, prior.as_ref());
        assert_outcome(row, &found, |sentence| {
            let Some(kind) = members(row).get("record") else {
                return sentence.clone();
            };
            let record = records.get(kind_named(string(kind)));
            let version = match record.document() {
                Value::Object(document) => document.get("version").map(str_of),
                _ => None,
            };
            sentence
                .replace(&Text::from("<sha256>"), &Text::from(record.sha256()))
                .replace(
                    &Text::from("<version>"),
                    &version.unwrap_or_else(|| Text::from("None")),
                )
        });
    }
    rows.len()
}

fn committed_pass() {
    let (records, log) = committed();
    check_log(records, log, None).expect("the committed records and log pass");
    check_log(records, log, Some(log)).expect("the committed log passes against itself");
}

#[test]
fn the_recorded_passing_rows_pass() {
    committed_pass();
    assert!(run(None) >= 9);
}

#[test]
fn keys_other_than_the_three_kinds_refuse_alone() {
    committed_pass();
    run(Some(1209));
}

#[test]
fn entries_other_than_versions_one_to_n_with_digests_refuse_alone() {
    committed_pass();
    run(Some(1212));
}

#[test]
fn a_record_off_its_last_entry_refuses_alone() {
    committed_pass();
    run(Some(1215));
}

#[test]
fn entries_that_rewrite_or_drop_an_earlier_entry_refuse_alone() {
    committed_pass();
    run(Some(1220));
}

#[test]
fn an_earlier_log_of_another_shape_is_a_fault_once_its_kind_is_reached() {
    let faults: Vec<_> = rows_at("log", Some(1220))
        .into_iter()
        .filter(|row| members(row).get("raises").is_some())
        .collect();
    assert!(faults.len() >= 10);
    for row in faults {
        let (records, log) = built(row);
        let found = check_log(&records, &log, prior(row).as_ref());
        let refusal = found.expect_err("an earlier log of another shape faults");
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
        let raised = string(members(row).get("raises").expect("an exception class"));
        let held = members(members(row).get("prior").expect("an earlier log"));
        let expected = if *raised == "KeyError" {
            let key = string(members(row).get("key").expect("the missing key"));
            text!("the earlier revision log lists no ", key)
        } else if held.get("value").is_some() {
            assert_eq!(raised, &Text::from("TypeError"));
            Text::from("the earlier revision log is no object")
        } else {
            assert_eq!(raised, &Text::from("TypeError"));
            let edit = items(&items(held.get("log").expect("the earlier log's edits"))[0]);
            let kind = string(&items(&edit[1])[0]);
            text!(
                "the earlier revision log's ",
                kind,
                " entries have no length"
            )
        };
        assert_eq!(refusal.sentence(), &expected, "{refusal}");
    }
}

#[test]
fn every_recorded_row_names_a_line_of_the_check() {
    for row in all_rows("log") {
        let line = line_of(row);
        assert!(line.is_none_or(|line| LINES.contains(&line)), "{line:?}");
    }
}
