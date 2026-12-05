use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::{Case, cases, completes, exit_status, killing, violation};
use crate::classes;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;
use crate::tla_check::recorded_support::{self, Raised, Row, SCRIPT};
use crate::tla_check::{Error, device, identity, lifecycle, recovery};

const NAME: &str = "case_recorded.json";
const DOCUMENT: &str = include_str!("case_recorded.json");

fn recorded() -> Vec<Row> {
    recorded_support::rows(NAME, DOCUMENT)
}

fn top() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn strings(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| string(item)).collect())
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, string)
}

fn fields(case: &Case) -> Vec<(&'static str, Value)> {
    let mut settings = Object::new();
    for (name, value) in &case.settings {
        settings.insert(name.as_str(), string(value));
    }
    let mutation = case
        .mutation
        .as_ref()
        .map_or(Value::Null, |(anchor, replacement)| {
            Value::Array(vec![string(anchor), string(replacement)])
        });
    vec![
        ("name", string(&case.name)),
        ("base", string(&case.base)),
        ("module", string(&case.module)),
        ("target", string(&case.target)),
        ("coverage", strings(&case.coverage)),
        ("settings", Value::Object(settings)),
        ("spec", string(&case.spec)),
        ("invariant", optional(case.invariant.as_deref())),
        ("extra", string(&case.extra)),
        ("symmetry", Value::Bool(case.symmetry)),
        ("expected", string(&case.expected)),
        ("mutation", mutation),
        ("ends", strings(&case.ends)),
        ("liveness", Value::Bool(case.liveness)),
        ("tier", string(&case.tier)),
    ]
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {}", json::line(other)),
    }
}

/// `named` selects the case named by `arguments[0]`. An optional object in `arguments[1]` may clear
/// `mutation` with null, set `expected` to a string, or do both.
fn named(arguments: &[Value]) -> Case {
    let name = text(&arguments[0]);
    let mut case = cases()
        .into_iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("no case is named {name}"));
    if let Some(Value::Object(replaced)) = arguments.get(1) {
        for (field, value) in replaced.iter() {
            match (field.to_str(), value) {
                (Some("mutation"), Value::Null) => case.mutation = None,
                (Some("expected"), value) => text(value).clone_into(&mut case.expected),
                _ => panic!("a row replaces {field} with {}", json::line(value)),
            }
        }
    }
    case
}

fn raised(error: &Error) -> Raised {
    let (class, sentence) = match error {
        Error::Refused(sentence) => ("ValueError", Some(sentence.to_string())),
        Error::Os { .. } => ("OSError", None),
        Error::Type(_) => ("TypeError", None),
        Error::NoStatus(_) => ("StopIteration", None),
        Error::Pattern(_) => ("error", None),
    };
    Raised {
        class: class.to_owned(),
        sentence,
    }
}

/// `replay` asserts that `call` gives each row of `function` its recorded value or raised class and
/// sentence, and returns the count of those rows.
fn replay(function: &str, call: impl Fn(&[Value]) -> Result<Value, Error>) -> usize {
    let rows: Vec<Row> = recorded()
        .into_iter()
        .filter(|row| row.function == function)
        .collect();
    for row in &rows {
        let found = call(&row.arguments).map_err(|error| raised(&error));
        assert_eq!(
            found,
            row.result,
            "{function} of {} differs from its row",
            json::line(&Value::Array(row.arguments.clone()))
        );
    }
    rows.len()
}

#[test]
fn every_row_names_one_of_the_five_recorded_functions() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
    let expected = ["cases", "completes", "exit_status", "killing", "violation"];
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
        let Ok(Value::Object(returned)) = &row.result else {
            panic!("row {index} returns no object: {:?}", row.result);
        };
        let held: Vec<(&str, &Value)> = returned
            .iter()
            .map(|(key, value)| (key.to_str().expect("a field name is UTF-8"), value))
            .collect();
        let made = fields(case);
        assert_eq!(
            held.len(),
            made.len(),
            "{}: the row holds {} fields",
            case.name,
            held.len()
        );
        for ((field, value), (recorded_field, recorded_value)) in made.iter().zip(&held) {
            assert_eq!(
                field, recorded_field,
                "{}: the fields stand in another order",
                case.name
            );
            assert_eq!(
                value, *recorded_value,
                "{}: the first field that differs is {field}",
                case.name
            );
        }
    }
}

#[test]
fn exit_status_gives_each_recorded_status() {
    let count = replay("exit_status", |arguments| {
        exit_status(text(&arguments[0]))
            .map(|status| Value::Integer(Integer::from(u64::from(status))))
    });
    assert_eq!(count, 125);
}

#[test]
fn completes_gives_each_recorded_answer() {
    let count = replay("completes", |arguments| {
        completes(&named(arguments)).map(Value::Bool)
    });
    assert_eq!(count, 179);
}

#[test]
fn killing_gives_each_recorded_property_or_sentence() {
    let count = replay("killing", |arguments| {
        killing(&named(arguments)).map(|found| optional(found.as_deref()))
    });
    assert_eq!(count, 179);
}

#[test]
fn violation_gives_the_recorded_outcome() {
    let count = replay("violation", |arguments| {
        Ok(string(&violation(text(&arguments[0]))))
    });
    assert_eq!(count, 1);
}

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the declaration lacks {key}"))
}

fn as_object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {}", json::line(other)),
    }
}

#[test]
fn the_declaration_lists_every_runner_case_in_one_profile() {
    let path = top().join("verification/tlc/expected.json");
    let read =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration =
        json::parse_unique(&read).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration = as_object(&declaration);
    let declared = cases();
    let mut names: Vec<&str> = declared.iter().map(|case| case.name.as_str()).collect();
    names.sort_unstable();
    let mut listed: Vec<&str> = Vec::new();
    for (_, tier) in as_object(member(declaration, "profiles")).iter() {
        let Value::Array(tier) = tier else {
            panic!("a profile is no list: {}", json::line(tier));
        };
        listed.extend(tier.iter().map(text));
    }
    listed.sort_unstable();
    assert_eq!(names, listed);
    assert_eq!(
        names.iter().collect::<BTreeSet<_>>().len(),
        names.len(),
        "a name stands twice"
    );
    let entries = as_object(member(declaration, "cases"));
    let mut keys: Vec<&str> = entries
        .iter()
        .map(|(key, _)| key.to_str().expect("a case name is UTF-8"))
        .collect();
    keys.sort_unstable();
    assert_eq!(names, keys);
    for case in &declared {
        let entry = as_object(member(entries, &case.name));
        assert_eq!(
            text(member(entry, "outcome")),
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
    assert_eq!((settings.len(), invariants.len(), specs.len()), (32, 45, 4));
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
    text(member(
        as_object(member(as_object(&document), "recorded")),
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
    let rows =
        recorded_support::read(NAME, DOCUMENT, top()).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(rows.len(), 645);
}

#[test]
fn the_reader_refuses_the_document_with_one_digit_of_its_blob_changed() {
    let blob = recorded_blob();
    let changed: String = blob
        .chars()
        .enumerate()
        .map(|(at, digit)| {
            if at == 0 {
                if digit == '0' { '1' } else { '0' }
            } else {
                digit
            }
        })
        .collect();
    let text = DOCUMENT.replacen(
        &format!("\"blob\": \"{blob}\""),
        &format!("\"blob\": \"{changed}\""),
        1,
    );
    assert_ne!(text, DOCUMENT);
    let refused = refusal(&text, top());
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
    let found = crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes);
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
    let head = |members: &str| format!("{{\"recorded\": {{{members}}}, \"rows\": []}}");
    let good = format!(
        "\"script\": \"{SCRIPT}\", \"blob\": \"{blob}\", \"inputs\": {{}}, \"python\": \"3.9.25\", \"command\": \"\""
    );
    let made = [
        ("[]".to_owned(), "the text is no JSON object"),
        (
            "{\"recorded\": {}, \"recorded\": {}}".to_owned(),
            "the text is no JSON: ",
        ),
        (
            format!("{{\"rows\": [], \"recorded\": {{{good}}}}}"),
            "its members are [\"rows\", \"recorded\"], not recorded and rows",
        ),
        (
            head(&good.replace(", \"command\": \"\"", "")),
            "recorded holds [\"script\", \"blob\", \"inputs\", \"python\"], not ",
        ),
        (
            head(&format!("{good}, \"host\": \"\"")),
            "recorded holds [\"script\", \"blob\", \"inputs\", \"python\", \"command\", \"host\"], not ",
        ),
        (
            head(&good.replace(SCRIPT, "tla/other.py")),
            "the script tla/other.py is not tla/check.py",
        ),
        (
            head(&good.replace("\"inputs\": {}", "\"inputs\": {\"../x\": \"0\"}")),
            "the path ../x is no relative path under the top",
        ),
        (
            format!(
                "{{\"recorded\": {{{good}}}, \"rows\": [{{\"function\": \"f\", \"arguments\": [], \"returned\": 1, \"raised\": \"E\"}}]}}"
            ),
            "row 0 is no row: ",
        ),
    ];
    for (text, reason) in made {
        let refused = refusal(&text, top());
        assert!(refused.contains(reason), "{text}: {refused}");
    }
    let rows = recorded_support::read("made.json", &head(&good), top()).expect("the control reads");
    assert!(rows.is_empty());
}
