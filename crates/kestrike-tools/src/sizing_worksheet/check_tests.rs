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
use crate::sizing_worksheet::COUNTS;
use crate::sizing_worksheet::check_support::{
    DOCUMENT, Planted, checked, planted, recorded, records, word, worksheet, worksheet_text,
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
    edited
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

/// `expected` returns the recorded `script` answer unless the row supplies `library`. A row whose
/// script raised supplies `library`, and `library` comes with a non-empty `differs`.
fn expected(row: &Object) -> &Value {
    let script = row
        .get("script")
        .expect("each row holds the script's answer");
    match row.get("library") {
        None => {
            assert!(
                members(script).get("raises").is_none(),
                "a row whose script raises states the library's fault: {row:?}"
            );
            script
        }
        Some(library) => {
            assert!(
                matches!(row.get("differs"), Some(Value::String(named)) if !named.is_empty()),
                "a library answer names its difference: {row:?}"
            );
            assert_ne!(json::dump(library), json::dump(script), "{row:?}");
            library
        }
    }
}

fn passes(answer: &Value) -> bool {
    members(answer).get("open").is_some()
}

/// `answers` asserts, for each row of `case`, that the library's answer to the row's worksheet
/// equals [`expected`], and returns the count of the case's rows.
fn answers(case: &str) -> usize {
    let (planted, records) = (planted(), records());
    let mut count = 0;
    for row in rows().filter(|row| word(row.get("case").expect("a row names its case")) == case) {
        assert_eq!(
            json::dump(&answer(&planted, &records, &edited(row))),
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
        let sentence = word(members(&found).get("refused").expect("the row is refused"));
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
fn the_count_of_differences_sees_a_member_added_and_a_leaf_changed() {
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
    assert!(named.len() >= 60, "the rows name their controls");
}

/// Each triple names a test's line in the script, a part of its refusal's sentence and a row that
/// breaks that test alone beside a passing control.
const ALONE: [(u32, &str, &str); 26] = [
    (383, "the worksheet keys are not", "version 0"),
    (386, "the worksheet pins another", "T844 row 47"),
    (388, "the property map does not name", "T844 row 48"),
    (391, "the assumptions omit a store", "T844 row 26"),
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
    (425, "names no frame class or no trigger", "T844 row 3"),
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
        let said = word(members(&found).get("refused").expect("the row is refused"));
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
    let (planted, records) = (planted(), records());
    names
        .iter()
        .map(|name| {
            let row = row(name);
            if row.get("beside").is_some() {
                beside(row);
            }
            let found = answer(&planted, &records, &edited(row));
            assert_eq!(json::dump(&found), json::dump(expected(row)), "{name}");
            found
        })
        .collect()
}

#[test]
fn every_new_row_answers_as_recorded() {
    assert_eq!(answers("new"), 80);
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
        let said = word(
            members(found)
                .get("refused")
                .expect("the version is refused"),
        );
        assert!(said.starts_with("malformed sizing worksheet: the worksheet keys are not "));
    }
    assert!(passes(&named_rows(&["version 2^64 - 1"])[0]));
}

#[test]
fn a_statistics_pin_off_while_the_frame_pin_holds_is_refused() {
    let found = named_rows(&["the statistics pin off while the frame holds"]);
    assert_eq!(
        word(
            members(&found[0])
                .get("refused")
                .expect("the pin is refused")
        ),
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
    let open = |found: &Value| texts(members(found).get("open").expect("the worksheet passes"));
    let unrecorded = "owner input checkpoint_slots is unrecorded (fleet owners (#91 Q11))";
    assert!(!open(&found[0]).iter().any(|item| item == unrecorded));
    assert!(members(&found[1]).get("refused").is_some());
    assert!(open(&found[2]).iter().any(|item| item == unrecorded));
}

#[test]
fn a_scenario_reads_an_input_through_an_at_and_a_floor_one_step_deep() {
    let found = named_rows(&[
        "peak_ram measured at a cold owner input",
        "a floor read through an at input is followed no further",
        "a floor read through a row",
    ]);
    let refused = |found: &Value| word(members(found).get("refused").expect("refused")).to_owned();
    assert_eq!(
        refused(&found[0]),
        "malformed sizing worksheet: scenario standby-takeover of class warm-takeover reads \
         concurrent_volume_losses, bound to volume-loss-control"
    );
    assert_eq!(
        refused(&found[1]),
        "malformed sizing worksheet: inputs ['min_slots'] are read by no scenario"
    );
    assert!(passes(&found[2]));
}

#[test]
fn the_eight_lookups_of_an_array_or_an_object_are_faults() {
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

const STATED: [&str; 13] = [
    "T844 row 32",
    "T844 row 33",
    "T844 row 34",
    "a list after an unknown assumption of a row",
    "a list among a row's assumptions",
    "a list among a scenario's assumptions",
    "a list among a step's rows",
    "a list among the capacity rows",
    "a list class",
    "a list quantile",
    "a list ratio",
    "a list resource",
    "an object quantile",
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
    let path = directory.0.join("sizing.json");
    let refusal: Refusal = load(&path, Form::Path).expect_err("an absent file is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    let said = refusal.sentence().to_string();
    assert!(
        said.starts_with(&format!(
            "sizing worksheet PosixPath('{}') is unreadable: ",
            path.display()
        )),
        "{said}"
    );
    fs::write(&path, worksheet_text()).expect("the worksheet is written");
    assert!(load(&path, Form::Path).is_ok());
}
