//! The runner produced the reference rows for the fill and put tests.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::super::case_tests::{fields as recorded_fields, object, pairs, text, texts};
use super::super::{Case, CaseFields, Command, DISPATCH, Depth, forms, recorded_tests};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("fill_put_recorded.json");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

#[test]
fn the_recording_names_its_family_sources_and_binds_the_models() {
    let document = json::parse_unique(DOCUMENT).unwrap();
    let head = object(object(&document).get("recorded").unwrap());
    assert_eq!(
        text(head.get("commit").unwrap()),
        "464c2b09b4d1a08c309a6caaca27a1132e5fa599"
    );
    assert_eq!(text(head.get("python").unwrap()), "3.9.25");
    assert_eq!(
        text(head.get("blob").unwrap()),
        "e705e6baaf41f2e6004aa75fce3b9218d76b4e93",
        "the recorded fill family source"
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
    let [(_, runner_blob), (_, put_blob), models @ ..] = blobs.as_slice() else {
        unreachable!("the four recording sources are asserted above")
    };
    assert_eq!(runner_blob, "8747df080ea10438b2836b802fe1524cc37038d0");
    assert_eq!(
        put_blob, "264aa4b9bf274499f13fa032c37e3c29c5600710",
        "the recorded put family source"
    );
    for (path, blob) in models {
        let bytes = fs::read(top().join(path)).unwrap();
        assert_eq!(&blob_id::<sha1::Sha1>(&bytes), blob, "{path}");
    }
}

#[test]
fn each_family_gives_the_recorded_cases_in_order_with_their_texts_and_argv() {
    let rows = rows("cases");
    let mut generated = Vec::new();
    for (family, count) in [("fill", 24), ("put", 33)] {
        let cases = DISPATCH
            .family_cases(&forms::typecheck(family).unwrap(), None)
            .unwrap();
        assert_eq!(cases.len(), count, "{family}");
        generated.extend(cases);
    }
    assert_eq!(generated.len(), rows.len());
    let source = top().join("quint");
    for (case, row) in generated.iter().zip(&rows) {
        let r = object(row);
        let get = |key| r.get(key).unwrap();
        let name = &case.fields().name;
        let expected = recorded_fields(get("fields"));
        assert_eq!(object(get("fields")).len(), 16, "{name}");
        assert_eq!(case.fields(), &expected, "{name}");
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
    verify_refusals(&rows("refusals"));
}

#[test]
fn a_changed_or_missing_refusal_fails_the_replay() {
    let cases = rows("refusals");
    verify_refusals(&cases);
    for family in ["fill", "put"] {
        let mut changed = cases.clone();
        let at = changed
            .iter()
            .position(|row| {
                let row = object(row);
                text(row.get("family").unwrap()) == family
                    && text(row.get("label").unwrap()) == "mutation target absent"
            })
            .unwrap();
        let Value::Object(row) = &mut changed[at] else {
            unreachable!()
        };
        assert_eq!(
            text(row.get("result").unwrap()),
            "stray: mutation target is not unique"
        );
        row.insert("result", Value::String("stray: another refusal".into()));
        assert!(
            std::panic::catch_unwind(|| verify_refusals(&changed)).is_err(),
            "{family}"
        );
        changed.remove(at);
        assert!(
            std::panic::catch_unwind(|| verify_refusals(&changed)).is_err(),
            "{family}"
        );
    }
}

fn verify_refusals(rows: &[Value]) {
    assert_eq!(rows.len(), 40);
    let mut seen = BTreeSet::new();
    for row in rows {
        let r = object(row);
        let get = |key| r.get(key).unwrap();
        let label = text(get("label"));
        let family = text(get("family"));
        assert!(seen.insert((family, label)), "{family}: duplicate {label}");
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
                format!("stray: the {family} command checks an invariant, and the case names none"),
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
