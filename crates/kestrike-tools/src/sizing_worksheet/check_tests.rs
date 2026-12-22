use std::borrow::Cow;
use std::fs;

use super::{
    AT, COLD, KEYS, LEVELS, PINNED, PROPERTIES, RESOURCES, ROW_KEYS, SCENARIO_KEYS, STORE, WARM,
    WORKSHEET, check, load,
};
use crate::hit_gate::{Form, Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::Records;
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::starts;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::sizing_worksheet::COUNTS;
use crate::sizing_worksheet::check_support::{
    DOCUMENT, Planted, checked, planted, recorded, records, records_with, word, worksheet,
    worksheet_text,
};
use crate::text::Text;

fn rows() -> impl Iterator<Item = &'static Object> {
    items(recorded("rows")).iter().map(members)
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| word(row.get("name").expect("a row is named")) == name)
        .unwrap_or_else(|| panic!("the recorded rows hold {name}"))
}

fn name(row: &Object) -> &str {
    word(row.get("name").expect("a row is named"))
}

fn edited(row: &Object) -> Value {
    let mut edited = worksheet();
    apply(
        &mut edited,
        row.get("edits").expect("a row holds its edits"),
    );
    assert_eq!(
        hexdigest(json::line(&edited).as_bytes()),
        word(
            row.get("worksheet_sha256")
                .expect("a row holds its worksheet's digest")
        ),
        "{}",
        name(row)
    );
    edited
}

fn row_records<'r>(row: &Object, committed: &'r Records) -> Cow<'r, Records> {
    match row.get("records") {
        Some(overrides) => Cow::Owned(records_with(members(overrides))),
        None => Cow::Borrowed(committed),
    }
}

/// `answer` returns the result of checking `worksheet` in the recorder's format: the open items
/// under `open`, or the sentence of a refusal under `refused` or of a fault under `fault`.
fn answer(planted: &Planted, records: &Records, worksheet: &Value) -> Value {
    let (mut sources, mut constants) = planted.sources();
    let mut answer = Object::new();
    match check(worksheet, records, &mut sources, &mut constants, &COUNTS) {
        Ok(open) => answer.insert(
            "open",
            Value::Array(open.into_iter().map(Value::String).collect()),
        ),
        Err(refusal) => {
            let sentence = Value::String(refusal.sentence().clone());
            match refusal.kind() {
                Kind::Refused => answer.insert("refused", sentence),
                Kind::Fault => answer.insert("fault", sentence),
            }
        }
    }
    Value::Object(answer)
}

/// `paired` returns the answer a row expects of the library: the recorded `script` answer, or the
/// row's `library` beside a non-empty `differs`. A `script` is an object of one member, `open`,
/// `refused` or `raises`, and a `library` of one member, `open`, `refused` or `fault`. A fault pairs
/// with a raised exception in both directions: a `script` that raised comes with a `library` whose
/// `fault` is a non-empty text, and such a `library` comes with a `script` that raised. The row's
/// `raises` then names the exception, `TypeError` or `KeyError`, and its `differs` holds that
/// name. `paired` rejects a row-level `raises` unless the `script` raised.
fn paired(row: &Object) -> Result<&Value, String> {
    let one = |answer: &Value, key: &str| matches!(answer, Value::Object(answer) if answer.len() == 1 && answer.get(key).is_some());
    let script = row.get("script").ok_or("a row holds the script's answer")?;
    if !["open", "refused", "raises"]
        .iter()
        .any(|key| one(script, key))
    {
        return Err("a script's answer is one member: open, refused or raises".to_owned());
    }
    let raised = members(script).get("raises");
    let Some(library) = row.get("library") else {
        return match (raised, row.get("raises")) {
            (None, None) => Ok(script),
            (None, Some(_)) => Err("a row names an exception its script did not raise".to_owned()),
            (Some(_), _) => Err("a row whose script raises states the library's fault".to_owned()),
        };
    };
    let Some(Value::String(differs)) = row.get("differs").filter(|named| is_filled(named)) else {
        return Err("a library answer names its difference".to_owned());
    };
    if json::dump(library) == json::dump(script) {
        return Err("a library answer differs from the script's".to_owned());
    }
    if !["open", "refused", "fault"]
        .iter()
        .any(|key| one(library, key))
    {
        return Err("a library answer is one member: open, refused or fault".to_owned());
    }
    let fault = members(library).get("fault");
    match (raised, row.get("raises")) {
        (None, None) if fault.is_none() => Ok(library),
        (Some(Value::String(raised)), Some(Value::String(named)))
            if fault.is_some_and(is_filled)
                && raised == named
                && ["TypeError", "KeyError"]
                    .iter()
                    .any(|name| *raised == *name)
                && differs.to_string().contains(&raised.to_string()) =>
        {
            Ok(library)
        }
        _ => Err("a fault pairs with the exception the script raised".to_owned()),
    }
}

fn is_filled(value: &Value) -> bool {
    matches!(value, Value::String(text) if !text.is_empty())
}

fn expected(row: &Object) -> &Value {
    paired(row).unwrap_or_else(|problem| panic!("{problem}: {row:?}"))
}

fn passes(answer: &Value) -> bool {
    members(answer).get("open").is_some()
}

/// `answers` asserts, for each row of `case`, that the library's answer to the row's worksheet
/// equals [`expected`], and returns the count of the case's rows.
fn answers(case: &str) -> usize {
    let (planted, committed) = (planted(), records());
    let mut count = 0;
    for row in rows().filter(|row| word(row.get("case").expect("a row names its case")) == case) {
        assert_eq!(
            json::dump(&answer(
                &planted,
                &row_records(row, &committed),
                &edited(row)
            )),
            json::dump(expected(row)),
            "{}",
            name(row)
        );
        count += 1;
    }
    count
}

fn texts(value: &Value) -> Vec<String> {
    items(value)
        .iter()
        .map(|item| word(item).to_owned())
        .collect()
}

fn self_test(name: &str) -> Vec<String> {
    texts(
        members(recorded("self_test"))
            .get(name)
            .expect("the document holds the self-test's names"),
    )
}

#[test]
fn the_committed_worksheet_checks_and_lists_every_owner_handoff_quantile_and_envelope_hole() {
    let directory = Scratch::new("worksheet-load");
    let path = directory.0.join("sizing.json");
    fs::write(&path, worksheet_text()).expect("the worksheet is written");
    let worksheet = load(&path, Form::Path).expect("the worksheet loads");
    let planted = planted();
    let (mut sources, mut constants) = planted.sources();
    let found = check(
        &worksheet,
        &records(),
        &mut sources,
        &mut constants,
        &COUNTS,
    )
    .unwrap_or_else(|refusal| panic!("the committed worksheet checks: {refusal}"));
    let inputs = members(
        members(&worksheet)
            .get("inputs")
            .expect("the worksheet's inputs"),
    );
    let entry = |name: &str, key: &str| {
        word(
            members(inputs.get(name).expect("an input"))
                .get(key)
                .expect("a member"),
        )
        .to_owned()
    };
    let mut owners: Vec<String> = inputs
        .iter()
        .filter(|(_, input)| {
            members(input).get("kind") == Some(&Value::String(Text::from("owner")))
        })
        .map(|(name, _)| name.to_string())
        .collect();
    let mut wanted = self_test("owner");
    owners.sort();
    wanted.sort();
    assert_eq!(owners, wanted);
    assert_eq!(owners.len(), 26);
    let scenarios = members(
        members(&worksheet)
            .get("scenarios")
            .expect("the worksheet's scenarios"),
    );
    let mut expected: Vec<String> = scenarios
        .iter()
        .map(|(scenario, _)| format!("scenario {scenario} records no quantile"))
        .chain(
            self_test("envelope")
                .iter()
                .map(|key| format!("the frame envelope declares no {key}")),
        )
        .chain(self_test("handoff").iter().map(|name| {
            format!(
                "input {name} has no measured source: {}: {}",
                entry(name, "owner"),
                entry(name, "draft")
            )
        }))
        .chain(self_test("owner").iter().map(|name| {
            format!(
                "owner input {name} is unrecorded ({})",
                entry(name, "owner")
            )
        }))
        .collect();
    let mut found: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert_eq!(found.len(), 41);
    expected.sort();
    found.sort();
    assert_eq!(found, expected);
}

/// The open items of the recorded worksheet come in the script's order: the scenarios' quantiles
/// first, then the inputs' items in the inputs' document order.
#[test]
fn the_committed_worksheet_lists_its_open_items_in_the_scripts_order() {
    let planted = planted();
    let found = answer(&planted, &records(), &worksheet());
    assert_eq!(json::dump(&found), json::dump(recorded("committed")));
    assert_eq!(
        items(members(&found).get("open").expect("the worksheet passes")).len(),
        41
    );
}

/// A row without `library` gets the script's recorded sentence, which holds the row's `asserts`.
/// The three rows of an expression that holds `**`, a literal outside 1 and 2, or a sign get the
/// library's sentence.
#[test]
fn each_worksheet_rule_refuses_by_its_message() {
    let (planted, records) = (planted(), records());
    let table: Vec<&Object> = rows()
        .filter(|row| word(row.get("case").expect("a row names its case")) == "refusals")
        .collect();
    assert_eq!(table.len(), 62);
    for row in table {
        let found = answer(&planted, &records, &edited(row));
        assert_eq!(
            json::dump(&found),
            json::dump(expected(row)),
            "{}",
            name(row)
        );
        let sentence = refused_with(&found);
        if row.get("library").is_none() {
            let asserted = word(row.get("asserts").expect("a row names what it asserts"));
            assert!(sentence.contains(asserted), "{}: {sentence:?}", name(row));
        }
    }
}

/// `differences` counts the members in which two values differ: the members one object holds and
/// the other lacks, and, within the members both hold and the items of two arrays of one length,
/// each pair of leaves that differ. Two arrays of different lengths differ in one member.
fn differences(left: &Value, right: &Value) -> usize {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let within: usize = left
                .iter()
                .map(|(key, value)| {
                    right
                        .get_text(key)
                        .map_or(1, |other| differences(value, other))
                })
                .sum();
            within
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

/// A control that passes and differs from `row` in one member shows that the row's refusal comes
/// from that member.
fn beside(row: &Object) -> &'static Object {
    let control = self::row(word(row.get("beside").expect("the row names its control")));
    assert!(
        passes(expected(control)),
        "the control passes: {}",
        name(control)
    );
    assert!(!passes(expected(row)), "the row is refused: {}", name(row));
    assert_eq!(
        differences(&edited(row), &edited(control)),
        1,
        "{} beside {}",
        name(row),
        name(control)
    );
    control
}

#[test]
fn the_count_of_differences_sees_members_added_or_dropped_and_a_leaf_changed() {
    assert_eq!(differences(&edited(row("an extra key")), &worksheet()), 1);
    let two = row("two broken rules: properties and assumptions");
    assert_eq!(differences(&edited(two), &worksheet()), 2);
    assert_eq!(differences(&edited(row("version 0")), &worksheet()), 1);
    assert_eq!(differences(&worksheet(), &worksheet()), 0);
}

#[test]
fn every_row_that_names_a_control_differs_from_it_in_one_member() {
    let named: Vec<&Object> = rows().filter(|row| row.get("beside").is_some()).collect();
    for row in &named {
        beside(row);
    }
    assert_eq!(named.len(), 86, "the rows name their controls");
}

#[test]
fn a_row_of_an_unassigned_code_point_differs_from_the_script_in_its_escape_alone() {
    let row = row("an unread input named by an unassigned code point");
    let script = refused_with(row.get("script").expect("the script's answer"));
    assert!(script.contains("\\u0378"), "{script}");
    assert_eq!(
        refused_with(expected(row)),
        script.replace("\\u0378", "\u{378}")
    );
}

/// Each triple holds the number of a rule, which rises in the order the rules run, a part of the
/// rule's refusal and a row that breaks that rule beside a passing control. Behind its own rule a
/// row keeps every later rule, with four exceptions: the row of 395 makes `scenarios` a list,
/// which the scenarios' rules read as an object, while its inputs and rows stay objects; the row
/// of 414 names an input the later rules look up and the worksheet lacks; the row of 437 breaks
/// the same rule in a second scenario; and the row of 454 also breaks rule 461.
const ALONE: [(u32, &str, &str); 26] = [
    (383, "the worksheet keys are not", "version 0"),
    (386, "the worksheet pins another", "T844 row 47"),
    (388, "the property map does not name", "T844 row 48"),
    (391, "the assumptions omit a store", "l-data-ratio empty"),
    (
        393,
        "the store-qualification assumption is not",
        "T844 row 25",
    ),
    (
        395,
        "the inputs, rows or scenarios are no objects",
        "scenarios a list",
    ),
    (
        400,
        "is measured at no envelope/structural/owner input",
        "T844 row 37",
    ),
    (404, "is below its floor", "T844 row 51"),
    (409, "breaks the row shape", "a row of level rack"),
    (414, "reads undeclared inputs", "T844 row 29"),
    (
        416,
        "row store_steps names an unknown assumption",
        "a row naming an unknown assumption",
    ),
    (
        417,
        "reads a store input without every store assumption",
        "T844 row 17",
    ),
    (
        419,
        "sizes RAM from persisted extent rows",
        "host_ram reads unit_entries",
    ),
    (423, "keys are not ['assumptions', 'capacity'", "T844 row 2"),
    (
        425,
        "names no frame class or no trigger",
        "standby-takeover trigger empty",
    ),
    (428, "quantile is none of", "T844 row 4"),
    (430, "has a step that is no list of time rows", "T844 row 9"),
    (
        435,
        "scales a step by no measured ratio input",
        "T844 row 10",
    ),
    (437, "scales a step by a store input", "T844 row 11"),
    (
        439,
        "has a capacity row that is no ratio row",
        "T844 row 46",
    ),
    (
        443,
        "scenario fresh-host-recovery names an unknown assumption",
        "T844 row 23",
    ),
    (445, "does not carry", "T844 row 22"),
    (454, "of class warm-takeover reads", "T844 row 5"),
    (458, "belong to no scenario", "T844 row 28"),
    (459, "are read by no scenario", "T844 row 27"),
    (461, "serve both a host-loss scenario", "T844 row 7"),
];

#[test]
fn each_of_the_twenty_six_tests_fires_alone_beside_a_control() {
    let (planted, records) = (planted(), records());
    for (line, part, name) in ALONE {
        let row = row(name);
        let control = beside(row);
        let found = answer(&planted, &records, &edited(row));
        let said = refused_with(&found);
        assert!(said.contains(part), "{line}: {said:?}");
        for (other, other_part, _) in ALONE.iter().filter(|(other, _, _)| *other != line) {
            assert!(
                !said.contains(other_part),
                "{line} breaks one test, not {other}: {said:?}"
            );
        }
        assert!(
            passes(&answer(&planted, &records, &edited(control))),
            "{line}"
        );
    }
}

/// `named_rows` checks each named row's answer against [`expected`], checks a row that names a
/// control with [`beside`], and returns the library's answers in the order of `names`.
fn named_rows(names: &[&str]) -> Vec<Value> {
    let (planted, committed) = (planted(), records());
    names
        .iter()
        .map(|name| {
            let row = row(name);
            if row.get("beside").is_some() {
                beside(row);
            }
            let found = answer(&planted, &row_records(row, &committed), &edited(row));
            assert_eq!(json::dump(&found), json::dump(expected(row)), "{name}");
            found
        })
        .collect()
}

#[test]
fn every_new_row_answers_as_recorded() {
    assert_eq!(answers("new"), 146);
}

#[test]
fn the_four_tests_no_row_of_the_table_fires_refuse_beside_their_controls() {
    for found in named_rows(&[
        "a list as the worksheet",
        "scenarios a list",
        "a row of level rack",
        "a row naming an unknown assumption",
    ]) {
        assert!(members(&found).get("refused").is_some(), "{found:?}");
    }
}

#[test]
fn a_version_of_zero_true_a_float_or_two_to_the_sixty_fourth_is_refused() {
    let found = named_rows(&["version 0", "version true", "version 1.0", "version 2^64"]);
    for found in &found {
        let said = refused_with(found);
        assert!(said.starts_with("malformed sizing worksheet: the worksheet keys are not "));
    }
    assert!(passes(&named_rows(&["version 2^64 - 1"])[0]));
}

#[test]
fn a_statistics_pin_off_while_the_frame_pin_holds_is_refused() {
    let found = named_rows(&["the statistics pin off while the frame holds"]);
    assert_eq!(
        refused_with(&found[0]),
        "malformed sizing worksheet: the worksheet pins another statistics than the committed one"
    );
}

#[test]
fn a_float_floor_equal_to_the_value_passes_and_a_null_value_under_a_floor_stays_open() {
    let found = named_rows(&[
        "a float floor equal to the value",
        "a value below a float floor",
        "a null value under its floor",
    ]);
    let unrecorded = "owner input checkpoint_slots is unrecorded (fleet owners)";
    assert!(!open_of(&found[0]).iter().any(|item| item == unrecorded));
    assert!(members(&found[1]).get("refused").is_some());
    assert!(open_of(&found[2]).iter().any(|item| item == unrecorded));
}

#[test]
fn a_scenario_reads_an_input_through_an_at_and_a_floor_one_step_deep() {
    let found = named_rows(&[
        "peak_ram measured at a cold owner input",
        "a floor read through an at input is followed no further",
        "a floor read through a row",
    ]);
    assert_eq!(
        refused_with(&found[0]),
        "malformed sizing worksheet: scenario standby-takeover of class warm-takeover reads \
         concurrent_volume_losses, bound to volume-loss-control"
    );
    assert_eq!(
        refused_with(&found[1]),
        "malformed sizing worksheet: inputs ['min_slots'] are read by no scenario"
    );
    assert!(passes(&found[2]));
}

#[test]
fn each_lookup_of_an_array_or_an_object_in_a_set_or_a_table_is_a_fault() {
    let names = [
        "a list resource",
        "a list among a row's assumptions",
        "a list after an unknown assumption of a row",
        "a list class",
        "a list quantile",
        "an object quantile",
        "a list among a step's rows",
        "a list ratio",
        "a list among the capacity rows",
        "a list among a scenario's assumptions",
    ];
    for found in named_rows(&names) {
        assert!(members(&found).get("fault").is_some(), "{found:?}");
    }
    let refused = named_rows(&[
        "a step that names no row ahead of a list",
        "a row of level rack and a list resource",
        "a step scaled by null",
        "standby-takeover quantile 0.99",
        "a floor of 3",
    ]);
    for found in refused {
        assert!(members(&found).get("refused").is_some(), "{found:?}");
    }
}

const STATED: [&str; 18] = [
    "T844 row 32",
    "T844 row 33",
    "T844 row 34",
    "a comment outside ASCII in an expression",
    "a frame record without its version",
    "a list after an unknown assumption of a row",
    "a list among a row's assumptions",
    "a list among a scenario's assumptions",
    "a list among a step's rows",
    "a list among the capacity rows",
    "a list class",
    "a list quantile",
    "a list ratio",
    "a list ratio ahead of a null ratio",
    "a list resource",
    "a statistics record without its version",
    "an object quantile",
    "an unread input named by an unassigned code point",
];

#[test]
fn only_the_stated_rows_answer_otherwise_than_the_script() {
    let mut stated: Vec<&str> = rows()
        .filter(|row| row.get("library").is_some())
        .map(name)
        .collect();
    stated.sort_unstable();
    assert_eq!(stated, STATED);
}

#[test]
fn the_constants_are_the_scripts() {
    let constants = members(recorded("constants"));
    let set = |name: &str| {
        texts(
            constants
                .get(name)
                .expect("the document holds the constant"),
        )
    };
    let rust = |set: &[&str]| {
        set.iter()
            .map(|member| (*member).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(set("KEYS"), rust(&KEYS));
    assert_eq!(set("PROPERTIES"), rust(&PROPERTIES));
    assert_eq!(set("PINNED"), rust(&PINNED));
    assert_eq!(set("STORE"), rust(&STORE));
    assert_eq!(set("AT"), rust(&AT));
    assert_eq!(set("LEVELS"), rust(&LEVELS));
    assert_eq!(set("RESOURCES"), rust(&RESOURCES));
    assert_eq!(set("ROW_KEYS"), rust(&ROW_KEYS));
    assert_eq!(set("SCENARIO_KEYS"), rust(&SCENARIO_KEYS));
    let one = |name: &str| {
        word(
            constants
                .get(name)
                .expect("the document holds the constant"),
        )
    };
    assert_eq!(one("WARM"), WARM);
    assert_eq!(one("COLD"), COLD);
    assert_eq!(one("WORKSHEET"), WORKSHEET);
}

/// Each copy of a recorded row breaks one condition of [`paired`] and keeps the others.
#[test]
fn a_fault_pairs_with_the_exception_the_script_raised_in_both_directions() {
    let text = |word: &str| Value::String(Text::from(word));
    let one = |key: &str, value: Value| {
        let mut answer = Object::new();
        answer.insert(key, value);
        Value::Object(answer)
    };
    let raises = |name: &str| one("raises", text(name));
    let changed = |row: &Object, edits: &[(&str, Option<Value>)]| {
        let mut row = row.clone();
        for (key, value) in edits {
            match value {
                Some(value) => row.insert(*key, value.clone()),
                None => drop(row.remove(key)),
            }
        }
        paired(&row).map(|_| ())
    };
    let fault = row("a list class");
    let differs = word(fault.get("differs").expect("the row names its difference"));
    assert!(differs.ends_with("TypeError"), "{differs}");
    assert_eq!(paired(fault).map(|_| ()), Ok(()));
    let outside = [
        ("raises", Some(text("ValueError"))),
        ("script", Some(raises("ValueError"))),
        (
            "differs",
            Some(text(&differs.replace("TypeError", "ValueError"))),
        ),
    ];
    assert!(changed(fault, &outside).is_err());
    let unnamed = differs.replace("TypeError", "an exception");
    assert!(changed(fault, &[("differs", Some(text(&unnamed)))]).is_err());
    assert!(changed(fault, &[("raises", Some(text("KeyError")))]).is_err());
    let mut wide = Object::new();
    wide.insert("raises", text("TypeError"));
    wide.insert("more", Value::Null);
    assert!(changed(fault, &[("script", Some(Value::Object(wide)))]).is_err());
    let sentence = one("refused", text("a sentence"));
    let unraised = [("script", Some(sentence.clone())), ("raises", None)];
    assert!(changed(fault, &unraised).is_err());
    let refusal = row("T844 row 32");
    assert_eq!(paired(refusal).map(|_| ()), Ok(()));
    let raised = [
        ("script", Some(raises("TypeError"))),
        ("raises", Some(text("TypeError"))),
        ("differs", Some(text(differs))),
    ];
    assert!(changed(refusal, &raised).is_err());
    let alone = row("version 0");
    assert!(alone.get("library").is_none());
    assert_eq!(paired(alone).map(|_| ()), Ok(()));
    assert!(changed(alone, &[("script", Some(raises("TypeError")))]).is_err());
    assert_eq!(
        changed(alone, &[("raises", Some(text("TypeError")))]),
        Err("a row names an exception its script did not raise".to_owned())
    );
    let faulted = one("fault", text("a sentence"));
    assert!(changed(alone, &[("script", Some(faulted))]).is_err());
    assert!(changed(alone, &[("script", Some(text("a sentence")))]).is_err());
}

#[test]
fn a_fault_for_an_absent_member_names_the_input_that_lacks_it() {
    let records = records();
    let dropped = |edits: &str| {
        let mut edited = worksheet();
        apply(
            &mut edited,
            &json::parse(edits).expect("the edits are JSON"),
        );
        edited
    };
    let fault = |result: Result<(), Refusal>| {
        let refusal = result.expect_err("the absent member is a fault");
        assert_eq!(refusal.kind(), Kind::Fault);
        refusal.sentence().to_string()
    };
    let floor = |worksheet: &Value| {
        let tables = super::tables(worksheet, &records).expect("the tables are read");
        let slots = Text::from("checkpoint_slots");
        super::floor(&tables, &slots, tables.input(&slots).expect("the input"))
    };
    let ratios = |worksheet: &Value| {
        let tables = super::tables(worksheet, &records).expect("the tables are read");
        let rows = super::row_reads(&tables).expect("the rows keep their rules");
        let scenario = Text::from("standby-takeover");
        let listed = members(tables.scenarios.get("standby-takeover").expect("it"))
            .get("steps")
            .expect("the scenario's steps");
        let steps = super::steps(&rows, super::Subject("scenario", &scenario), listed)
            .expect("no step names a row by a list")
            .expect("the steps keep their rule");
        super::ratios(&tables, &scenario, steps).map(|_| ())
    };
    let open_item = |worksheet: &Value, input: &str| {
        let tables = super::tables(worksheet, &records).expect("the tables are read");
        let input = Text::from(input);
        super::open_item(&tables, &input, tables.input(&input).expect("the input")).map(|_| ())
    };
    let committed = worksheet();
    assert_eq!(floor(&committed), Ok(()));
    assert_eq!(ratios(&committed), Ok(()));
    assert_eq!(open_item(&committed, "checkpoint_slots"), Ok(()));
    assert_eq!(open_item(&committed, "recovery_ops"), Ok(()));
    assert_eq!(
        fault(floor(&dropped(
            r#"[["drop", ["inputs", "checkpoint_slots", "unit"]]]"#
        ))),
        "input checkpoint_slots holds no member unit"
    );
    assert_eq!(
        fault(floor(&dropped(
            r#"[["drop", ["inputs", "checkpoint_slots", "value"]]]"#
        ))),
        "input checkpoint_slots holds no member value"
    );
    let at_floor = r#"[["set", ["inputs", "checkpoint_slots", "value"], 3]]"#;
    assert_eq!(floor(&dropped(at_floor)), Ok(()));
    assert_eq!(
        fault(floor(&dropped(
            r#"[["set", ["inputs", "checkpoint_slots", "value"], 3],
                ["drop", ["inputs", "min_slots", "value"]]]"#
        ))),
        "input min_slots holds no member value"
    );
    assert_eq!(
        fault(ratios(&dropped(
            r#"[["drop", ["inputs", "l_data_ratio", "unit"]]]"#
        ))),
        "input l_data_ratio holds no member unit"
    );
    assert_eq!(
        fault(open_item(
            &dropped(r#"[["drop", ["inputs", "checkpoint_slots", "owner"]]]"#),
            "checkpoint_slots"
        )),
        "input checkpoint_slots holds no member owner"
    );
    assert_eq!(
        fault(open_item(
            &dropped(r#"[["drop", ["inputs", "recovery_ops", "draft"]]]"#),
            "recovery_ops"
        )),
        "input recovery_ops holds no member draft"
    );
}

#[test]
fn a_document_without_its_recorder_is_refused_beside_the_recorded_one() {
    let recorded = Value::Object(DOCUMENT.clone());
    assert!(checked(recorded.clone()).is_ok());
    let Value::Object(mut document) = recorded else {
        panic!("the recorded document is an object");
    };
    for key in ["commit", "python", "commands"] {
        let mut stripped = document.clone();
        let Some(Value::Object(fields)) = stripped.get_mut("recorded") else {
            panic!("the document records its recorder");
        };
        fields.remove(key);
        assert_eq!(
            checked(Value::Object(stripped)),
            Err(format!(
                "the recorded document's first member names no {key}"
            ))
        );
    }
    document.remove("recorded");
    assert!(checked(Value::Object(document)).is_err());
}

#[test]
fn a_worksheet_refused_ahead_of_its_inputs_lists_no_source_beside_its_control() {
    let (planted, records) = (planted(), records());
    let row = row("scenarios a list");
    let control = beside(row);
    assert!(!passes(&answer(&planted, &records, &edited(row))));
    assert_eq!(
        starts(&planted.log).len(),
        0,
        "the refused worksheet lists no source"
    );
    assert!(passes(&answer(&planted, &records, &edited(control))));
    assert!(
        !starts(&planted.log).is_empty(),
        "the control lists its sources"
    );
}

#[test]
fn a_worksheet_file_that_is_absent_is_refused_by_its_path() {
    let directory = Scratch::new("worksheet-absent");
    let path = directory.0.join("absent.json");
    let refusal: Refusal = load(&path, Form::Path).expect_err("an absent file is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    let said = refusal.sentence().to_string();
    let part = "is unreadable: ";
    let through = |sentence: &str| -> String {
        let end = sentence.find(part).expect("the refusal names the read") + part.len();
        sentence[..end].to_owned()
    };
    let shown = Text::from_os(path.as_os_str()).repr();
    assert_eq!(
        through(&said),
        format!("sizing worksheet PosixPath({shown}) {part}")
    );
    let script = word(
        members(
            load_row("an absent file")
                .get("script")
                .expect("the script's answer"),
        )
        .get("refused")
        .expect("the script refuses an absent file"),
    );
    let directory_text = directory.0.to_str().expect("a scratch path is UTF-8");
    assert_eq!(
        through(&said.replace(directory_text, "<dir>")),
        through(script)
    );
    fs::write(&path, worksheet_text()).expect("the worksheet is written");
    assert!(load(&path, Form::Path).is_ok());
}

fn refused_with(found: &Value) -> &str {
    word(members(found).get("refused").expect("the row is refused"))
}

fn refused_by(rows: &[(&str, &str)]) {
    let names: Vec<&str> = rows.iter().map(|(name, _)| *name).collect();
    for (found, (name, part)) in named_rows(&names).iter().zip(rows) {
        assert!(refused_with(found).contains(part), "{name}: {found:?}");
    }
}

#[test]
fn the_first_of_two_broken_rules_in_the_scripts_order_decides() {
    refused_by(&[
        (
            "two broken rules: properties and assumptions",
            "the property map does not name",
        ),
        ("both pins off", "pins another frame"),
        (
            "an at refused behind a later input's own rule",
            "owner input mutation_rate names no owner",
        ),
        (
            "an undeclared name ahead of a later row's shape",
            "row detection reads undeclared inputs",
        ),
        (
            "a row rule ahead of a scenario rule",
            "row host_ram breaks the row shape",
        ),
        (
            "an earlier scenario's rule ahead of a later one's",
            "scenario standby-takeover quantile is none of",
        ),
        (
            "a ratio of no measured input ahead of a store ratio",
            "scales a step by no measured ratio input",
        ),
        (
            "an unplaced row ahead of an unread input",
            "rows ['spare'] belong to no scenario",
        ),
    ]);
}

#[test]
fn a_step_s_shape_is_refused_ahead_of_another_step_s_ratio_in_either_order() {
    let shape = "has a step that is no list of time rows";
    let ratio = "scales a step by no measured ratio input";
    let pairs = [
        (
            "an earlier step's ratio of unit s ahead of a later step of no row",
            "an earlier step's ratio of unit s ahead of a later step of the detection row",
        ),
        (
            "an earlier step of no row ahead of a later step's ratio of unit s",
            "an earlier step of the detection row ahead of a later step's ratio of unit s",
        ),
    ];
    refused_by(&[
        (pairs[0].0, shape),
        (pairs[0].1, ratio),
        (pairs[1].0, shape),
        (pairs[1].1, ratio),
    ]);
    for (broken, control) in pairs {
        assert_eq!(
            differences(&edited(row(broken)), &edited(row(control))),
            1,
            "{broken}"
        );
    }
}

/// A measured input whose `at` is a list gets the refusal of the input's own rule, which runs
/// ahead of the rule that reads the values of an `at`.
#[test]
fn an_at_that_is_no_object_is_refused_by_the_input_s_own_rule() {
    let found = named_rows(&["peak_ram at a list"]);
    assert_eq!(
        refused_with(&found[0]),
        "malformed sizing worksheet: measured input peak_ram holds `at` keys outside the frame \
         header of its evidence kinds"
    );
}

/// Each `at` value must name an envelope, structural, or owner input, and a scenario reads the
/// input named by each value of a ratio's `at`.
#[test]
fn each_value_of_an_at_is_held_to_its_rule_and_read_by_the_scenario() {
    let measured = "malformed sizing worksheet: input peak_ram is measured at no \
                    envelope/structural/owner input";
    let unrecorded = "owner input ratio_objects is unrecorded (x)";
    let unread = "an owner input unread beside a ratio's second at";
    let first = "an owner input reached through a ratio's first at alone";
    let found = named_rows(&[
        "peak_ram at two envelope inputs",
        "peak_ram at an envelope input and a measured input",
        "peak_ram at a measured input and an envelope input",
        "an owner input reached through a ratio's second at alone",
        first,
        unread,
    ]);
    assert!(passes(&found[0]));
    assert_eq!(refused_with(&found[1]), measured);
    assert_eq!(refused_with(&found[2]), measured);
    assert!(open_of(&found[3]).iter().any(|item| item == unrecorded));
    assert!(open_of(&found[4]).iter().any(|item| item == unrecorded));
    assert_eq!(
        refused_with(&found[5]),
        "malformed sizing worksheet: inputs ['ratio_objects'] are read by no scenario"
    );
    assert_eq!(differences(&edited(row(first)), &edited(row(unread))), 1);
}

/// The pins compare by Python's equality: a version of `4.0` and the pin's keys in another order
/// equal the frame's pin.
#[test]
fn the_pins_compare_by_value_whatever_their_key_order_or_number_type() {
    for found in named_rows(&[
        "the frame pin of version 4.0",
        "the frame pin with its keys reversed",
    ]) {
        assert!(passes(&found), "{found:?}");
    }
}

/// A frame record other than the committed one refuses the committed worksheet's pin, and a
/// worksheet pinned to that record reads its envelope, whose `n_max` holds a value.
#[test]
fn the_worksheet_is_checked_against_the_records_passed() {
    let found = named_rows(&[
        "the committed worksheet beside other records",
        "the worksheet pinned to other records",
    ]);
    assert!(refused_with(&found[0]).contains("pins another frame"));
    let open = open_of(&found[1]);
    assert_eq!(open.len(), 40);
    assert!(
        !open
            .iter()
            .any(|item| item == "the frame envelope declares no n_max")
    );
}

#[test]
fn a_value_above_its_floor_passes() {
    let found = named_rows(&["checkpoint_slots above its floor"]);
    assert_eq!(open_of(&found[0]).len(), 40);
}

/// `at_least` orders an integer against a double by exact value: 2^53 + 3 is below the double
/// 2^53 + 4, which the integer rounds to as a double.
#[test]
fn a_floor_compares_an_integer_and_a_double_exactly() {
    let name = Text::from("slots");
    let low = Value::Float(9_007_199_254_740_996.0);
    let value =
        |digits: &str| Value::Integer(json::Integer::from_digits(false, digits).expect("digits"));
    assert_eq!(
        super::at_least(&name, &value("9007199254740995"), &low),
        Ok(false)
    );
    assert_eq!(
        super::at_least(&name, &value("9007199254740996"), &low),
        Ok(true)
    );
    assert_eq!(
        super::at_least(&name, &low, &value("9007199254740997")),
        Ok(false)
    );
    assert_eq!(
        super::at_least(&name, &low, &value("9007199254740996")),
        Ok(true)
    );
}

#[test]
fn the_open_items_follow_the_inputs_document_order_across_kinds() {
    let found = named_rows(&["an envelope input behind the owner inputs"]);
    let open = open_of(&found[0]);
    assert_eq!(
        open.last().map(String::as_str),
        Some("the frame envelope declares no n_max")
    );
}

#[test]
fn a_listed_sentence_sorts_by_code_point_and_writes_each_name_by_repr() {
    refused_by(&[
        (
            "two unplaced rows in reverse code point order",
            "rows ['aa_spare', 'zz_spare'] belong",
        ),
        (
            "two rows of both families in reverse code point order",
            "rows ['aa_share', 'zz_share'] serve",
        ),
        (
            "two cold inputs read in other than code point order",
            "reads concurrent_volume_losses, bound to",
        ),
        (
            "unread inputs whose names repr writes apart",
            "inputs [\"o'k\", '\u{e9}'] are read",
        ),
    ]);
}

fn load_row(name: &str) -> &'static Object {
    items(recorded("loads"))
        .iter()
        .map(members)
        .find(|row| word(row.get("name").expect("a load is named")) == name)
        .expect("the document holds the load")
}

fn loads(name: &str) -> (Vec<u8>, &'static Object) {
    let row = load_row(name);
    let hex = word(row.get("bytes").expect("a load holds its bytes"));
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal"))
        .collect();
    (
        bytes,
        members(row.get("script").expect("a load holds the script's answer")),
    )
}

/// The script reads the JSON object in UTF-16 and `load` refuses it; both read the object in
/// UTF-8 and refuse a file that is no JSON.
#[test]
fn load_reads_utf_8_alone_and_refuses_a_file_that_is_no_json() {
    let directory = Scratch::new("worksheet-loads");
    let path = directory.0.join("load.json");
    let read = |name: &str| {
        let (bytes, script) = loads(name);
        fs::write(&path, bytes).expect("the file is written");
        (load(&path, Form::Path), script)
    };
    let (found, script) = read("a JSON object in UTF-8");
    assert_eq!(
        json::dump(&found.expect("UTF-8 loads")),
        json::dump(script.get("loaded").expect("the script loads it"))
    );
    let (found, script) = read("a JSON object in UTF-16");
    assert!(script.get("loaded").is_some());
    let refusal = found.expect_err("UTF-16 is refused");
    assert!(
        refusal
            .sentence()
            .to_string()
            .starts_with("sizing worksheet is not JSON: "),
        "{refusal}"
    );
    let (found, script) = read("a file that is no JSON");
    let refusal = found.expect_err("a file that is no JSON is refused");
    let prefix = "sizing worksheet is not JSON: ";
    assert!(word(script.get("refused").expect("the script refuses it")).starts_with(prefix));
    assert!(
        refusal.sentence().to_string().starts_with(prefix),
        "{refusal}"
    );
}

/// The library reads a worksheet nested to the JSON reader's depth, which the script refuses at
/// its recursion limit; the loaded worksheet then passes the check with its 41 open items.
#[test]
fn load_reads_a_worksheet_nested_to_the_readers_depth_that_the_script_refuses() {
    let directory = Scratch::new("worksheet-deep");
    let path = directory.0.join("deep.json");
    let (bytes, script) = loads("a worksheet nested 1,000 levels deep");
    let text = std::str::from_utf8(&bytes).expect("the load is UTF-8");
    let deeper = json::parse(&format!("[{text}]")).expect_err("one more level is refused");
    assert_eq!(deeper.reason(), json::DEPTH_REASON);
    fs::write(&path, &bytes).expect("the file is written");
    assert!(
        word(script.get("refused").expect("the script refuses it"))
            .starts_with("sizing worksheet is not JSON: maximum recursion depth exceeded")
    );
    let worksheet = load(&path, Form::Path).expect("the library reads it");
    let (planted, records) = (planted(), records());
    let found = answer(&planted, &records, &worksheet);
    assert_eq!(open_of(&found).len(), 41);
}

fn open_of(found: &Value) -> Vec<String> {
    texts(members(found).get("open").expect("the worksheet passes"))
}

/// Each row breaks one conjunct of a rule and names a passing control that differs from it in
/// that one member.
#[test]
fn each_conjunct_of_a_rule_refuses_beside_its_control() {
    let names = [
        "a row of resource gpu",
        "a step with a third key",
        "a step of empty rows",
        "a step that is no object",
        "steps that are no list",
        "a capacity that is no list",
        "a scenario's assumptions that are no list",
        "a row that is no object",
        "the assumptions without host-loss-keeps-volume",
        "the assumptions without actual-volume-loss",
        "T844 row 48",
        "a property map with R18 beside R14 and R17",
        "a floor naming an absent input",
        "a floor naming an owner input of its unit",
        "an at naming an absent input",
        "a step scaled by an absent input",
        "a step scaled by a measured input of unit s",
    ];
    for name in names {
        assert!(
            row(name).get("beside").is_some(),
            "{name} names its control"
        );
    }
    for found in named_rows(&names) {
        assert!(members(&found).get("refused").is_some(), "{found:?}");
    }
}

#[test]
fn the_rule_that_comes_first_in_the_scripts_order_decides_within_a_pass() {
    refused_by(&[
        (
            "a floor refused ahead of a later input's at",
            "owner input checkpoint_slots is below its floor",
        ),
        (
            "an at refused ahead of a later input's floor",
            "input peak_ram is measured at no",
        ),
        (
            "an undeclared name ahead of a missing store assumption in one row",
            "row store_load reads undeclared inputs",
        ),
        (
            "a quantile refused ahead of a capacity in one scenario",
            "quantile is none of",
        ),
        (
            "an unread input ahead of rows of both families",
            "inputs ['spare'] are read by no scenario",
        ),
        (
            "a null ratio ahead of a list ratio",
            "scales a step by no measured ratio input",
        ),
        (
            "a time row in the capacity ahead of a list",
            "has a capacity row that is no ratio row",
        ),
        (
            "two rows broken in document order apart from code point order",
            "row volume_read breaks the row shape",
        ),
        (
            "a frame pin off beside a statistics record without its version",
            "pins another frame",
        ),
    ]);
    let fault = named_rows(&["a list ratio ahead of a null ratio"]);
    assert!(members(&fault[0]).get("fault").is_some());
}

#[test]
fn a_ratio_is_read_with_its_class_and_its_at_one_step_deep() {
    let found = named_rows(&[
        "a cold scenario scaled by the warm ratio",
        "an owner input read by no scenario",
        "an owner input reached through a ratio's at alone",
    ]);
    assert_eq!(
        refused_with(&found[0]),
        "malformed sizing worksheet: scenario actual-volume-loss of class volume-loss-control \
         reads l_data_ratio, bound to warm-takeover"
    );
    assert!(refused_with(&found[1]).contains("inputs ['ratio_objects'] are read by no scenario"));
    assert!(
        open_of(&found[2])
            .iter()
            .any(|item| item == "owner input ratio_objects is unrecorded (x)")
    );
}

#[test]
fn the_statistics_pin_is_checked_against_the_records_passed() {
    let found = named_rows(&[
        "the committed worksheet beside other statistics",
        "the worksheet pinned to other statistics",
    ]);
    assert!(refused_with(&found[0]).contains("pins another statistics"));
    assert_eq!(json::dump(&found[1]), json::dump(recorded("committed")));
}

#[test]
fn a_record_without_its_version_is_a_fault() {
    for found in named_rows(&[
        "a frame record without its version",
        "a statistics record without its version",
    ]) {
        assert!(members(&found).get("fault").is_some(), "{found:?}");
    }
}

#[test]
fn the_planted_sources_start_no_python_from_the_path() {
    let planted = planted();
    let (sources, _) = planted.sources();
    let python = std::path::Path::new(sources.python().expect("the sources name a stand-in"));
    assert!(python.is_absolute(), "{}", python.display());
    assert!(!python.exists(), "{}", python.display());
}
