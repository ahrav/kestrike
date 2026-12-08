use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, object, text};
use super::super::{DISPATCH, recorded_tests, verify_fixtures};
use super::*;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("endbind_recorded.json");
const SCRIPT: &[u8] = include_bytes!("../../../../quint/check.py");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn source() -> PathBuf {
    top().join("quint")
}
fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(SCRIPT), member).unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).get(k).unwrap()
}
fn fields(row: &Value) -> CaseFields {
    assert_eq!(object(row).len(), 16);
    super::super::case_tests::fields(row)
}
fn head(key: &str) -> Value {
    let doc = json::parse_unique(DOCUMENT).unwrap();
    get(get(&doc, "recorded"), key).clone()
}
fn recorded_argv(v: &[Value]) -> Vec<OsString> {
    v.iter().map(|s| text(s).into()).collect()
}
fn case_named(name: &str) -> Case {
    cases()
        .unwrap()
        .into_iter()
        .find(|c| c.fields().name == name)
        .unwrap()
}
fn selected(op: &str, n: usize) -> Vec<Value> {
    let all = rows("refusals");
    assert_eq!(all.len(), 16);
    let group: Vec<_> = all
        .into_iter()
        .filter(|v| text(get(v, "op")) == op)
        .collect();
    assert_eq!(group.len(), n);
    group
}
fn digests(texts: &[(String, String)], expected: &[Value]) {
    assert_eq!(texts.len(), expected.len());
    for ((file, body), pair) in texts.iter().zip(expected) {
        let [name, digest] = array(pair) else {
            panic!("an input pair")
        };
        assert_eq!(file, text(name));
        assert_eq!(hexdigest(body.as_bytes()), text(digest), "{file}");
    }
}

fn declarations(expected: &[Value], actual: &[Case]) -> bool {
    expected
        .iter()
        .map(fields)
        .filter(|f| f.name != "endbind-replay")
        .eq(actual.iter().map(|c| c.fields().clone()))
}

#[test]
fn the_cases_are_the_recorded_rows_less_the_replay_in_order() {
    let expected = rows("cases");
    assert_eq!(expected.len(), 56);
    assert_eq!(text(get(&expected[1], "name")), "endbind-replay");
    let actual = cases().unwrap();
    assert_eq!(actual.len(), 55);
    assert!(declarations(&expected, &actual));
    let mut with_replay = actual.clone();
    with_replay.insert(1, Case::try_from(fields(&expected[1])).unwrap());
    assert!(!declarations(&expected, &with_replay));
    let mut changed = expected.clone();
    let Value::Object(row) = &mut changed[20] else {
        panic!("a case row")
    };
    row.insert("extra", Value::String("changed".into()));
    assert!(!declarations(&changed, &actual));
    let mut script = SCRIPT.to_vec();
    script.push(b'\n');
    assert!(
        recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(&script), "cases")
            .unwrap_err()
            .starts_with("recorded.blob is ")
    );
}

fn compare(model: &[u8], mut notices: impl Write) {
    let dir = Scratch::new("endbind-rows");
    let ids: BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(ids.len(), 1);
    let same = blob_id::<sha1::Sha1>(model) == ids["quint/endbind.qnt"];
    assert_eq!(same, hexdigest(model) == text(&head("model_sha256")));
    let cases = cases().unwrap();
    let recorded = rows("inputs");
    assert_eq!(recorded.len(), 55);
    let written = if same {
        model.to_vec()
    } else {
        let mut targets: Vec<&str> = Vec::new();
        for (old, _) in cases.iter().flat_map(|c| &c.fields().mutations) {
            if !targets.contains(&old.as_str()) {
                targets.push(old);
            }
        }
        targets.join("\n").into_bytes()
    };
    fs::write(dir.0.join(MODEL), written).unwrap();
    for (case, input) in cases.iter().zip(&recorded) {
        let name = &case.fields().name;
        assert_eq!(name, text(get(input, "name")));
        let argv = command(
            case,
            OsStr::new("quint"),
            Path::new("/evidence"),
            Some(9999),
        );
        assert_eq!(
            argv.unwrap(),
            recorded_argv(array(get(input, "argv"))),
            "{name}"
        );
        let expected = array(get(input, "texts"));
        let actual = inputs(case, &dir.0).unwrap();
        if same {
            digests(&actual, expected);
        } else {
            digests(&actual[1..], &expected[1..]);
            assert_eq!(actual[0].0, text(&array(&expected[0])[0]));
            writeln!(notices, "{name}: skipped endbind.qnt digest").unwrap();
        }
    }
}

#[test]
fn recorded_argv_and_texts_hold_and_model_copy_digests_hold_under_the_recorded_model_alone() {
    compare(&fs::read(source().join(MODEL)).unwrap(), std::io::stderr());
    let mut notices = Vec::new();
    compare(b"other\r\n", &mut notices);
    let expected: Vec<_> = cases()
        .unwrap()
        .iter()
        .map(|c| format!("{}: skipped endbind.qnt digest", c.fields().name))
        .collect();
    assert_eq!(
        String::from_utf8(notices)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn the_declaration_is_the_recorded_one_entry_by_entry_in_order() {
    let declared = declaration().unwrap();
    assert_eq!(
        (declared.directory(), declared.key()),
        (
            "crates/kestrike/src/failover/endbind_replay_fixtures",
            "endbind"
        )
    );
    let recorded = rows("declaration");
    assert_eq!((recorded.len(), declared.traces().len()), (27, 27));
    for (trace, row) in declared.traces().iter().zip(&recorded) {
        let [name, model, metadata] = array(row) else {
            panic!("a declaration row")
        };
        let expected = Trace::new(text(name), text(model), object(metadata).clone()).unwrap();
        assert_eq!(trace, &expected, "{}", trace.name());
        assert_eq!(
            json::line(&Value::Object(trace.metadata().clone())),
            json::line(metadata)
        );
    }
}

#[test]
fn the_committed_traces_bind_to_the_model_and_the_declaration_and_a_changed_recipe_drifts() {
    let declared = declaration().unwrap();
    let directory = top().join(declared.directory());
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 27);
    verify_fixtures(&directory, &source(), declared.key(), declared.traces()).unwrap();
    let mut traces = declared.traces().to_vec();
    let (name, model) = (traces[0].name().to_owned(), traces[0].model().to_owned());
    let mut metadata = traces[0].metadata().clone();
    let Some(Value::Array(recipe)) = metadata.get_mut("recipe") else {
        panic!("a directed trace")
    };
    assert_ne!(recipe[0], recipe[1]);
    recipe.swap(0, 1);
    traces[0] = Trace::new(name.clone(), model, metadata).unwrap();
    assert_eq!(
        verify_fixtures(&directory, &source(), declared.key(), &traces)
            .unwrap_err()
            .to_string(),
        format!("{name}: fixture model, recipe or bounds drifted")
    );
}

#[test]
fn a_mutation_target_absent_or_repeated_refuses_and_a_later_target_counts_in_the_edited_model() {
    let mut refused = Vec::new();
    for row in selected("mutation", 6) {
        let dir = Scratch::new("endbind-mutation");
        fs::write(dir.0.join(MODEL), text(get(&row, "model"))).unwrap();
        let case = Case::try_from(fields(get(&row, "fields"))).unwrap();
        let got = inputs(&case, &dir.0);
        match text(get(&row, "result")) {
            "ok" => digests(&got.unwrap(), array(get(&row, "output"))),
            reason => {
                assert_eq!(got.unwrap_err().to_string(), reason);
                refused.push(text(get(&row, "model")).to_owned());
            }
        }
    }
    assert_eq!(refused, ["", "a a", "ab"]);
}

#[test]
fn an_unset_bound_or_root_takes_its_constant() {
    for row in selected("settings", 4) {
        let case = Case::try_from(fields(get(&row, "fields"))).unwrap();
        let [pair] = array(get(&row, "output")) else {
            panic!("one instance text")
        };
        let [name, body] = array(pair) else {
            panic!("an input pair")
        };
        let got = inputs(&case, &source()).unwrap();
        assert_eq!(
            (got[1].0.as_str(), got[1].1.as_str()),
            (text(name), text(body))
        );
    }
}

#[test]
fn an_unset_port_is_an_endpoint_and_an_unset_invariant_refuses() {
    let mut seen = Vec::new();
    let argv = |case: &Case| command(case, OsStr::new("quint"), Path::new("/evidence"), None);
    for row in selected("command", 4) {
        let case = Case::try_from(fields(get(&row, "fields"))).unwrap();
        assert_eq!(text(get(&row, "result")), "ok");
        let output = array(get(&row, "output"));
        if let Some(difference) = object(&row).get("difference") {
            assert_eq!(text(difference), "no invariant");
            let (last, given) = output.split_last().unwrap();
            assert_eq!(last, &Value::Null);
            let mut valid = case.fields().clone();
            valid.invariant = Some("safety".into());
            valid.temporal = None;
            let control = argv(&Case::try_from(valid).unwrap()).unwrap();
            assert_eq!(control[..given.len()], recorded_argv(given));
            assert_eq!(control.len(), output.len());
            assert_eq!(
                argv(&case).unwrap_err().to_string(),
                "stray: a verify names an invariant"
            );
        } else {
            assert_eq!(argv(&case).unwrap(), recorded_argv(output));
        }
        seen.push(case.fields().command);
    }
    assert_eq!(
        seen,
        [Command::Tlc, Command::Simulate, Command::Tlc, Command::Tlc]
    );
}

#[test]
fn the_recorded_replay_row_has_no_command_and_the_dispatch_knows_no_endbind() {
    let row = rows("cases")
        .into_iter()
        .find(|r| text(get(r, "name")) == "endbind-replay")
        .unwrap();
    let replay = Case::try_from(fields(&row)).unwrap();
    assert_eq!(
        command(
            &replay,
            OsStr::new("quint"),
            Path::new("/evidence"),
            Some(9999)
        )
        .unwrap_err()
        .to_string(),
        "endbind-replay: the endbind replay has no declared command"
    );
    let typecheck = case_named("endbind-typecheck");
    assert_eq!(inputs(&typecheck, &source()).unwrap().len(), 2);
    assert_eq!(
        DISPATCH
            .inputs(&typecheck, &source())
            .unwrap_err()
            .to_string(),
        "endbind-typecheck: unknown family endbind"
    );
}

#[test]
fn a_missing_or_undecodable_model_names_its_path() {
    let typecheck = case_named("endbind-typecheck");
    let mut seen = Vec::new();
    for row in selected("read", 2) {
        let dir = Scratch::new("endbind-unreadable");
        let path = dir.0.join(MODEL);
        assert_eq!(text(get(&row, "difference")), "file read error");
        let state = text(get(&row, "state"));
        match (state, text(get(&row, "result"))) {
            ("missing", "FileNotFoundError") => (),
            ("invalid", "UnicodeDecodeError") => fs::write(&path, [0xff]).unwrap(),
            pair => panic!("unknown read result {pair:?}"),
        }
        let refusal = inputs(&typecheck, &dir.0).unwrap_err().to_string();
        assert!(
            refusal.starts_with(&format!("{}: ", path.display())),
            "{refusal}"
        );
        fs::copy(source().join(MODEL), &path).unwrap();
        assert_eq!(inputs(&typecheck, &dir.0).unwrap().len(), 2);
        seen.push(state.to_owned());
    }
    assert_eq!(seen, ["missing", "invalid"]);
}
