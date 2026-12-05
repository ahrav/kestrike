//! These tests compare session cases, input texts, and argv with rows recorded from the runner.
//!
//! The tests check reach-case rows, simulation argv, and digests of `session.qnt` copies only when
//! `quint/session.qnt` matches its recorded SHA-256 digest. On a mismatch, `recorded_model` prints the
//! model path, computed digest, and recorded digest entry.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::recorded_tests::{SESSION, items, made, refusal, refusals, row, rows, text};
use super::session::{apply_mutations, bind_replay};
use super::{Case, Fields, Loaded, constants, inputs};
use crate::json::Value;
use crate::python::hexdigest;

pub(super) fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

/// `recorded_model` is whether `path` has the digest the session document records for it.
fn recorded_model(path: &str) -> bool {
    let Some(Value::Object(models)) = SESSION.head.get("models") else {
        panic!("the head names its models");
    };
    let found = hexdigest(&fs::read(source().join("..").join(path)).expect("the model reads"));
    let held = models.get(path).map(text);
    if held.as_deref() != Some(found.as_str()) {
        println!("{path} digests to {found}, recorded {held:?}: its rows are passed over");
        return false;
    }
    true
}

pub(super) fn words(argv: &[OsString]) -> Vec<Value> {
    argv.iter()
        .map(|word| Value::String(word.to_str().expect("a word is UTF-8").into()))
        .collect()
}

fn loaded() -> Loaded {
    Loaded::load(&source()).expect("the models read")
}

fn argv(loaded: &Loaded, case: &Case, port: Option<u16>) -> Result<Vec<Value>, super::Error> {
    loaded
        .command(case, OsStr::new("quint"), Path::new("/evidence"), port)
        .map(|argv| words(&argv))
}

#[test]
fn the_session_cases_equal_their_rows_and_the_reach_rows_while_the_model_has_its_digest() {
    let cases = loaded().cases_of("session").expect("the session's cases");
    let held = recorded_model("quint/session.qnt");
    let recorded: Vec<Fields> = rows(&SESSION, "cases").iter().map(row).collect();
    assert_eq!(recorded.len(), 43);
    let reach = |fields: &Fields| fields.name.starts_with("reach-");
    let some: Vec<&Fields> = cases
        .iter()
        .map(Case::fields)
        .filter(|f| held || !reach(f))
        .collect();
    let rows: Vec<&Fields> = recorded.iter().filter(|f| held || !reach(f)).collect();
    assert_eq!(some, rows);
    if held {
        assert_eq!(cases.iter().filter(|case| reach(case.fields())).count(), 29);
    }
}

#[test]
fn the_session_argv_and_texts_equal_their_rows_and_the_model_copies_while_the_model_has_its_digest()
{
    let loaded = loaded();
    let cases = loaded.cases_of("session").expect("the session's cases");
    let session = recorded_model("quint/session.qnt");
    let replay = recorded_model("quint/replay.qnt");
    let mut held = 0;
    for row in rows(&SESSION, "inputs") {
        let [name, recorded_argv, recorded_texts] = items(row) else {
            panic!("{row:?} is no input row");
        };
        let Some(case) = cases.iter().find(|case| case.name == text(name)) else {
            assert!(!session, "{name:?} has a case");
            continue;
        };
        if session || case.command != super::Command::Simulate {
            let found = argv(&loaded, case, Some(9999)).expect("the case has an argv");
            assert_eq!(&Value::Array(found), recorded_argv, "{}", case.name);
        }
        let texts = inputs(case, &source()).expect("the case has its texts");
        for ((name, text_of), pair) in texts.iter().zip(items(recorded_texts)) {
            let [recorded_name, digest] = items(pair) else {
                panic!("{pair:?} is no text row");
            };
            assert_eq!(name, &text(recorded_name));
            let model_copy = name == "session.qnt";
            if (model_copy && !session) || (name == "replay.qnt" && !replay) {
                continue;
            }
            assert_eq!(
                hexdigest(text_of.as_bytes()),
                text(digest),
                "{}: {name}",
                case.name
            );
            held += 1;
        }
    }
    assert!(held >= 43, "{held} texts held");
}

/// The runner writes U+0378, which Unicode 13.0 leaves unassigned, as `\u0378` in a `repr`, and the
/// library writes it as it is.
pub(super) fn unassigned_as_is(sentence: String) -> String {
    sentence.replace("\\u0378", "\u{378}")
}

#[test]
fn each_mutation_row_gives_the_recorded_text_or_sentence() {
    let rows = refusals("mutation");
    assert_eq!(rows.len(), 9);
    for (label, input, outcome) in rows {
        let [mutations, given] = items(input) else {
            panic!("{input:?} is no mutation input");
        };
        let case = Case::new(Fields {
            invariant: Some("safety".to_owned()),
            mutations: super::recorded_tests::pairs(mutations),
            ..Fields::named("stray")
        })
        .expect("the case stands");
        let found = apply_mutations(&case, text(given));
        match refusal(outcome) {
            Some(sentence) => {
                assert_eq!(found.map_err(|e| e.to_string()), Err(sentence), "{label}")
            }
            None => assert_eq!(found.ok(), Some(text(outcome)), "{label}"),
        }
    }
}

#[test]
fn each_replay_row_gives_the_recorded_binding_or_sentence() {
    let rows = refusals("replay");
    assert_eq!(rows.len(), 9);
    for (label, input, outcome) in rows {
        let given = text(input);
        let found = bind_replay(&given).map_err(|e| e.to_string());
        match refusal(outcome) {
            Some(sentence) => assert_eq!(found, Err(sentence), "{label}"),
            None => {
                assert_eq!(found, Ok(()), "{label}");
                let Value::Object(ok) = outcome else {
                    panic!("{outcome:?} is no binding");
                };
                assert_eq!(ok.get("ok").map(text), Some(hexdigest(given.as_bytes())));
            }
        }
    }
}
#[test]
fn each_inputs_row_gives_the_recorded_texts_or_sentence() {
    let rows = refusals("inputs");
    assert_eq!(rows.len(), 10);
    let session = recorded_model("quint/session.qnt");
    for (label, input, outcome) in rows {
        let case = Case::new(made(input)).expect("the case stands");
        let found = inputs(&case, &source()).map_err(|e| e.to_string());
        match refusal(outcome) {
            Some(sentence) => assert_eq!(found, Err(unassigned_as_is(sentence)), "{label}"),
            None if session => {
                let digests: Vec<Value> = found
                    .expect("the case has its texts")
                    .iter()
                    .map(|(name, text)| {
                        Value::Array(vec![
                            Value::String(name.as_str().into()),
                            Value::String(hexdigest(text.as_bytes()).into()),
                        ])
                    })
                    .collect();
                assert_eq!(&Value::Array(digests), outcome, "{label}");
            }
            None => println!("{label}: the texts of the model's copy are passed over"),
        }
    }
}

/// The runner ends at a simulation without an invariant, whose argv holds `None`, and writes the endpoint
/// `127.0.0.1:None` for a `tlc` case without a port; `argv` returns an error for both cases.
#[test]
fn each_session_argv_row_gives_the_recorded_argv_or_sentence_and_no_argv_at_an_end() {
    let loaded = loaded();
    let rows = refusals("session-command");
    assert_eq!(rows.len(), 5);
    let session = recorded_model("quint/session.qnt");
    for (label, input, outcome) in rows {
        let [fields, port] = items(input) else {
            panic!("{input:?} is no argv input");
        };
        let case = Case::new(made(fields)).expect("the case stands");
        let port = (*port != Value::Null).then_some(9999);
        let found = argv(&loaded, &case, port).map_err(|e| e.to_string());
        match (label.as_str(), refusal(outcome)) {
            ("simulate-without-invariant", _) => {
                assert!(items(outcome).contains(&Value::Null));
                assert_eq!(
                    found,
                    Err("stray: a simulate case names no invariant for its argv".to_owned())
                );
            }
            ("tlc-without-port", _) => {
                assert!(items(outcome).contains(&Value::String("127.0.0.1:None".into())));
                assert_eq!(
                    found,
                    Err("stray: a tlc case names no port for its argv".to_owned())
                );
            }
            (_, Some(sentence)) => assert_eq!(found, Err(sentence), "{label}"),
            ("simulate-empty-invariant", None) if !session => {}
            (_, None) => assert_eq!(found.map(Value::Array).as_ref(), Ok(outcome), "{label}"),
        }
    }
}

#[test]
fn each_constants_row_gives_the_recorded_constants_or_sentence() {
    let rows = refusals("constants");
    assert_eq!(rows.len(), 2);
    for (label, input, outcome) in rows {
        let case = Case::new(made(input)).expect("the case stands");
        let found = constants(&case).map_err(|e| e.to_string());
        match refusal(outcome) {
            Some(sentence) => assert_eq!(found, Err(sentence), "{label}"),
            None => assert_eq!(found, Ok(super::recorded_tests::pairs(outcome)), "{label}"),
        }
    }
}

/// Every case family requires a [`Loaded`] model. When `session.qnt` is missing, `Loaded::load` returns
/// `Error::Read` with the expected `session.qnt` path and `ErrorKind::NotFound`.
#[test]
fn a_missing_model_gives_no_case_and_names_the_file() {
    assert!(Loaded::load(&source()).is_ok());
    let empty = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/quint_check");
    match Loaded::load(&empty) {
        Err(super::Error::Read { path, error }) => {
            assert_eq!(path, empty.join("session.qnt"));
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("a directory without the model loads"),
    }
}

#[test]
fn a_model_that_is_no_utf8_text_is_an_error_that_names_the_file() {
    let path = Path::new("quint/session.qnt");
    assert_eq!(
        super::decode(path, b"a\r\nb\rc".to_vec()).ok().as_deref(),
        Some("a\nb\nc")
    );
    match super::decode(path, vec![b'a', 0xff]) {
        Err(super::Error::Read { path: named, error }) => {
            assert_eq!(named, path);
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        }
        other => panic!("{other:?}"),
    }
}
