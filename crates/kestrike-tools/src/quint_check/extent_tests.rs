//! Each family's cases, texts and commands equal the rows recorded from its Python module, and the
//! recorded blob IDs of that module and of the family's model must match the working-tree files.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, fields as recorded_fields, object, text, texts};
use super::super::recorded_tests;
use super::super::{Case, DISPATCH, InputTexts, forms};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("extent_recorded.json");
const REFUSAL_CONTROLS: &[&str] = &[
    "target absent",
    "target once",
    "target twice",
    "ordered mutations",
    "later target twice",
    "bound override",
    "default bound",
    "missing model",
    "model not UTF-8",
    "normalize before mutation",
    "ordinary replay",
    "module ignores extra setting",
    "typecheck argv",
    "empty invariant argv",
    "missing invariant argv",
];
const WITNESS_CONTROLS: &[&str] = &[
    "empty",
    "one declaration",
    "Unicode and layout",
    "repeated declarations",
];

fn control_ids(rows: &[Value], expected: &[&str]) {
    let ids: Vec<_> = rows
        .iter()
        .map(|row| text(get(object(row), "control")))
        .collect();
    assert_eq!(ids, expected);
}

fn declared(fields: &Value) -> Case {
    assert!(
        recorded_tests::sixteen_fields(fields),
        "a case row holds exactly sixteen fields"
    );
    Case::try_from(recorded_fields(fields)).unwrap()
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub(in super::super) fn source() -> PathBuf {
    top().join("quint")
}

fn member(family: &str, document: &str, name: &str) -> Vec<Value> {
    let read = |path: &str| fs::read(top().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let pairs = recorded_tests::blobs(document).unwrap();
    let paths: Vec<&str> = pairs.iter().map(|(path, _)| path.as_str()).collect();
    let model = format!("quint/{family}.qnt");
    assert_eq!(paths, ["quint/check.py", &model]);
    let parsed = json::parse_unique(document).unwrap();
    let head = object(get(object(&parsed), "recorded"));
    let module = format!("quint/{family}_check.py");
    let held = [
        (&module, text(get(head, "blob"))),
        (&model, pairs[1].1.as_str()),
    ];
    for (path, id) in held {
        assert_eq!(blob_id::<sha1::Sha1>(&read(path)), id, "{path}");
    }
    recorded_tests::rows(document, name).unwrap()
}

fn words(argv: Vec<std::ffi::OsString>) -> Vec<String> {
    argv.into_iter()
        .map(|word| word.into_string().expect("an argv of UTF-8 words"))
        .collect()
}

fn get<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds {key}"))
}

fn same_texts(found: &InputTexts, row: &Object) {
    let recorded = array(get(row, "inputs"));
    assert_eq!(found.len(), recorded.len(), "{row:?}");
    for ((name, content), pair) in found.iter().zip(recorded) {
        let [file, digest] = array(pair) else {
            panic!("expected a name and a digest: {pair:?}")
        };
        assert_eq!(name, text(file));
        assert_eq!(
            crate::python::hexdigest(content.as_bytes()),
            text(digest),
            "{name}"
        );
    }
    let instance = found.iter().find(|(name, _)| name == "case.qnt");
    assert_eq!(
        instance.map(|(_, t)| t.as_str()),
        Some(text(get(row, "case")))
    );
}

pub(in super::super) fn cases_follow(family: &str, document: &str, count: usize, bound: &str) {
    let rows = member(family, document, "cases");
    let generated: Vec<Case> = DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .filter(|case| case.fields().family == family)
        .collect();
    assert_eq!((generated.len(), rows.len()), (count, count));
    for (case, row) in generated.iter().zip(&rows) {
        let row = object(row);
        assert_eq!(case, &declared(get(row, "fields")));
        let constants = DISPATCH.constants(case).unwrap();
        let settings = case.fields().settings.entries();
        let set = settings.iter().find(|(key, _)| key == "BOUND");
        let wanted = set.map_or(bound, |(_, value)| value);
        assert_eq!(
            constants.entries(),
            [("BOUND".to_owned(), wanted.to_owned())]
        );
        same_texts(&DISPATCH.inputs(case, &source()).unwrap(), row);
        let quint = OsStr::new("quint");
        let argv = DISPATCH.command(case, quint, Path::new("/evidence"), Some(9999), None);
        assert_eq!(
            words(argv.unwrap()),
            texts(get(row, "argv")),
            "{}",
            case.fields().name
        );
    }
}

pub(in super::super) fn refusals_follow(family: &str, document: &str) {
    refusal_rows(family, &member(family, document, "refusals"));
}

fn refusal_rows(family: &str, rows: &[Value]) {
    control_ids(rows, REFUSAL_CONTROLS);
    let model = format!("{family}.qnt");
    let missing = Scratch::new("family-missing-model");
    let undecoded = Scratch::new("family-undecoded-model");
    fs::write(undecoded.0.join(&model), [0xff]).unwrap();
    let returns = Scratch::new("family-carriage-returns");
    fs::write(returns.0.join(&model), "first\r\nsecond\rthird\n").unwrap();
    for row in rows {
        let row = object(row);
        let mut fields = recorded_fields(get(row, "fields"));
        fields.family = family.into();
        let case = Case::try_from(fields).unwrap();
        let result = text(get(row, "result"));
        let difference = row.get("difference").map(text);
        let source = match difference {
            Some("missing model") => missing.0.clone(),
            Some("model not UTF-8") => undecoded.0.clone(),
            Some("line ends") => returns.0.clone(),
            _ => source(),
        };
        match (text(get(row, "op")), difference) {
            ("inputs", Some("missing model" | "model not UTF-8")) => {
                let refusal = DISPATCH.inputs(&case, &source).unwrap_err().to_string();
                let cause = match result {
                    "FileNotFoundError" => "No such file or directory",
                    "UnicodeDecodeError" => "stream did not contain valid UTF-8",
                    other => panic!("unexpected exception {other}"),
                };
                let path = source.join(&model);
                assert!(
                    refusal.starts_with(&format!("{}: ", path.display()))
                        && refusal.contains(cause),
                    "{refusal}"
                );
            }
            (op @ ("inputs" | "module inputs"), None | Some("line ends")) => {
                let found = if op == "inputs" {
                    DISPATCH.inputs(&case, &source)
                } else {
                    (DISPATCH.family_checks(&case).unwrap().inputs)(&case, &source)
                };
                match found {
                    Ok(found) => {
                        assert_eq!(result, "ok", "{row:?}");
                        same_texts(&found, row);
                    }
                    Err(refusal) => assert_eq!(refusal.to_string(), result),
                }
            }
            ("command", difference) => {
                let quint = OsStr::new("quint");
                let argv = DISPATCH.command(&case, quint, Path::new("/evidence"), None, None);
                if difference == Some("no invariant") {
                    assert_eq!(array(get(row, "argv")).last(), Some(&Value::Null));
                    assert_eq!(
                        argv.unwrap_err().to_string(),
                        format!("stray: the {family} command needs an invariant")
                    );
                } else {
                    assert_eq!(words(argv.unwrap()), texts(get(row, "argv")));
                }
            }
            other => panic!("unexpected row {other:?}"),
        }
    }
}

pub(in super::super) fn witnesses_follow(family: &str, document: &str) {
    let rows = member(family, document, "witnesses");
    control_ids(&rows, WITNESS_CONTROLS);
    let any = forms::safety(family).unwrap();
    assert_eq!(
        DISPATCH.family_cases(&any, None).unwrap_err().to_string(),
        format!("{family}: the cases need the model's text")
    );
    for row in &rows {
        let row = object(row);
        let model = Some(text(get(row, "model")));
        let names: Vec<String> = DISPATCH
            .family_cases(&any, model)
            .unwrap()
            .into_iter()
            .map(|case| case.fields().name.clone())
            .collect();
        assert_eq!(names, texts(get(row, "names")));
    }
}

#[test]
fn a_defaulted_case_field_and_replaced_controls_fail_the_replay() {
    let probes = [
        ("extent", DOCUMENT),
        ("pool", include_str!("pool_recorded.json")),
        ("visit", include_str!("visit_recorded.json")),
    ];
    for (family, document) in probes {
        let cases = member(family, document, "cases");
        let fields = get(object(&cases[0]), "fields");
        let _ = declared(fields);
        let mut short = object(fields).clone();
        assert_eq!(short.remove("deadline"), Some(Value::Null));
        assert!(std::panic::catch_unwind(|| declared(&Value::Object(short))).is_err());

        let mut refusals = member(family, document, "refusals");
        refusal_rows(family, &refusals);
        let Value::Object(first) = &mut refusals[0] else {
            unreachable!()
        };
        first.insert("result", Value::String("stray: another refusal".into()));
        assert!(std::panic::catch_unwind(|| refusal_rows(family, &refusals)).is_err());
        refusals[0] = refusals[1].clone();
        assert!(std::panic::catch_unwind(|| refusal_rows(family, &refusals)).is_err());
    }
    for (family, document) in probes[..2].iter().copied() {
        let mut rows = member(family, document, "witnesses");
        control_ids(&rows, WITNESS_CONTROLS);
        rows[2] = rows[1].clone();
        assert!(std::panic::catch_unwind(|| control_ids(&rows, WITNESS_CONTROLS)).is_err());
    }
}

#[test]
fn the_extent_cases_texts_and_commands_are_the_recorded_rows() {
    cases_follow("extent", DOCUMENT, 29, "15");
}

#[test]
fn the_extent_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("extent", DOCUMENT);
}

#[test]
fn the_extent_witnesses_of_made_models_are_the_recorded_names() {
    witnesses_follow("extent", DOCUMENT);
}
