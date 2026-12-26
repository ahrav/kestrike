//! The cases replay the rows of `run_recorded.json`, each with the function, the arguments and the
//! returned value or the refusal the script gave, and hold the library's function to every row. A
//! row's `difference` names the one way the library's result may differ from the script's.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::run::{
    CI_RUN, HOST_CLOCK_SLACK_MINUTES, HOST_RUN, Run, RunKind, SHARD_DEADLINE_MINUTES, SHARD_INPUTS,
    SHARDS, check_start, host_run_name, minted, named_run, producer_path, run_record, shard_name,
    shard_run,
};
use crate::genmc::refusal::{Code, Refusal};
use crate::json::{self, Object, Value};
use crate::python;
use crate::text::Text;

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

const RECORDED: &str = include_str!("run_recorded.json");

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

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
    match run.kind() {
        RunKind::Github { id, attempt } => {
            members.insert("GITHUB_RUN_ID", Value::String(id.into()));
            members.insert("GITHUB_RUN_ATTEMPT", Value::String(attempt.into()));
        }
        RunKind::Host(host) => members.insert(HOST_RUN, Value::String(host.name().into())),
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
            let RunKind::Host(host) = run.kind() else {
                panic!("a host run: {run:?}");
            };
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

macro_rules! rule_cases {
    ($($rule:literal => $case:ident,)*) => {
        const RULES: &[&str] = &[$($rule),*];
        $(
            #[test]
            fn $case() {
                holds($rule);
            }
        )*
    };
}

rule_cases! {
    "artifact" => a_shards_artifact_is_named_for_its_index_and_its_run,
    "calendar" => a_name_whose_window_leaves_the_calendar_is_no_host_runs_name,
    "ci" => a_host_runs_name_in_a_ci_variable_is_refused,
    "each" => an_environment_that_names_a_run_of_each_kind_is_refused,
    "kind" => each_kind_of_run_is_read_from_its_own_variables,
    "members" => a_records_run_members_are_read_and_written_as_the_script_does,
    "minting" => a_host_runs_name_is_minted_from_its_second_and_four_random_bytes,
    "name" => a_value_of_another_form_in_the_host_variable_is_refused,
    "none" => an_environment_that_names_no_run_is_refused_with_both_ways_to_name_one,
    "offset" => a_host_shard_whose_results_state_no_start_with_an_offset_is_refused,
    "producer" => a_producer_path_is_a_normalized_absolute_text,
    "window" => a_host_shard_started_outside_the_window_its_runs_name_opens_is_refused,
}

#[test]
fn each_constant_holds_the_scripts_value() {
    let constants = object(get(&DOCUMENT, "constants"));
    let texts = |key| {
        array(get(constants, key))
            .iter()
            .map(string)
            .collect::<Vec<_>>()
    };
    let shards: Vec<usize> = array(get(constants, "SHARDS"))
        .iter()
        .map(|index| usize::try_from(integer(index)).expect("a shard index"))
        .collect();
    assert_eq!(shards, SHARDS);
    assert_eq!(texts("SHARD_INPUTS"), SHARD_INPUTS);
    assert_eq!(texts("CI_RUN"), CI_RUN);
    assert_eq!(string(get(constants, "HOST_RUN")), HOST_RUN);
    assert_eq!(
        integer(get(constants, "SHARD_DEADLINE_MINUTES")),
        SHARD_DEADLINE_MINUTES
    );
    assert_eq!(
        integer(get(constants, "HOST_CLOCK_SLACK_MINUTES")),
        HOST_CLOCK_SLACK_MINUTES
    );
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

/// `derive_recorded.json` names `BEFORE_WRITER` for `scripts/judge-quint.py` because the script at
/// `BLOB` lists the files of `WRITER` under its own checkout, which Git refuses beside the scratch
/// checkouts the derive recorder judges.
#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    const BLOB: &str = "e3587bee08aafa337d0784ca114dd9bfb4770ab1";
    const BEFORE_WRITER: &str = "a8146c45a0b67fafc84893ae8436b2342a7c36ad";
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let blob = BLOB;
    let directory = manifest.join("src/judge_quint");
    let mut names: Vec<OsString> = fs::read_dir(&directory)
        .expect("the module's directory lists")
        .map(|entry| entry.expect("the module's directory lists").file_name())
        .filter(|name| name.as_encoded_bytes().ends_with(b"_recorded.json"))
        .collect();
    names.sort();
    assert!(
        names
            .iter()
            .any(|name| name.as_os_str() == "run_recorded.json"),
        "{names:?}"
    );
    for name in names {
        let content = fs::read_to_string(directory.join(&name)).expect("a recorded document reads");
        if name.as_os_str() == "run_recorded.json" {
            assert!(
                content == RECORDED,
                "{name:?} differs from the replayed rows"
            );
        }
        let Ok(Value::Object(document)) = json::parse_unique(&content) else {
            panic!("{name:?} is no JSON object");
        };
        let recorded = object(get(&document, "recorded"));
        if name.as_os_str() == "view_recorded.json" {
            assert_eq!(content, include_str!("view_recorded.json"));
            let fields = [
                ("command", "python3 -I -B $VIEW $RUNNER"),
                ("commit", "89124748728a9a149164b043544583082d89f2f3"),
                ("python", "3.9.25"),
                ("runner", "8747df080ea10438b2836b802fe1524cc37038d0"),
                ("view_commit", "867c8bccc34964364258aaed343d2fd87c462c80"),
            ];
            // Beside the five fields of its recording, the head holds `over`, which names the overlay and the
            // models whose rows were taken from it, `again`, which names the later tree the tenure model's rows
            // were taken from, and `note`.
            assert_eq!(recorded.len(), fields.len() + 3);
            for (field, expected) in fields {
                assert_eq!(string(get(recorded, field)), expected, "{field}");
            }
            let note = string(get(recorded, "note"));
            let top = manifest.join("../..");
            for model in ["quint/loss.qnt", "quint/watchdog.qnt"] {
                let read = super::read_below(&top, Path::new(model)).expect("the model reads");
                let blob = crate::red_green::tree::blob_id::<sha1::Sha1>(read.bytes());
                let stands = format!("{model} stands at blob {blob}");
                assert!(note.contains(&stands), "the note lacks: {stands}");
            }
            let over = object(get(recorded, "over"));
            assert_eq!(
                string(get(over, "commit")),
                "0bfaba22bc25f1423b80b7ae1a0d2228402707c0"
            );
            let paths: Vec<&str> = array(get(over, "paths")).iter().map(string).collect();
            assert_eq!(
                paths,
                [
                    "quint/join_check.py",
                    "quint/joins.qnt",
                    "quint/preserve.qnt",
                    "quint/preserve_check.py",
                    "quint/suffix.qnt",
                    "quint/suffix_check.py",
                    "quint/watermark.qnt",
                    "quint/watermark_check.py",
                ]
            );
            let agains = again_entries(recorded).expect("the view's again reads");
            let pinned: Vec<(&str, &str, &str)> = agains
                .iter()
                .map(|again| (again.commit, again.model.0, again.model.1))
                .collect();
            assert_eq!(
                pinned,
                [
                    (
                        "9671f133a47067208f6a1879ca34694a5e5331bc",
                        "quint/tenure.qnt",
                        "156bbca6eff8d7cedf521074eda7944e7e3c55e9"
                    ),
                    (
                        "adf1d3f59a897969daa8a6bac12b4e9b50b29685",
                        "quint/standbys.qnt",
                        "16063ac3d8ff1daa81f2ab6072fab0c02e29d501"
                    ),
                    (
                        "cd4e44e2d8b1786bf9450c9b70c043bdaf3df4cc",
                        "quint/coverage.qnt",
                        "bb9b647756a73583ee5f1beaa872c23664553d81"
                    ),
                ]
            );
            continue;
        }
        let blobs = object(get(recorded, "blobs"));
        let wanted = if name.as_os_str() == "derive_recorded.json" {
            BEFORE_WRITER
        } else {
            blob
        };
        assert_eq!(
            string(get(blobs, "scripts/judge-quint.py")),
            wanted,
            "{name:?}"
        );
    }
}

struct ViewAgain<'a> {
    commit: &'a str,
    model: (&'a str, &'a str),
}

fn again_entries(recorded: &Object) -> Result<Vec<ViewAgain<'_>>, String> {
    let Some(Value::Array(entries)) = recorded.get("again") else {
        return Err("the view's again is no list".into());
    };
    if entries.is_empty() {
        return Err("the view's again lists no entry".into());
    }
    let members = ["blobs", "changed", "command", "commit", "paths", "rows"];
    let mut read = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let Value::Object(entry) = entry else {
            return Err(format!("again[{at}] is no object"));
        };
        let keys: Vec<Option<&str>> = entry.iter().map(|(key, _)| key.to_str()).collect();
        if !keys
            .iter()
            .copied()
            .eq(members.iter().map(|member| Some(*member)))
        {
            return Err(format!("again[{at}] holds other members than its six"));
        }
        let Some(Value::String(commit)) = entry.get("commit") else {
            return Err(format!("again[{at}].commit is no text"));
        };
        let Some(Value::Object(blobs)) = entry.get("blobs") else {
            return Err(format!("again[{at}].blobs is no object"));
        };
        let Some(Value::Array(paths)) = entry.get("paths") else {
            return Err(format!("again[{at}].paths is no list"));
        };
        let [(path, Value::String(blob))] = blobs.iter().collect::<Vec<_>>()[..] else {
            return Err(format!("again[{at}].blobs names other than one model"));
        };
        let (Some(path), Some(blob)) = (path.to_str(), blob.to_str()) else {
            return Err(format!("again[{at}].blobs holds no text"));
        };
        if !paths
            .iter()
            .any(|listed| matches!(listed, Value::String(listed) if listed.to_str() == Some(path)))
        {
            return Err(format!(
                "again[{at}] names {path}, which again[{at}].paths does not list"
            ));
        }
        let commit = (commit.to_str()).ok_or(format!("again[{at}].commit holds no text"))?;
        if read
            .iter()
            .any(|earlier: &ViewAgain<'_>| earlier.model.0 == path)
        {
            return Err(format!(
                "again[{at}] names {path}, which an earlier entry of again names"
            ));
        }
        read.push(ViewAgain {
            commit,
            model: (path, blob),
        });
    }
    Ok(read)
}

#[test]
fn the_view_s_again_reads_as_a_list_of_three_entries_and_refuses_another_form() {
    let Ok(Value::Object(document)) = json::parse_unique(include_str!("view_recorded.json")) else {
        panic!("the view recording is no JSON object");
    };
    let recorded = object(get(&document, "recorded"));
    let agains = again_entries(recorded).expect("the view's again reads");
    assert_eq!(agains.len(), 3);
    let refused = |change: &dyn Fn(&mut Object)| {
        let mut head = recorded.clone();
        change(&mut head);
        again_entries(&head).err()
    };
    let Some(Value::Array(entries)) = recorded.get("again") else {
        panic!("the view's again is no list");
    };
    let (first, second) = (entries[0].clone(), entries[1].clone());
    assert_eq!(
        refused(&|head| head.insert("again", first.clone())),
        Some("the view's again is no list".into())
    );
    assert_eq!(
        refused(&|head| head.insert("again", Value::Array(Vec::new()))),
        Some("the view's again lists no entry".into())
    );
    assert_eq!(
        refused(&|head| head.insert(
            "again",
            Value::Array(vec![first.clone(), second.clone(), second.clone()])
        )),
        Some("again[2] names quint/standbys.qnt, which an earlier entry of again names".into())
    );
    let mut moved = second.clone();
    if let Value::Object(entry) = &mut moved {
        entry.insert("paths", Value::Array(Vec::new()));
    }
    assert_eq!(
        refused(&|head| head.insert("again", Value::Array(vec![first.clone(), moved.clone()]))),
        Some("again[1] names quint/standbys.qnt, which again[1].paths does not list".into())
    );
}
