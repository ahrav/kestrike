//! `view_recorded.json` defines the expected `NativeView` behavior for six cases and nine verdicts and the expected properties for 47 models.

use std::path::{Path, PathBuf};

use super::properties;
use super::result::RunnerView;
use super::view::NativeView;
use crate::genmc::refusal::Error;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected object")
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("expected array")
    };
    items
}

fn string(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected text")
    };
    text.to_str().unwrap()
}

fn doc() -> Value {
    json::parse_unique(include_str!("view_recorded.json")).unwrap()
}

#[test]
fn the_native_view_matches_recorded_commands_inputs_constants_and_verdicts() {
    let doc = doc();
    let doc = object(&doc);
    let view = NativeView::load(&top()).unwrap();
    let constants = object(doc.get("constants").unwrap());
    assert_eq!(
        json::line_sorted(view.runner_constants()),
        json::line_sorted(constants.get("CONSTANTS").unwrap())
    );
    assert_eq!(
        constants.get("REPLAY_TRACES"),
        Some(&Value::Integer(Integer::from(view.replay_traces())))
    );
    assert_eq!(string(constants.get("SAMPLES").unwrap()), view.samples());
    for (name, returned) in [
        ("REPLAY_ACTIONS", view.replay_actions().unwrap()),
        ("WITNESSES", view.witnesses().unwrap()),
    ] {
        let expected: Vec<_> = array(constants.get(name).unwrap())
            .iter()
            .map(string)
            .collect();
        assert_eq!(returned, expected, "{name}");
    }
    let rows = array(doc.get("cases").unwrap());
    assert_eq!(rows.len(), 6);
    let mut verdicts = 0;
    for row in rows {
        let row = object(row);
        let name = string(row.get("name").unwrap());
        let case = view
            .cases()
            .expect("the frozen roster loads")
            .iter()
            .find(|case| case.fields().name == name)
            .unwrap();
        let port = match row.get("port").unwrap() {
            Value::Null => None,
            Value::Integer(port) => Some(port.to_string().parse().unwrap()),
            other => panic!("unexpected port: {other:?}"),
        };
        let args = view
            .command(
                case,
                Path::new("/q/quint"),
                Path::new(&format!("/out/{name}")),
                port,
            )
            .unwrap();
        assert_eq!(
            Value::Array(args.into_iter().map(Value::String).collect()),
            *row.get("argv").unwrap(),
            "{name}"
        );
        let inputs = view
            .inputs(case)
            .unwrap()
            .into_iter()
            .map(|(name, text)| {
                Value::Array(vec![
                    Value::String(name.into()),
                    Value::String(hexdigest(text.as_bytes()).into()),
                ])
            })
            .collect();
        assert_eq!(Value::Array(inputs), *row.get("inputs").unwrap(), "{name}");
        let (member, stated) = view.stated(case).unwrap();
        let recorded = row.get(member);
        let recorded = recorded.unwrap_or_else(|| panic!("{name}: the row holds no {member}"));
        assert_eq!(
            json::line_sorted(&Value::Object(stated)),
            json::line_sorted(recorded),
            "{name}"
        );
        assert_eq!(
            Value::Bool(view.replays(case).unwrap()),
            *row.get("replays").unwrap(),
            "{name}"
        );
        for verdict in array(row.get("verdicts").unwrap()) {
            verdicts += 1;
            let verdict = object(verdict);
            let Value::Integer(code) = verdict.get("exit").unwrap() else {
                panic!("expected integer")
            };
            let got = view.judge(case, string(verdict.get("log").unwrap()), code);
            if let Some(expected) = verdict.get("returned") {
                assert_eq!(
                    json::line_sorted(&Value::Object(got.unwrap())),
                    json::line_sorted(expected),
                    "{name}"
                );
            } else {
                let raised = object(verdict.get("raised").unwrap());
                assert_eq!(string(raised.get("kind").unwrap()), "RuntimeError");
                assert!(
                    matches!(got, Err(Error::Runtime(ref sentence)) if sentence == string(raised.get("sentence").unwrap())),
                    "{name}: {got:?}"
                );
            }
        }
    }
    assert_eq!(verdicts, 9);
}

#[test]
fn the_native_properties_match_all_recorded_models() {
    let doc = doc();
    let rows = object(object(&doc).get("properties").unwrap());
    assert_eq!(rows.len(), 47);
    for (model, expected) in rows.iter() {
        let model = model.to_str().unwrap();
        assert_eq!(
            json::line_sorted(&properties::read(&top(), &|_| true, model).unwrap()),
            json::line_sorted(expected),
            "{model}"
        );
    }
}

fn made_view(words: &str, witnesses: usize) -> (Scratch, PathBuf, NativeView) {
    let scratch = Scratch::new("judge-quint-view");
    let quint = scratch.0.join("quint");
    std::fs::create_dir(&quint).unwrap();
    let path = quint.join("session.qnt");
    let declared = "  val witnessA =\n".repeat(witnesses);
    let model = format!("  action step = any {{\n{words}  }}\n{declared}");
    std::fs::write(&path, model).unwrap();
    let view = NativeView::load(&scratch.0).unwrap();
    (scratch, path, view)
}

fn sentence(copied: Result<Vec<String>, Error>) -> Result<usize, String> {
    match copied {
        Ok(names) => Ok(names.len()),
        Err(Error::Os(error)) => {
            let class = (error.kind(), error.raw_os_error());
            assert_eq!(class, (std::io::ErrorKind::OutOfMemory, None));
            Err(error.to_string())
        }
        Err(other) => panic!("another class: {other:?}"),
    }
}

#[test]
fn the_view_reports_a_refused_reservation_for_its_copy_of_a_list_or_of_a_name() {
    let names = 4000;
    let (_scratch, path, view) = made_view(&"a\n".repeat(names - 1), names);
    assert_eq!(sentence(view.replay_actions()), Ok(names));
    assert_eq!(sentence(view.witnesses()), Ok(names));
    let refused = |path: &Path, what: &str| {
        let path = path.display();
        Err(format!("{path}: out of memory for the model's {what}"))
    };
    let list = names * size_of::<String>();
    let copied = crate::heap::limited(list / 2, || (view.replay_actions(), view.witnesses()));
    assert_eq!(sentence(copied.0), refused(&path, "actions"));
    assert_eq!(sentence(copied.1), refused(&path, "witnesses"));
    let long = 1 << 16;
    let (_scratch, path, view) = made_view(&format!("{}\n", "a".repeat(long)), 0);
    assert_eq!(sentence(view.replay_actions()), Ok(2));
    let copied = crate::heap::limited(long / 2, || view.replay_actions());
    assert_eq!(sentence(copied), refused(&path, "actions"));
    let unworded = crate::heap::limited(0, || view.replay_actions());
    assert_eq!(sentence(unworded), Err("out of memory".to_owned()));
}
