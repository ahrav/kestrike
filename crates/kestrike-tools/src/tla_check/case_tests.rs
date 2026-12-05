use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::{EXIT_STATUS, PROFILES, cases, completes, exit_status, killing, violation};
use crate::classes;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::tla_check::recorded_support::{
    self, Raised, Row, SCRIPT, case_of, fields, member, named, object_of, replay, text_of, top,
    value, values,
};
use crate::tla_check::{device, identity, lifecycle, recovery};

const NAME: &str = "case_recorded.json";
const DOCUMENT: &str = include_str!("case_recorded.json");

fn recorded() -> Vec<Row> {
    recorded_support::rows(NAME, DOCUMENT)
}

fn integer(value: u8) -> Value {
    Value::Integer(Integer::from(u64::from(value)))
}

fn as_recorded(row: &Row) -> Result<Value, Raised> {
    row.result.clone()
}

#[test]
fn every_row_names_one_of_the_recorded_functions_and_constants() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
    let expected = [
        "DEVICE_ACTIONS",
        "DEVICE_PARTS",
        "ENDING_ACTIONS",
        "EXIT_STATUS",
        "IDENTITY_ACTIONS",
        "PROFILES",
        "PUT_ACTIONS",
        "READ_ACTIONS",
        "RECOVERY_ACTIONS",
        "cases",
        "completes",
        "exit_status",
        "killing",
        "violation",
    ];
    assert_eq!(functions, expected.into_iter().map(str::to_owned).collect());
}

#[test]
fn the_cases_equal_the_recorded_rows_field_by_field_and_in_order() {
    let families = [
        lifecycle::cases().len(),
        identity::cases().len(),
        recovery::cases().len(),
        device::cases().len(),
    ];
    assert_eq!(families, [47, 52, 42, 20]);
    let declared = cases();
    let rows: Vec<Row> = recorded()
        .into_iter()
        .filter(|row| row.function == "cases")
        .collect();
    assert_eq!((declared.len(), rows.len()), (161, 161));
    for (index, (case, row)) in declared.iter().zip(&rows).enumerate() {
        assert_eq!(
            row.arguments,
            [Value::Integer(Integer::from(index))],
            "row {index} names its index"
        );
        let Ok(Value::Object(held)) = &row.result else {
            panic!("row {index} returns no object: {:?}", row.result);
        };
        let made = fields(case);
        let Some(Value::Object(settings)) = made.get("settings") else {
            panic!("{}: the fields hold no settings", case.name);
        };
        assert_eq!(
            settings.len(),
            case.settings.len(),
            "{}: a setting's name stands twice",
            case.name
        );
        assert_eq!(
            held.len(),
            made.len(),
            "{}: the row holds {} fields",
            case.name,
            held.len()
        );
        for ((field, value), (recorded_field, recorded_value)) in made.iter().zip(held.iter()) {
            assert_eq!(
                field, recorded_field,
                "{}: the fields stand in another order",
                case.name
            );
            assert_eq!(
                value, recorded_value,
                "{}: the first field that differs is {field}",
                case.name
            );
        }
    }
}

#[test]
fn exit_status_gives_each_recorded_status() {
    let count = replay(&recorded(), "exit_status", as_recorded, |arguments| {
        exit_status(text_of(&arguments[0])).map(integer)
    });
    assert_eq!(count, 126);
}

#[test]
fn completes_gives_each_recorded_answer() {
    let count = replay(&recorded(), "completes", as_recorded, |arguments| {
        completes(&named(arguments)).map(Value::Bool)
    });
    assert_eq!(count, 181);
}

/// Python's `repr` writes U+0378, which Unicode 13.0 leaves unassigned, as the escape `\u0378`, and
/// [`Text::repr`] writes the code point itself, so the refusal of `killing` for an outcome that holds
/// it differs from the recorded sentence in that escape alone.
fn as_written(row: &Row) -> Result<Value, Raised> {
    let holds = json::line(&Value::Array(row.arguments.clone())).contains("\\u0378");
    row.result.clone().map_err(|raised| Raised {
        sentence: raised.sentence.map(|sentence| {
            if holds {
                sentence.replace("\\u0378", "\u{378}")
            } else {
                sentence
            }
        }),
        ..raised
    })
}

#[test]
fn killing_gives_each_recorded_property_or_sentence() {
    let count = replay(&recorded(), "killing", as_written, |arguments| {
        killing(&named(arguments)).map(|found| found.map_or(Value::Null, |name| value(&name)))
    });
    assert_eq!(count, 181);
}

#[test]
fn violation_gives_the_recorded_outcome() {
    let count = replay(&recorded(), "violation", as_recorded, |arguments| {
        Ok(value(&violation(text_of(&arguments[0]))))
    });
    assert_eq!(count, 1);
}

#[test]
fn each_table_holds_its_recorded_value() {
    let mut profiles = Object::new();
    for (name, tiers) in PROFILES {
        profiles.insert(name, values(tiers));
    }
    let statuses = EXIT_STATUS
        .iter()
        .map(|&(prefix, status)| Value::Array(vec![value(prefix), integer(status)]))
        .collect();
    let tables = [
        ("PROFILES", Value::Object(profiles)),
        ("EXIT_STATUS", Value::Array(statuses)),
        ("PUT_ACTIONS", values(lifecycle::PUT_ACTIONS)),
        ("ENDING_ACTIONS", values(lifecycle::ENDING_ACTIONS)),
        ("READ_ACTIONS", values(lifecycle::READ_ACTIONS)),
        ("IDENTITY_ACTIONS", values(identity::IDENTITY_ACTIONS)),
        ("RECOVERY_ACTIONS", values(recovery::RECOVERY_ACTIONS)),
        ("DEVICE_ACTIONS", values(device::DEVICE_ACTIONS)),
        ("DEVICE_PARTS", value(device::DEVICE_PARTS)),
    ];
    let rows = recorded();
    for (name, value) in tables {
        let count = replay(&rows, name, as_recorded, |arguments| {
            assert!(arguments.is_empty(), "{name} takes no arguments");
            Ok(value.clone())
        });
        assert_eq!(count, 1, "{name} has one row");
    }
}

#[test]
fn the_declaration_lists_every_runner_case_in_one_profile() {
    let path = top().join("verification/tlc/expected.json");
    let read =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration =
        json::parse_unique(&read).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration = object_of(&declaration);
    let declared = cases();
    let mut names: Vec<&str> = declared.iter().map(|case| case.name.as_str()).collect();
    names.sort_unstable();
    let mut listed: Vec<&str> = Vec::new();
    for (_, tier) in object_of(member(declaration, "profiles")).iter() {
        let Value::Array(tier) = tier else {
            panic!("a profile is no list: {}", json::line(tier));
        };
        listed.extend(tier.iter().map(text_of));
    }
    listed.sort_unstable();
    assert_eq!(names, listed);
    assert_eq!(
        names.iter().collect::<BTreeSet<_>>().len(),
        names.len(),
        "a name stands twice"
    );
    let entries = object_of(member(declaration, "cases"));
    let mut keys: Vec<&str> = entries
        .iter()
        .map(|(key, _)| key.to_str().expect("a case name is UTF-8"))
        .collect();
    keys.sort_unstable();
    assert_eq!(names, keys);
    for case in &declared {
        let entry = object_of(member(entries, &case.name));
        assert_eq!(
            text_of(member(entry, "outcome")),
            case.expected,
            "{}: the outcome differs",
            case.name
        );
        let finishes = completes(case).unwrap_or_else(|error| panic!("{}: {error}", case.name));
        assert_eq!(
            entry.get("distinct").is_some(),
            finishes,
            "{}: distinct stands where completes does not",
            case.name
        );
    }
}

#[test]
fn every_setting_invariant_and_specification_name_is_a_plain_identifier() {
    let plain = classes::compiled(r"\A[A-Za-z_][A-Za-z0-9_]*\z");
    let declared = cases();
    let settings: BTreeSet<&str> = declared
        .iter()
        .flat_map(|case| case.settings.iter().map(|(name, _)| name.as_str()))
        .collect();
    let invariants: BTreeSet<&str> = declared
        .iter()
        .filter_map(|case| case.invariant.as_deref())
        .collect();
    let specs: BTreeSet<&str> = declared.iter().map(|case| case.spec.as_str()).collect();
    let with_invariant = declared
        .iter()
        .filter(|case| case.invariant.is_some())
        .count();
    assert_eq!(
        (
            settings.len(),
            invariants.len(),
            with_invariant,
            specs.len()
        ),
        (32, 45, 61, 4)
    );
    for (kind, names) in [
        ("setting", &settings),
        ("invariant", &invariants),
        ("specification", &specs),
    ] {
        for name in names {
            assert!(
                plain.is_match(name),
                "the {kind} name {name:?} is no plain identifier"
            );
        }
    }
}

fn recorded_blob() -> String {
    let document = json::parse_unique(DOCUMENT).expect("the recorded document is JSON");
    text_of(member(
        object_of(member(object_of(&document), "recorded")),
        "blob",
    ))
    .to_owned()
}

fn refusal(text: &str, top: &Path) -> String {
    match recorded_support::read("made.json", text, top) {
        Ok(rows) => panic!("the made document reads as {} rows", rows.len()),
        Err(refusal) => {
            assert!(
                refusal.starts_with("the recorded document made.json: "),
                "{refusal}"
            );
            refusal
        }
    }
}

#[test]
fn the_reader_reads_the_recorded_document_at_the_checkout_s_top() {
    let rows = recorded_support::read(NAME, DOCUMENT, &top())
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(rows.len(), 659);
}

#[test]
fn the_reader_refuses_the_document_with_one_digit_of_its_blob_changed() {
    let blob = recorded_blob();
    let first = if blob.starts_with('0') { '1' } else { '0' };
    let changed = format!("{first}{}", &blob[1..]);
    let text = DOCUMENT.replacen(
        &format!("\"blob\": \"{blob}\""),
        &format!("\"blob\": \"{changed}\""),
        1,
    );
    assert_ne!(text, DOCUMENT);
    let refused = refusal(&text, &top());
    assert!(
        refused.ends_with(&format!(
            "{SCRIPT} was recorded as {changed}, and the tree holds {blob}"
        )),
        "{refused}"
    );
}

#[test]
fn the_reader_refuses_a_top_whose_script_is_edited() {
    let scratch = Scratch::new("tla-check-edited");
    DirBuilder::new()
        .mode(0o700)
        .create(scratch.0.join("tla"))
        .expect("the scratch tla directory is made");
    let mut bytes = fs::read(top().join(SCRIPT)).expect("the script reads");
    bytes.extend_from_slice(b"\n");
    let mut edited = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(scratch.0.join(SCRIPT))
        .expect("the copy is made");
    edited.write_all(&bytes).expect("the copy is written");
    let found = blob_id::<sha1::Sha1>(&bytes);
    let refused = refusal(DOCUMENT, &scratch.0);
    assert!(
        refused.ends_with(&format!(
            "{SCRIPT} was recorded as {}, and the tree holds {found}",
            recorded_blob()
        )),
        "{refused}"
    );
}

#[test]
fn the_reader_refuses_a_top_that_lacks_the_script() {
    let scratch = Scratch::new("tla-check-absent");
    let refused = refusal(DOCUMENT, &scratch.0);
    assert!(
        refused.contains(&format!(
            "{SCRIPT} was recorded as {}, and its read fails: ",
            recorded_blob()
        )),
        "{refused}"
    );
}

#[test]
fn the_reader_refuses_each_made_document_of_another_form() {
    let blob = recorded_blob();
    let declared = "verification/tlc/expected.json";
    let declared_id =
        blob_id::<sha1::Sha1>(&fs::read(top().join(declared)).expect("the declaration reads"));
    let head = |members: &str| format!("{{\"recorded\": {{{members}}}, \"rows\": []}}");
    let good = format!(
        "\"script\": \"{SCRIPT}\", \"blob\": \"{blob}\", \"inputs\": {{}}, \"python\": \"3.9.25\", \"command\": \"\""
    );
    let inputs = |members: &str| {
        head(&good.replace("\"inputs\": {}", &format!("\"inputs\": {{{members}}}")))
    };
    let wrong = "0".repeat(40);
    let made = [
        ("[]".to_owned(), "the text is no JSON object".to_owned()),
        ("{\"recorded\": {}, \"recorded\": {}}".to_owned(), "the text is no JSON: ".to_owned()),
        (format!("{{\"rows\": [], \"recorded\": {{{good}}}}}"), "its members are [\"rows\", \"recorded\"], not recorded and rows".to_owned()),
        (head(&good.replace(", \"command\": \"\"", "")), "recorded holds [\"script\", \"blob\", \"inputs\", \"python\"], not ".to_owned()),
        (head(&format!("{good}, \"host\": \"\"")), "recorded holds [\"script\", \"blob\", \"inputs\", \"python\", \"command\", \"host\"], not ".to_owned()),
        (head(&good.replace(SCRIPT, "tla/other.py")), "the script tla/other.py is not tla/check.py".to_owned()),
        (head(&good.replace("\"python\": \"3.9.25\"", "\"python\": 3")), "python is no text".to_owned()),
        (head(&good.replace("\"inputs\": {}", "\"inputs\": []")), "inputs is no object".to_owned()),
        (inputs("\"../x\": \"0\""), "the path ../x is no relative path under the top".to_owned()),
        (inputs(&format!("\"{declared}\": 0")), format!("the id of the input {declared} is no text")),
        (inputs(&format!("\"{declared}\": \"{wrong}\"")), format!("{declared} was recorded as {wrong}, and the tree holds {declared_id}")),
        (inputs(&format!("\"tla/absent.json\": \"{wrong}\"")), format!("tla/absent.json was recorded as {wrong}, and its read fails: ")),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": {{}}}}"), "rows is no array".to_owned()),
        ("{\"recorded\": [], \"rows\": []}".to_owned(), "recorded is no object".to_owned()),
        (head(&good.replace(&format!("\"script\": \"{SCRIPT}\""), "\"script\": 1")), "script is no text".to_owned()),
        (head(&good.replace(&format!("\"blob\": \"{blob}\""), "\"blob\": null")), "blob is no text".to_owned()),
        (head(&good.replace("\"command\": \"\"", "\"command\": []")), "command is no text".to_owned()),
        (inputs("\"/x\": \"0\""), "the path /x is no relative path under the top".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"sentence\": \"s\", \"raised\": \"E\"}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"returned\": 1}}]}}"), "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": 1, \"arguments\": [], \"returned\": 1}}]}}"),
         "row 0 is no row: ".to_owned()),
        (format!("{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"returned\": 1, \"raised\": \"E\"}}]}}"),
         "row 0 is no row: ".to_owned()),
    ];
    for (text, reason) in made {
        let refused = refusal(&text, &top());
        assert!(refused.contains(&reason), "{text}: {refused}");
    }
    for control in [
        head(&good),
        inputs(&format!("\"{declared}\": \"{declared_id}\"")),
    ] {
        let rows = recorded_support::read("made.json", &control, &top())
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        assert!(rows.is_empty());
    }
}

#[test]
fn each_case_rebuilds_from_its_fields() {
    for case in cases() {
        assert_eq!(case_of(&fields(&case)), case, "{}", case.name);
    }
}

#[test]
fn the_reader_reads_a_scratch_top_that_holds_the_script_s_recorded_bytes() {
    let scratch = Scratch::new("tla-check-copy");
    DirBuilder::new()
        .mode(0o700)
        .create(scratch.0.join("tla"))
        .expect("the scratch tla directory is made");
    let bytes = fs::read(top().join(SCRIPT)).expect("the script reads");
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(scratch.0.join(SCRIPT))
        .expect("the copy is made");
    copy.write_all(&bytes).expect("the copy is written");
    let rows = recorded_support::read(NAME, DOCUMENT, &scratch.0)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(rows.len(), 659);
}
