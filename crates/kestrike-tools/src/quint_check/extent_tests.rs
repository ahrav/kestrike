//! Each family's cases, texts and commands follow the rows recorded from its Python module: a directed reach
//! twin whose frozen row holds a null trace declares its recipe's length plus one, and every other field and
//! row equals the recording. The recorded blob IDs of that module and of the family's model must match the
//! working-tree files.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, fields as recorded_fields, object, text, texts};
use super::super::recorded_tests;
use super::super::{Case, DISPATCH, InputTexts, forms};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("extent_recorded.json");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub(in super::super) fn source() -> PathBuf {
    top().join("quint")
}

fn member(family: &str, document: &str, name: &str) -> Vec<Value> {
    let read = |path: &str| crate::quint_check::sweep_tests::source_blob(&top(), path).unwrap();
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
        assert_eq!(read(path), id, "{path}");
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
        let frozen = get(row, "fields");
        assert!(
            recorded_tests::sixteen_fields(frozen),
            "{}: the frozen row holds other members than the sixteen fields",
            case.fields().name
        );
        recorded_tests::departs(case.fields(), &recorded_fields(frozen)).unwrap();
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
    let rows = member(family, document, "refusals");
    assert_eq!(rows.len(), 15);
    let model = format!("{family}.qnt");
    let missing = Scratch::new("family-missing-model");
    let undecoded = Scratch::new("family-undecoded-model");
    fs::write(undecoded.0.join(&model), [0xff]).unwrap();
    let returns = Scratch::new("family-carriage-returns");
    fs::write(returns.0.join(&model), "first\r\nsecond\rthird\n").unwrap();
    for row in &rows {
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
    assert_eq!(rows.len(), 3);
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
fn the_extent_cases_texts_and_commands_follow_the_recorded_rows() {
    cases_follow("extent", DOCUMENT, 29, "15");
}

/// Frozen rows require all sixteen fields, including `trace` when its value is null.
#[test]
fn a_frozen_row_without_its_trace_member_is_refused_where_the_recorded_null_passes() {
    let Value::Object(mut document) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("the recording is an object")
    };
    let Some(Value::Array(rows)) = document.get_mut("cases") else {
        panic!("the recording holds its case rows")
    };
    let twin = "extent-run-bestFit-reached";
    let fields = rows
        .iter_mut()
        .find_map(|row| match row {
            Value::Object(row) => match row.get_mut("fields") {
                Some(Value::Object(fields)) if text(get(fields, "name")) == twin => Some(fields),
                _ => None,
            },
            _ => None,
        })
        .expect("the recording holds the twin's row");
    assert_eq!(fields.remove("trace"), Some(Value::Null));
    let without = json::text(&Value::Object(document));
    let refused = std::panic::catch_unwind(|| cases_follow("extent", &without, 29, "15"))
        .expect_err("the row holds fifteen of the sixteen fields");
    assert_eq!(
        refused.downcast_ref::<String>().map(String::as_str),
        Some(
            "extent-run-bestFit-reached: the frozen row holds other members than the sixteen fields"
        )
    );
}

#[test]
fn the_extent_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("extent", DOCUMENT);
}

#[test]
fn the_extent_witnesses_of_made_models_are_the_recorded_names() {
    witnesses_follow("extent", DOCUMENT);
}
