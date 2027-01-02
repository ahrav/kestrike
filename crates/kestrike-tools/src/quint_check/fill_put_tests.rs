//! The runner produced the reference rows for the fill and put tests.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::super::case_tests::{fields as recorded_fields, object, pairs, text, texts};
use super::super::{
    Case, CaseFields, Command, DISPATCH, Depth, forms, names_tests, recorded_tests,
};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python;

const DOCUMENT: &str = include_str!("fill_put_recorded.json");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

/// The head's `blob` is the family module `quint/fill_check.py`. The head's blob of `quint/check.py` is the
/// recording's own.
#[test]
fn the_recorded_family_files_hold_the_trees_blobs() {
    let document = json::parse_unique(DOCUMENT).unwrap();
    let head = object(object(&document).get("recorded").unwrap());
    assert_eq!(
        text(head.get("blob").unwrap()),
        crate::quint_check::sweep_tests::frozen_blob("quint/fill_check.py"),
        "quint/fill_check.py"
    );
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    assert_eq!(
        blobs
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<Vec<_>>(),
        [
            "quint/check.py",
            "quint/put_check.py",
            "quint/fill.qnt",
            "quint/put.qnt"
        ]
    );
    for (path, blob) in blobs
        .into_iter()
        .filter(|(path, _)| path != "quint/check.py")
    {
        let found = crate::quint_check::sweep_tests::source_blob(&top(), &path).unwrap();
        assert_eq!(found, blob, "{path}");
    }
}

#[test]
fn each_family_s_cases_follow_the_recorded_rows_in_order_with_their_texts_and_argv() {
    let rows = rows("cases");
    let mut generated = Vec::new();
    for (family, count) in [("fill", 24), ("put", 33)] {
        let cases = DISPATCH
            .family_cases(&forms::typecheck(family).unwrap(), None)
            .unwrap();
        // The cases a family declares beyond the recorded rows stand in the table of added cases.
        let recorded: Vec<_> = cases
            .into_iter()
            .filter(|case| !names_tests::added(&case.fields().name))
            .collect();
        assert_eq!(recorded.len(), count, "{family}");
        generated.extend(recorded);
    }
    assert_eq!(generated.len(), rows.len());
    let source = top().join("quint");
    for (case, row) in generated.iter().zip(&rows) {
        let r = object(row);
        let get = |key| r.get(key).unwrap();
        let name = &case.fields().name;
        let expected = recorded_fields(get("fields"));
        assert_eq!(object(get("fields")).len(), 16, "{name}");
        recorded_tests::departs(case.fields(), &expected).unwrap();
        assert_eq!(
            case.fields().settings.entries(),
            expected.settings.entries(),
            "{name}"
        );
        assert_eq!(
            case.fields().depth.as_ref().map(Depth::as_str),
            expected.depth.as_ref().map(Depth::as_str),
            "{name}"
        );
        let inputs = DISPATCH.inputs(case, &source).unwrap();
        let digests: Vec<_> = inputs
            .iter()
            .map(|(file, text)| (file.clone(), python::hexdigest(text.as_bytes())))
            .collect();
        assert_eq!(digests, pairs(get("inputs")), "{name}");
        assert_eq!(inputs[1].1, text(get("instance")), "{name}");
        let argv = DISPATCH
            .command(
                case,
                OsStr::new("quint"),
                Path::new("/evidence"),
                Some(9999),
                None,
            )
            .unwrap();
        let expected: Vec<OsString> = texts(get("argv")).into_iter().map(Into::into).collect();
        assert_eq!(argv, expected, "{name}");
    }
}

/// An unset `BOUND` defaults to `8` for `fill` and `10` for `put`, and a replay case gets the inputs of the
/// same case under TLC.
#[test]
fn each_family_gives_its_bound_and_the_inputs_of_a_replay() {
    let source = top().join("quint");
    for (family, bound) in [("fill", "8"), ("put", "10")] {
        let constants = DISPATCH.constants(&forms::safety(family).unwrap()).unwrap();
        assert_eq!(
            constants.entries(),
            [("BOUND".to_owned(), bound.to_owned())],
            "{family}"
        );
        let made = |command| {
            Case::try_from(CaseFields {
                family: family.into(),
                command,
                invariant: Some("safety".into()),
                ..CaseFields::new("stray")
            })
            .unwrap()
        };
        let replay = DISPATCH.inputs(&made(Command::Replay), &source).unwrap();
        let names: Vec<_> = replay.iter().map(|(file, _)| file.as_str()).collect();
        assert_eq!(names, [format!("{family}.qnt").as_str(), "case.qnt"]);
        assert_eq!(
            replay,
            DISPATCH.inputs(&made(Command::Tlc), &source).unwrap(),
            "{family}"
        );
    }
}

/// The recorder writes each byte of a made model as the code point of the same value.
fn model_bytes(model: &str) -> Vec<u8> {
    model
        .chars()
        .map(|c| u8::try_from(u32::from(c)).expect("a recorded model byte"))
        .collect()
}

#[test]
fn made_inputs_and_commands_give_the_recorded_texts_and_refusals() {
    let rows = rows("refusals");
    assert_eq!(rows.len(), 40);
    for row in &rows {
        let r = object(row);
        let get = |key| r.get(key).unwrap();
        let label = text(get("label"));
        let family = text(get("family"));
        let mut fields = recorded_fields(get("fields"));
        fields.family = family.into();
        let case = Case::try_from(fields).unwrap();
        let source = Scratch::new("fill-put-inputs");
        let model = source.0.join(format!("{family}.qnt"));
        let result = match text(get("op")) {
            "inputs" => {
                if let Value::String(_) = get("model") {
                    fs::write(&model, model_bytes(text(get("model")))).unwrap();
                }
                DISPATCH.inputs(&case, &source.0).map(|inputs| {
                    Value::Array(
                        inputs
                            .into_iter()
                            .map(|(file, text)| {
                                Value::Array(vec![
                                    Value::String(file.as_str().into()),
                                    Value::String(text.as_str().into()),
                                ])
                            })
                            .collect(),
                    )
                })
            }
            "command" => {
                let port = match get("port") {
                    Value::Null => None,
                    Value::Integer(port) => Some(port.to_string().parse().unwrap()),
                    other => panic!("a port: {other:?}"),
                };
                DISPATCH
                    .command(
                        &case,
                        OsStr::new("quint"),
                        Path::new("/evidence"),
                        port,
                        None,
                    )
                    .map(|argv| {
                        Value::Array(
                            argv.iter()
                                .map(|arg| Value::String(arg.to_str().unwrap().into()))
                                .collect(),
                        )
                    })
            }
            op => panic!("an operation: {op}"),
        };
        let refusal = result.as_ref().map_err(ToString::to_string);
        let script = text(get("result"));
        match (script, label) {
            ("ok", "temporal") => assert_eq!(
                refusal.unwrap_err(),
                format!("stray: the {family} command needs an invariant"),
                "{label}: the recorded argv holds null at the invariant"
            ),
            ("ok", _) => assert_eq!(refusal.unwrap(), get("value"), "{family}: {label}"),
            ("raises", _) => {
                let words = match text(get("raises")) {
                    "FileNotFoundError" => {
                        std::io::Error::from_raw_os_error(libc::ENOENT).to_string()
                    }
                    "UnicodeDecodeError" => "stream did not contain valid UTF-8".into(),
                    other => panic!("an exception: {other}"),
                };
                assert_eq!(
                    refusal.unwrap_err(),
                    format!("{}: {words}", model.display()),
                    "{family}: {label}"
                );
            }
            (message, _) => assert_eq!(refusal.unwrap_err(), message, "{family}: {label}"),
        }
    }
}
