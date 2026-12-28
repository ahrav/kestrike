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
        let mut cases = DISPATCH
            .family_cases(&forms::typecheck(family).unwrap(), None)
            .unwrap();
        cases.retain(|case| !names_tests::added(&case.fields().name));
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

/// One row for each put case of `added_cases.json`, in that document's order: the case, a recorded case
/// with the same argv, and SHA-256 digests for `put.qnt`, `case.qnt` and the case's mutations (hashed as
/// concatenated `old\0new\0` pairs).
#[rustfmt::skip]
const ADDED: [[&str; 5]; 8] = [
    ["put-reach-witnessHeaderTerminalFirst", "put-reach-witnessPublished",
     "914f26014796d23de1c2ffbf3f442ea2ff07ec9abaa5cd98078c50ae38b71590",
     "c8fd6aec4fd3b5234917c2c71a36b60512f58d6488b3f4226ef4aee3c38ac4fb",
     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
    ["put-reach-witnessHeaderAtCheck", "put-reach-witnessPublished",
     "914f26014796d23de1c2ffbf3f442ea2ff07ec9abaa5cd98078c50ae38b71590",
     "a19111b3c33b148a97dcb9e196f42aef2639a69093fc6d35bb7d42e490560e76",
     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
    ["put-reach-witnessRefutedDraining", "put-reach-witnessPublished",
     "914f26014796d23de1c2ffbf3f442ea2ff07ec9abaa5cd98078c50ae38b71590",
     "d1ace5096be0b2fe6a5d52c478fc45e6ed1481e38d51eba5518bd88bc71c9aa9",
     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
    ["put-reach-witnessRefutedBehindWritten", "put-reach-witnessPublished",
     "914f26014796d23de1c2ffbf3f442ea2ff07ec9abaa5cd98078c50ae38b71590",
     "d9b9550de09f87e8ea490ebfdc9a45bacf4acdf660b0939e432382854d9665f0",
     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
    ["put-mutant-HeaderLast-check-owed", "put-mutant-HeaderLast",
     "b9e47a05b37b081f42808c788cdb3a8dd43ffa226409de51ac57a950b05dbbd5",
     "f05ae022ddde76f3254789b03687a5c8a718e59bde1341e7e47a539f4a7a7040",
     "953c39ba25e11eec17e1308ec972fe28d078562c4dc17b9511b69d052f5beab0"],
    ["put-mutant-PublishedComplete-check-owed", "put-mutant-PublishedComplete-missing-range",
     "b9e47a05b37b081f42808c788cdb3a8dd43ffa226409de51ac57a950b05dbbd5",
     "f47e4784f050aae2066ace02b18344c8e8f306573ddd0bca870282d51456e4b8",
     "953c39ba25e11eec17e1308ec972fe28d078562c4dc17b9511b69d052f5beab0"],
    ["put-mutant-PublishedComplete-refuted", "put-mutant-PublishedComplete-missing-range",
     "11591d17b1dd865ae2f0cb31f55ef9c73431d8ee61884a0513a0af0cdd92b8da",
     "cc6b227d86638605fe31b349693284187ca4734e74cdf5bbce3c74333e7b973d",
     "054e889e6788e74c0a2da829b0c3f1818b64650bb395a127e476fc725a0c8c5d"],
    ["put-mutant-WriteCustody-refuted", "put-mutant-WriteCustody",
     "dc9d7eb95fcdd9871f94ffdd6f3f7a307427ed2ad6dc2624547c027f375f336c",
     "fd293c52196fa823d99df3f9227247cd6b263ce6fbc2bdeb0c248a5ee94046ca",
     "9be02f8aa819c2eba968a97130d77cec5c660797136b4fb9e4349c9652f06383"],
];

#[test]
fn each_added_put_case_shares_a_recorded_argv_and_renders_the_input_texts_of_its_row() {
    let listed = names_tests::ADDED.iter();
    let listed: Vec<&str> = listed
        .filter(|case| case.family == "put")
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed, ADDED.map(|row| row[0]));
    let rows = rows("cases");
    let cases = DISPATCH
        .family_cases(&forms::typecheck("put").unwrap(), None)
        .unwrap();
    let source = top().join("quint");
    for [name, recorded, copy, instance, mutations] in ADDED {
        let named =
            |row: &&Value| recorded_fields(object(row).get("fields").unwrap()).name == recorded;
        let row = object(rows.iter().find(named).expect(recorded));
        let argv: Vec<OsString> = texts(row.get("argv").unwrap())
            .into_iter()
            .map(Into::into)
            .collect();
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let pairs = case.fields().mutations.iter();
        let pairs: String = pairs.map(|(old, new)| format!("{old}\0{new}\0")).collect();
        assert_eq!(python::hexdigest(pairs.as_bytes()), mutations, "{name}");
        let inputs = DISPATCH.inputs(case, &source).unwrap();
        let digests: Vec<_> = inputs
            .iter()
            .map(|(file, text)| (file.clone(), python::hexdigest(text.as_bytes())))
            .collect();
        let wanted = [("put.qnt", copy), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        assert_eq!(digests, wanted, "{name}");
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
