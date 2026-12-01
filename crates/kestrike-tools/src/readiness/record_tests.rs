use super::*;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::top;
use crate::json::Integer;
use crate::measurement_frame::test_support::{items, members};
use crate::readiness::record_support::{
    CONTEXT, ROWS, admitted_rows, alarms, context, edited, edited_documents, packages, record,
    recorded, rows, runbook_ids, vocabulary,
};

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn row_text<'a>(row: &'a Object, key: &str) -> &'a Text {
    match row.get(key) {
        Some(Value::String(text)) => text,
        other => panic!("the row's {key} is a text, not {other:?}"),
    }
}

fn name(row: &Value) -> String {
    row_text(members(row), "name").to_string()
}

fn of(function: &str) -> Vec<&'static Value> {
    let found: Vec<_> = rows()
        .iter()
        .filter(|row| *row_text(members(row), "function") == function)
        .collect();
    assert!(!found.is_empty(), "the rows hold {function}");
    found
}

fn of_case(case: &str) -> Vec<&'static Value> {
    rows()
        .iter()
        .filter(
            |row| matches!(members(row).get("case"), Some(Value::String(named)) if *named == case),
        )
        .collect()
}

fn expected(row: &Value) -> &Object {
    members(
        members(row)
            .get("expected")
            .expect("a row records its result"),
    )
}

fn arguments(row: &Value) -> &[Value] {
    items(
        members(row)
            .get("arguments")
            .expect("a row holds its arguments"),
    )
}

/// A recorded `refusal` is a refusal of the same sentence, a recorded `fault` a fault, and a recorded
/// `value` of null a pass.
fn assert_outcome(row: &Value, found: &Result<(), Refusal>) {
    let name = name(row);
    let expected = expected(row);
    match (expected.get("refusal"), expected.get("fault"), found) {
        (Some(Value::String(sentence)), None, Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), sentence, "{name}");
        }
        (None, Some(_), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}")
        }
        (None, None, Ok(())) => {
            assert_eq!(
                expected.get("value"),
                Some(&Value::Null),
                "{name} records a pass"
            );
        }
        (_, _, found) => panic!("{name}: {found:?} against the recorded {expected:?}"),
    }
}

fn checked(row: &Value) -> Result<(), Refusal> {
    let (record, ctx) = edited(row, top());
    check_pins(&record, &ctx)
}

#[test]
fn a_pin_other_than_the_committed_bytes_is_refused() {
    let rows = of_case("a_pin_other_than_the_committed_bytes_is_refused");
    assert_eq!(rows.len(), 8);
    for row in rows {
        let found = checked(row);
        assert!(found.is_err(), "{} is refused", name(row));
        assert_outcome(row, &found);
    }
}

#[test]
fn a_null_pin_is_an_open_item_and_never_a_match() {
    let rows = of_case("a_null_pin_is_an_open_item_and_never_a_match");
    assert_eq!(rows.len(), 2);
    for row in rows {
        let found = checked(row);
        assert!(found.is_err(), "{} is refused", name(row));
        assert_outcome(row, &found);
    }
}

#[test]
fn each_check_pins_row_gives_the_recorded_outcome() {
    let rows = of("check_pins");
    assert_eq!(rows.len(), 46);
    for row in rows {
        assert_outcome(row, &checked(row));
    }
}

fn digests(row: &Value) -> Vec<Result<(&'static str, Option<String>), Refusal>> {
    let (record, ctx) = edited(row, top());
    let pins = record
        .get("pins")
        .expect("a pin_digests row keeps the pins");
    pin_digests(pins, &ctx.files, &PINS).collect()
}

#[test]
fn each_pin_digests_row_yields_the_recorded_digests_and_stops_where_recorded() {
    for row in of("pin_digests") {
        let name = name(row);
        let expected = expected(row);
        let found = digests(row);
        let (pairs, end) = match found.split_last() {
            Some((Err(refusal), pairs)) => (pairs, Some(refusal)),
            _ => (found.as_slice(), None),
        };
        let pairs: Vec<Value> = pairs
            .iter()
            .map(|pair| {
                let (key, digest) = pair.as_ref().expect("only the last item refuses");
                Value::Array(vec![text(key), digest.as_deref().map_or(Value::Null, text)])
            })
            .collect();
        assert_eq!(Some(&Value::Array(pairs)), expected.get("value"), "{name}");
        match (end, expected.get("refusal"), expected.get("fault")) {
            (None, None, None) => {}
            (Some(refusal), Some(Value::String(sentence)), None) => {
                assert_eq!(refusal.kind(), Kind::Refused, "{name}");
                assert_eq!(refusal.sentence(), sentence, "{name}");
            }
            (Some(refusal), None, Some(_)) => assert_eq!(refusal.kind(), Kind::Fault, "{name}"),
            (end, ..) => panic!("{name}: ended with {end:?} against {expected:?}"),
        }
    }
}

fn differences(left: &Value, right: &Value) -> usize {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let mut count = 0;
            for (key, member) in left.iter() {
                count += right
                    .get_text(key)
                    .map_or(1, |other| differences(member, other));
            }
            count
                + right
                    .iter()
                    .filter(|(key, _)| left.get_text(key).is_none())
                    .count()
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .map(|(left, right)| differences(left, right))
            .sum(),
        (left, right) => usize::from(json::dump(left) != json::dump(right)),
    }
}

#[test]
fn each_refusal_row_differs_from_its_passing_control_in_one_member() {
    let mut controlled = 0;
    for row in of("check_pins") {
        let Some(Value::String(control)) = members(row).get("control") else {
            continue;
        };
        let control = rows()
            .iter()
            .find(|other| name(other) == control.to_string())
            .unwrap_or_else(|| panic!("{} names a row as its control", name(row)));
        assert!(checked(row).is_err(), "{} is refused", name(row));
        assert_eq!(checked(control), Ok(()), "{} passes", name(control));
        let [record, files] = edited_documents(row);
        let [control_record, control_files] = edited_documents(control);
        assert_eq!(
            differences(&record, &control_record) + differences(&files, &control_files),
            1,
            "{} differs from {} in one member",
            name(row),
            name(control)
        );
        controlled += 1;
    }
    assert_eq!(controlled, 29);
}

#[test]
fn a_refusal_of_an_earlier_key_comes_before_a_later_one() {
    let two: Vec<_> = of("check_pins")
        .into_iter()
        .filter(|row| name(row).starts_with("two refusable pins"))
        .collect();
    assert_eq!(two.len(), 5);
    for row in two {
        assert_outcome(row, &checked(row));
    }
}

type Named<T> = (&'static str, fn(&T) -> bool);

fn answer(row: &Value) -> bool {
    match expected(row).get("value") {
        Some(Value::Bool(answer)) => *answer,
        other => panic!("{} records a boolean, not {other:?}", name(row)),
    }
}

fn the_text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

#[test]
fn each_predicate_row_gives_the_recorded_answer() {
    let predicates: [Named<Value>; 5] = [
        ("filled", filled),
        ("distinct_texts", distinct_texts),
        ("applicable", applicable),
        ("runbook_slug", runbook_slug),
        ("dated", dated),
    ];
    for (function, predicate) in predicates {
        let rows = of(function);
        assert!(
            rows.iter().any(|row| answer(row)),
            "{function} holds somewhere"
        );
        assert!(
            rows.iter().any(|row| !answer(row)),
            "{function} fails somewhere"
        );
        for row in rows {
            assert_eq!(predicate(&arguments(row)[0]), answer(row), "{}", name(row));
        }
    }
}

#[test]
fn each_pattern_row_tells_the_recorded_whole_match() {
    let patterns: [Named<Text>; 3] = [
        ("REQUIREMENT", is_requirement),
        ("NAME", is_name),
        ("SLUG", is_slug),
    ];
    for (pattern, whole) in patterns {
        let rows = of(pattern);
        assert!(
            rows.iter().any(|row| answer(row)),
            "{pattern} matches somewhere"
        );
        assert!(
            rows.iter().any(|row| !answer(row)),
            "{pattern} fails somewhere"
        );
        for row in rows {
            assert_eq!(
                whole(the_text(&arguments(row)[0])),
                answer(row),
                "{}",
                name(row)
            );
        }
    }
}

#[test]
fn a_leap_day_is_dated_in_a_leap_year_alone() {
    assert!(dated(&text("2024-02-29")));
    assert!(!dated(&text("2023-02-29")));
}

#[test]
fn casefold_gives_the_recorded_interpreters_text() {
    for row in of("casefold") {
        let folded = expected(row).get("value").expect("a folded text");
        assert_eq!(
            &casefold(the_text(&arguments(row)[0])),
            the_text(folded),
            "{}",
            name(row)
        );
    }
}

#[test]
fn same_person_gives_the_recorded_answer() {
    for row in of("same_person") {
        let [a, b] = arguments(row) else {
            panic!("{} holds two handles", name(row));
        };
        assert_eq!(
            same_person(the_text(a), the_text(b)),
            answer(row),
            "{}",
            name(row)
        );
    }
    let handle = |text: &str| Text::from(text);
    assert!(same_person(&handle("\u{df}"), &handle("SS")));
    assert!(same_person(&handle(" \u{3000}Alice\n"), &handle("alice")));
    assert!(!same_person(&handle("\u{2c2f}"), &handle("\u{2c5f}")));
    assert!(same_person(&handle("\u{2c2f}"), &handle("\u{2c2f}")));
}

#[test]
fn the_folds_table_holds_the_recorded_interpreters_folds() {
    let table = match json::parse(include_str!("folds_recorded.json")) {
        Ok(Value::Object(table)) => table,
        other => panic!("the folds table is an object, not {other:?}"),
    };
    let head = members(table.get("recorded").expect("the table's head"));
    assert_eq!(head.get("python"), Some(&text("3.9.25")));
    assert_eq!(head.get("unicode"), Some(&text("13.0.0")));
    assert!(matches!(head.get("command"), Some(Value::String(_))));
    assert_eq!(items(table.get("folds").expect("the folds")).len(), 1490);
    assert_eq!(FOLDS.len(), 1490);
    assert_eq!(casefold(&Text::from("\u{2c2f}")), Text::from("\u{2c2f}"));
}

#[test]
fn need_and_need_index_give_the_recorded_sentences() {
    for function in ["need", "need_index"] {
        for row in of(function) {
            let arguments = arguments(row);
            let condition = matches!(arguments[0], Value::Bool(true));
            let message = the_text(&arguments[1]).clone();
            let found = match (function, arguments.get(2)) {
                ("need", None) => need(condition, || message, SUBJECT),
                ("need", Some(what)) => need(condition, || message, &the_text(what).to_string()),
                _ => need_index(condition, || message),
            };
            assert_outcome(row, &found);
        }
    }
}

#[test]
fn need_builds_its_message_only_on_a_failure() {
    let mut built = 0;
    let _ = need(
        true,
        || {
            built += 1;
            Text::new()
        },
        SUBJECT,
    );
    assert_eq!(built, 0);
    let _ = need(
        false,
        || {
            built += 1;
            Text::new()
        },
        SUBJECT,
    );
    assert_eq!(built, 1);
}

fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().copied().map(text).collect())
}

fn pairs(values: &[(&str, &str)]) -> Value {
    keyed(values.iter().map(|(key, value)| (*key, text(value))))
}

fn keyed<'a>(members: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn count(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn vocabulary_values() -> Vec<(&'static str, Value)> {
    let optional = |value: Option<&str>| value.map_or(Value::Null, text);
    vec![
        ("KEYS", texts(&KEYS)),
        ("PARENT_KEYS", texts(&PARENT_KEYS)),
        ("KINDS", texts(&KINDS)),
        ("PLAN_KEYS", texts(&PLAN_KEYS)),
        ("GATE_KEYS", texts(&GATE_KEYS)),
        ("GATES", texts(&GATES)),
        (
            "PINS",
            keyed(PINS.iter().map(|(key, path, opens)| {
                (*key, Value::Array(vec![text(path), optional(*opens)]))
            })),
        ),
        ("OWNER_INPUTS", texts(&OWNER_INPUTS)),
        ("PLATFORM", text(PLATFORM)),
        ("HARDWARE", texts(&HARDWARE)),
        ("END", text(END)),
        ("DEFERRED", pairs(&DEFERRED)),
        ("FAILURE_CLASSES", texts(&FAILURE_CLASSES)),
        ("CLASS_KEYS", texts(&CLASS_KEYS)),
        ("DELEGATE", text(DELEGATE)),
        ("GAMEDAY", text(GAMEDAY)),
        ("RECORD_LIMIT", count(RECORD_LIMIT)),
        (
            "DELEGATED_FAILURE_CLASSES",
            pairs(&DELEGATED_FAILURE_CLASSES),
        ),
        ("DOMAINS", texts(&DOMAINS)),
        ("ITEM_KEYS", texts(&ITEM_KEYS)),
        ("FLOORS", texts(&FLOORS)),
        ("ACTIVATION", pairs(&ACTIVATION)),
        (
            "FLOOR_ITEMS",
            keyed(
                FLOOR_ITEMS
                    .iter()
                    .map(|(floor, items)| (*floor, pairs(items))),
            ),
        ),
        ("INVALIDATORS", pairs(&INVALIDATORS)),
        ("JOB_KINDS", pairs(&JOB_KINDS)),
        ("ROLES", texts(&ROLES)),
        ("AUTHORIZATION", texts(&AUTHORIZATION)),
        (
            "INDEX",
            keyed([
                ("index", text(INDEX.index)),
                ("version", count(INDEX.version)),
            ]),
        ),
        ("SECTION_KEYS", texts(&SECTION_KEYS)),
        ("SOURCE_KEYS", texts(&SOURCE_KEYS)),
        ("ACTION_KEYS", texts(&ACTION_KEYS)),
        ("ENTRY_KEYS", texts(&ENTRY_KEYS)),
        ("SHARED", texts(&SHARED)),
        ("STATUSES", texts(&STATUSES)),
        ("RUNGS", texts(&RUNGS)),
        ("REHEARSAL_KEYS", texts(&REHEARSAL_KEYS)),
        ("RESULTS", texts(&RESULTS)),
        (
            "VERIFIED",
            keyed(
                VERIFIED
                    .iter()
                    .map(|(status, limited)| (*status, Value::Bool(*limited))),
            ),
        ),
        ("SEVERITIES", texts(&SEVERITIES)),
        ("GAMEDAY_MODES", pairs(&GAMEDAY_MODES)),
        ("GAMEDAYS", texts(&GAMEDAYS)),
        ("GAMEDAY_KEYS", texts(&GAMEDAY_KEYS)),
        ("BUDGETS", pairs(&BUDGETS)),
        (
            "GAMEDAY_BOUNDS",
            keyed(GAMEDAY_BOUNDS.iter().map(|(id, bounds)| {
                let bounds = bounds
                    .iter()
                    .map(|(budget, item)| texts(&[budget, item]))
                    .collect();
                (*id, Value::Array(bounds))
            })),
        ),
        ("GAMEDAY_ACTIONS", pairs(&GAMEDAY_ACTIONS)),
        ("RUNBOOK_INDEX", text(RUNBOOK_INDEX)),
        (
            "GAMEDAY_PREREQUISITES",
            keyed(
                GAMEDAY_PREREQUISITES
                    .iter()
                    .map(|(id, needed)| (*id, count(*needed))),
            ),
        ),
        (
            "GAMEDAY_SAFETY",
            keyed(GAMEDAY_SAFETY.iter().map(|(id, items)| (*id, texts(items)))),
        ),
        ("MODE_KINDS", pairs(&MODE_KINDS)),
        ("RESTORATIONS", texts(&RESTORATIONS)),
        ("HOST_STOPS", texts(&HOST_STOPS)),
        ("HOST_GUARD", texts(&HOST_GUARD)),
        ("TBD", text(TBD)),
        ("STANDING", pairs(&STANDING)),
        ("STANDING_PINS", pairs(&STANDING_PINS)),
        ("LIVE", texts(&LIVE)),
    ]
}

#[test]
fn each_name_of_the_vocabulary_holds_the_recorded_value() {
    let values = vocabulary_values();
    let recorded = vocabulary();
    assert_eq!(values.len(), 56);
    assert_eq!(recorded.len(), values.len());
    for ((name, value), (recorded_name, recorded_value)) in values.iter().zip(recorded.iter()) {
        assert_eq!(
            recorded_name, name,
            "the vocabulary's names stand in the recorded order"
        );
        assert_eq!(json::dump(value), json::dump(recorded_value), "{name}");
    }
}

#[test]
fn the_recorded_context_holds_each_member_of_its_kind_and_count() {
    let head = recorded();
    assert_eq!(head.get("python"), Some(&text("3.9.25")));
    let Some(Value::String(commit)) = head.get("commit") else {
        panic!("the recorded context names its commit");
    };
    assert_eq!(commit.len(), 40);
    let record = record();
    assert_eq!(record.len(), KEYS.len());
    assert!(KEYS.iter().all(|key| record.get(key).is_some()));
    let ctx = context(top());
    assert_eq!(ctx.root, top());
    let keys: Vec<_> = ctx.files.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, PINS.map(|(key, ..)| key));
    let size = |key: &str| {
        ctx.files
            .iter()
            .find(|(name, _)| *name == key)
            .and_then(|(_, data)| data.as_ref().map(Vec::len))
    };
    assert_eq!(size("runbooks_sha256"), Some(75));
    assert_eq!(size("alarms_sha256"), None);
    for key in [
        "acceptance_sha256",
        "hardware_profiles_sha256",
        "fis_profiles_sha256",
        "gamedays_sha256",
    ] {
        assert!(
            size(key).is_some_and(|size| size > 1000),
            "{key} holds its file"
        );
    }
    assert!(matches!(ctx.acceptance, Value::Object(_)));
    assert!(!ctx.acceptance_cited.sources.is_empty() && !ctx.acceptance_cited.ids.is_empty());
    assert_eq!(ctx.catalog.len(), 6);
    assert!(
        ctx.catalog
            .iter()
            .all(|(_, record)| matches!(record, Value::Object(_)))
    );
    assert!(
        matches!(&ctx.fis, Value::Object(fis) if matches!(fis.get("profiles"), Some(Value::Object(_))))
    );
    let Some(Value::Object(gamedays)) = &ctx.gamedays else {
        panic!("the context holds the game-day catalog");
    };
    let entries = items(gamedays.get("entries").expect("the catalog's entries"));
    assert_eq!(entries.len(), GAMEDAYS.len());
    assert!(
        entries
            .iter()
            .all(|entry| members(entry).get("runbooks") == Some(&Value::Array(Vec::new())))
    );
    assert!(ctx.packages.is_none());
    let packages = packages();
    assert_eq!(packages.len(), GAMEDAYS.len());
    assert!(GAMEDAYS.iter().all(|id| packages.get(id).is_some()));
    assert!(runbook_ids().is_empty());
    assert!(alarms().is_none());
}

#[test]
fn a_rows_file_that_names_another_context_digest_or_commit_is_refused() {
    assert!(admitted_rows(ROWS, CONTEXT).is_ok());
    let rows = match json::parse(ROWS) {
        Ok(Value::Object(rows)) => rows,
        other => panic!("the rows file is an object, not {other:?}"),
    };
    let head = members(rows.get("recorded").expect("the rows file's head"));
    let digest = row_text(head, "context_sha256").to_string();
    let commit = row_text(recorded(), "commit").to_string();
    let swaps = [
        ("\"context_recorded.json\"", "\"another_recorded.json\""),
        (
            digest.as_str(),
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        (commit.as_str(), "0000000000000000000000000000000000000000"),
    ];
    for (from, to) in swaps {
        assert!(ROWS.contains(from), "the rows file holds {from}");
        let other = ROWS.replacen(from, to, 1);
        assert!(admitted_rows(&other, CONTEXT).is_err(), "{to} is refused");
    }
    assert!(admitted_rows(ROWS, &format!("{CONTEXT} ")).is_err());
}

#[test]
fn every_row_names_a_function_a_case_runs() {
    let functions = [
        "check_pins",
        "pin_digests",
        "filled",
        "distinct_texts",
        "applicable",
        "runbook_slug",
        "dated",
        "REQUIREMENT",
        "NAME",
        "SLUG",
        "casefold",
        "same_person",
        "need",
        "need_index",
    ];
    for row in rows() {
        let function = row_text(members(row), "function").to_string();
        assert!(
            functions.contains(&function.as_str()),
            "{} names {function}",
            name(row)
        );
    }
}

#[test]
fn the_rows_file_holds_the_recorded_count_of_each_function() {
    let counts = [
        ("check_pins", 46),
        ("pin_digests", 45),
        ("filled", 18),
        ("distinct_texts", 13),
        ("applicable", 15),
        ("runbook_slug", 17),
        ("dated", 22),
        ("REQUIREMENT", 19),
        ("NAME", 15),
        ("SLUG", 9),
        ("casefold", 14),
        ("same_person", 14),
        ("need", 4),
        ("need_index", 2),
    ];
    for (function, count) in counts {
        assert_eq!(of(function).len(), count, "{function}");
    }
    assert_eq!(
        rows().len(),
        counts.iter().map(|(_, count)| count).sum::<usize>()
    );
}

fn fault(row: &str) -> Text {
    let row = rows()
        .iter()
        .find(|other| name(other) == row)
        .unwrap_or_else(|| panic!("the rows hold {row}"));
    let refusal = checked(row).expect_err("the row is refused");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    refusal.sentence().clone()
}

#[test]
fn each_fault_names_the_member_that_is_missing() {
    let cases = [
        (
            "the record holds no pins",
            "the readiness record holds no member pins",
        ),
        (
            "the files hold no acceptance_sha256",
            "the pinned files hold no member acceptance_sha256",
        ),
        (
            "the files hold no alarms_sha256",
            "the pinned files hold no member alarms_sha256",
        ),
        (
            "two refusable pins: the files hold no acceptance, hardware null",
            "the pinned files hold no member acceptance_sha256",
        ),
    ];
    for (row, sentence) in cases {
        assert_eq!(fault(row), Text::from(sentence), "{row}");
    }
}

#[test]
fn a_pinned_file_held_twice_is_a_fault_and_once_is_read() {
    let ctx = context(top());
    let pins = Value::Object(members(record().get("pins").expect("the pins")).clone());
    assert!(pin_digests(&pins, &ctx.files, &PINS).all(|item| item.is_ok()));
    let mut files = ctx.files.clone();
    files.push(files[0].clone());
    let found: Vec<_> = pin_digests(&pins, &files, &PINS).collect();
    let [Err(refusal)] = found.as_slice() else {
        panic!("the walk stops at the repeated key: {found:?}");
    };
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence(),
        &Text::from("the pinned files hold the member acceptance_sha256 twice")
    );
}

#[test]
fn the_walk_reads_the_table_it_is_given() {
    let empty = Value::Object(Object::new());
    assert_eq!(pin_digests(&empty, &[], &[]).count(), 0);
    let mut one = Object::new();
    one.insert("a", Value::Null);
    let one = Value::Object(one);
    let refused: Vec<_> = pin_digests(&one, &[], &[]).collect();
    let [Err(refusal)] = refused.as_slice() else {
        panic!("an object of a key the table lacks is refused: {refused:?}");
    };
    assert_eq!(
        refusal.sentence(),
        &Text::from("malformed readiness record: pins are not []")
    );
    let table = [("a", "a.json", Some("gate"))];
    let walked: Vec<_> = pin_digests(&one, &[("a", None)], &table).collect();
    assert!(matches!(walked.as_slice(), [Ok(("a", None))]), "{walked:?}");
    let faulted: Vec<_> = pin_digests(&one, &[], &table).collect();
    assert!(
        matches!(faulted.as_slice(), [Err(refusal)] if refusal.kind() == Kind::Fault),
        "{faulted:?}"
    );
    let twice = [("a", "a.json", Some("gate")), ("a", "a.json", Some("gate"))];
    let mut two = Object::new();
    two.insert("a", Value::Null);
    two.insert("b", Value::Null);
    let two = Value::Object(two);
    let refused: Vec<_> = pin_digests(&two, &[("a", None)], &twice).collect();
    assert!(
        matches!(refused.as_slice(), [Err(refusal)] if refusal.kind() == Kind::Refused),
        "a key outside a table that repeats a key is refused: {refused:?}"
    );
}

#[test]
fn the_count_of_differences_counts_each_changed_member() {
    let row = rows()
        .iter()
        .find(|row| name(row) == "two refusable pins: acceptance off, hardware null")
        .expect("the row");
    let base = rows()
        .iter()
        .find(|row| name(row) == "the base record")
        .expect("the base row");
    let [record, files] = edited_documents(row);
    let [base_record, base_files] = edited_documents(base);
    assert_eq!(differences(&record, &base_record), 2);
    assert_eq!(differences(&files, &base_files), 0);
}

#[test]
fn each_fold_is_its_own_fold_and_starts_at_a_scalar() {
    for (from, to) in FOLDS.iter() {
        assert!(!(0xd800..=0xdfff).contains(from), "{from:x} is a scalar");
        assert!(
            (1..=3).contains(&to.code_points().count()),
            "{from:x} folds to one to three"
        );
        assert_eq!(&casefold(to), to, "the fold of {from:x} folds to itself");
    }
}
