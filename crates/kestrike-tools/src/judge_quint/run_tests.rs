//! The cases replay the rows of `run_recorded.json`, each with the function, the arguments and the
//! returned value or the refusal the script gave, and hold the library's function to every row. A
//! row's `difference` names the one way the library's result may differ from the script's.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use sha1::Sha1;

use super::run::{
    HOST_RUN, Run, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
use crate::genmc::refusal::{Code, Refusal};
use crate::json::{self, Object, Value};
use crate::python;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RULES: [&str; 11] = [
    "artifact", "calendar", "each", "kind", "members", "minting", "name", "none", "offset",
    "producer", "window",
];

const FUNCTIONS: [&str; 8] = [
    "check_start",
    "host_run_name",
    "minted",
    "named_run",
    "producer_path",
    "run_record",
    "shard_name",
    "shard_run",
];

static DOCUMENT: LazyLock<Object> =
    LazyLock::new(
        || match json::parse_unique(include_str!("run_recorded.json")) {
            Ok(Value::Object(document)) => document,
            other => panic!("the recorded document is no JSON object: {other:?}"),
        },
    );

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

fn string(value: &Value) -> &str {
    text(value)
        .to_str()
        .expect("a recorded text of scalar values")
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("an integer of i64"),
        other => panic!("{other:?} is no integer"),
    }
}

fn present(value: &Value) -> Option<&Text> {
    match value {
        Value::Null => None,
        value => Some(text(value)),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn ruled(rule: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| string(get(row, "rule")) == rule)
        .collect();
    assert!(!found.is_empty(), "no row holds the rule {rule}");
    found
}

/// Calls [`shard_run`] with the row's recorded `run`.
fn run_of(variables: &Value) -> Run {
    let variables = object(variables);
    let value = |key| variables.get(key).and_then(present);
    shard_run(
        value("GITHUB_RUN_ID"),
        value("GITHUB_RUN_ATTEMPT"),
        value(HOST_RUN),
    )
    .expect("a recorded run is one the rules admit")
}

/// Returns the script's run dictionary: `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` for a GitHub run,
/// or `HOST_RUN` alone for a host run.
fn run_value(run: &Run) -> Value {
    let mut members = Object::new();
    match (run.github(), run.host()) {
        (Some((id, attempt)), None) => {
            members.insert("GITHUB_RUN_ID", Value::String(id.into()));
            members.insert("GITHUB_RUN_ATTEMPT", Value::String(attempt.into()));
        }
        (None, Some(host)) => members.insert(HOST_RUN, Value::String(host.name().into())),
        other => panic!("a run is of one kind: {other:?}"),
    }
    Value::Object(members)
}

fn seconds(second: Option<i64>) -> Value {
    second.map_or(Value::Null, |second| {
        Value::Integer(
            json::Integer::from_digits(second < 0, &second.unsigned_abs().to_string())
                .expect("the digits of an i64"),
        )
    })
}

/// Returns the library result for the row's function and arguments. Checks that
/// [`python::equal`] of [`named_run`]'s result and the row's run record is the row's `equal`, and
/// that [`minted`] of each minted name is the row's `minted`.
fn replay(row: &Object) -> Result<Value, Refusal> {
    let arguments = object(get(row, "arguments"));
    let argument = |key| get(arguments, key);
    let function = string(get(row, "function"));
    match function {
        "shard_run" => {
            let value = |key| present(argument(key));
            let run = shard_run(
                value("GITHUB_RUN_ID"),
                value("GITHUB_RUN_ATTEMPT"),
                value(HOST_RUN),
            )?;
            Ok(run_value(&run))
        }
        "minted" => Ok(seconds(minted(text(argument("name"))))),
        "check_start" => {
            let run = shard_run(None, None, Some(text(argument("name"))))
                .expect("a recorded name is a host run's name");
            let shard = usize::try_from(integer(argument("shard"))).expect("a shard index");
            let host = run.host().expect("a host run");
            check_start(shard, argument("date"), host).map(|()| Value::Null)
        }
        "producer_path" => producer_path(argument("value")).map(Value::String),
        "run_record" => Ok(run_record(&run_of(argument("run")))),
        "shard_name" => {
            let index = usize::try_from(integer(argument("index"))).expect("a shard index");
            Ok(Value::String(
                shard_name(index, &run_of(argument("run"))).into(),
            ))
        }
        "named_run" => {
            let named = named_run(object(argument("record")));
            let equals = object(get(row, "equals"));
            let recorded = run_record(&run_of(get(equals, "run")));
            let equal = Value::Bool(python::equal(&named, &recorded));
            assert_eq!(&equal, get(equals, "equal"), "{named:?} {recorded:?}");
            Ok(named)
        }
        "host_run_name" => {
            let random = string(argument("random"));
            let bytes: Vec<u8> = (0..random.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&random[at..at + 2], 16).expect("a hexadecimal byte"))
                .collect();
            let random = <[u8; 4]>::try_from(bytes).expect("four random bytes");
            let name = host_run_name(integer(argument("second")), random);
            if let Some(name) = &name {
                assert_eq!(
                    &seconds(minted(&name.as_str().into())),
                    get(row, "minted"),
                    "{name}"
                );
            }
            Ok(name.map_or(Value::Null, |name| Value::String(name.into())))
        }
        other => panic!("no function {other}"),
    }
}

/// Checks `replay(row)` against the script's recorded result. For `unassigned`, `held` replaces
/// the recorded `\u0378` escape with U+0378 before comparing the refusal's reason; for
/// `surrogate`, it compares the reason with the recorded sentence's `Display`, which writes a lone
/// surrogate as `\udXXX`; for `unpadded-year`, the row records a name with fewer than four year
/// digits and `replay` returns `Value::Null`.
fn held(row: &Object) {
    let difference = match get(row, "difference") {
        Value::Null => None,
        value => Some(string(value)),
    };
    let label = json::line(&Value::Object(row.clone()));
    match (replay(row), get(row, "raised")) {
        (Ok(found), Value::Null) => {
            let returned = get(row, "returned");
            if difference == Some("unpadded-year") {
                let name = text(returned);
                assert!(
                    name.len() < "host-YYYYMMDDTHHMMSSZ-XXXXXXXX".len(),
                    "{label}"
                );
                assert_eq!(minted(name), None, "{label}");
                assert_eq!(found, Value::Null, "{label}");
            } else {
                assert_eq!(difference, None, "{label}");
                assert_eq!(&found, returned, "{label}");
            }
        }
        (Err(refusal), Value::Object(raised)) => {
            assert_eq!(string(get(raised, "class")), "Refusal", "{label}");
            assert_eq!(refusal.code(), Code::ToolFailure, "{label}");
            assert_eq!(
                i64::from(refusal.code().exit()),
                integer(get(raised, "code")),
                "{label}"
            );
            assert_eq!(
                refusal.completion(),
                string(get(raised, "completion")),
                "{label}"
            );
            let sentence = text(get(raised, "sentence"));
            let expected = match difference {
                None => sentence
                    .to_str()
                    .expect("a sentence of scalar values")
                    .to_owned(),
                Some("unassigned") => string(get(raised, "sentence")).replace("\\u0378", "\u{378}"),
                Some("surrogate") => {
                    assert!(refusal.reason().contains("04\\ud80018:24"), "{label}");
                    sentence.to_string()
                }
                Some(other) => panic!("no difference {other}: {label}"),
            };
            assert_eq!(refusal.reason(), expected, "{label}");
        }
        (found, _) => panic!("{found:?} differs from the script's result: {label}"),
    }
}

fn holds(rule: &str) {
    for row in ruled(rule) {
        held(row);
    }
}

#[test]
fn each_kind_of_run_is_read_from_its_own_variables() {
    holds("kind");
}

#[test]
fn an_environment_that_names_no_run_is_refused_with_both_ways_to_name_one() {
    holds("none");
}

#[test]
fn an_environment_that_names_a_run_of_each_kind_is_refused() {
    holds("each");
}

#[test]
fn a_value_of_another_form_in_the_host_variable_is_no_host_runs_name() {
    holds("name");
}

#[test]
fn a_name_or_a_start_at_the_calendars_ends_is_held_as_the_script_holds_it() {
    holds("calendar");
}

#[test]
fn a_host_shard_started_outside_the_window_its_runs_name_opens_is_refused() {
    holds("window");
}

#[test]
fn a_host_shard_whose_results_state_no_start_with_an_offset_is_refused() {
    holds("offset");
}

#[test]
fn a_shards_artifact_is_named_for_its_index_and_its_run() {
    holds("artifact");
}

#[test]
fn a_producer_path_is_a_normalized_absolute_text() {
    holds("producer");
}

#[test]
fn a_records_run_members_are_read_and_written_as_the_script_does() {
    holds("members");
}

#[test]
fn a_host_runs_name_is_minted_from_its_second_and_four_random_bytes() {
    holds("minting");
}

/// Every row names one of the rules and functions the cases replay, so each row is held by one
/// case, and each function has a row.
#[test]
fn every_row_names_a_rule_and_a_function_the_cases_hold() {
    let mut rules = Vec::new();
    let mut functions = Vec::new();
    for row in rows() {
        let label = json::line(&Value::Object(row.clone()));
        let rule = string(get(row, "rule"));
        assert!(RULES.contains(&rule), "{label}");
        rules.push(rule);
        let function = string(get(row, "function"));
        assert!(FUNCTIONS.contains(&function), "{label}");
        functions.push(function);
    }
    for named in [&mut rules, &mut functions] {
        named.sort_unstable();
        named.dedup();
    }
    assert_eq!(rules, RULES);
    assert_eq!(functions, FUNCTIONS);
}

/// A second of year 10000, which no clock the script reads can give, names no host run.
#[test]
fn a_second_past_the_calendar_names_no_host_run() {
    let first_of_10000 = 253_402_300_800;
    assert!(host_run_name(first_of_10000 - 1, [0; 4]).is_some());
    assert_eq!(host_run_name(first_of_10000, [0; 4]), None);
}

/// Each `*_recorded.json` file names the script's blob in `recorded.blobs`. When
/// `scripts/judge-quint.py` exists, the test fails if its blob ID differs from a recorded ID.
#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = match fs::read(manifest.join("../../scripts/judge-quint.py")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("scripts/judge-quint.py: {error}"),
    };
    let blob = blob_id::<Sha1>(&script);
    let directory = manifest.join("src/judge_quint");
    let mut names: Vec<String> = fs::read_dir(&directory)
        .expect("the module's directory lists")
        .map(|entry| entry.expect("the module's directory lists").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.ends_with("_recorded.json"))
        .collect();
    names.sort();
    assert!(
        names.iter().any(|name| name == "run_recorded.json"),
        "{names:?}"
    );
    for name in names {
        let content = fs::read_to_string(directory.join(&name)).expect("a recorded document reads");
        let Ok(Value::Object(document)) = json::parse_unique(&content) else {
            panic!("{name} is no JSON object");
        };
        let blobs = object(get(object(get(&document, "recorded")), "blobs"));
        assert_eq!(string(get(blobs, "scripts/judge-quint.py")), blob, "{name}");
    }
}
