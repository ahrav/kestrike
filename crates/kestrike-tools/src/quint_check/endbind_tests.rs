//! The tests compare the endbind cases, input texts, argv and trace declaration against the recorded rows.
//! They compare model copy digests only when both the blob id and the SHA-256 of `quint/endbind.qnt` match
//! the recording.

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
fn hex(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn pair(row: &Value) -> (&str, &str) {
    let [name, digest] = array(row) else {
        panic!("an input pair")
    };
    let digest = text(digest);
    assert!(hex(digest), "{digest}");
    (text(name), digest)
}
fn digests(texts: &[(String, String)], expected: &[Value]) {
    assert_eq!(texts.len(), expected.len());
    for ((file, body), row) in texts.iter().zip(expected) {
        let (name, digest) = pair(row);
        assert_eq!(file, name);
        assert_eq!(hexdigest(body.as_bytes()), digest, "{file}");
    }
}

fn held(expected: &[Value]) -> Vec<CaseFields> {
    expected
        .iter()
        .map(fields)
        .filter(|f| f.name != "endbind-replay")
        .collect()
}
fn declared(actual: &[Case]) -> Vec<CaseFields> {
    actual.iter().map(|c| c.fields().clone()).collect()
}

#[test]
fn the_cases_are_the_recorded_rows_less_the_replay_in_order() {
    let expected = rows("cases");
    assert_eq!(expected.len(), 61);
    assert_eq!(text(get(&expected[1], "name")), "endbind-replay");
    let actual = cases().unwrap();
    assert_eq!(actual.len(), 60);
    assert_eq!(declared(&actual), held(&expected));
    let mut with_replay = actual.clone();
    with_replay.insert(1, Case::try_from(fields(&expected[1])).unwrap());
    assert_ne!(declared(&with_replay), held(&expected));
    let mut changed = expected.clone();
    let Value::Object(row) = &mut changed[20] else {
        panic!("a case row")
    };
    row.insert("extra", Value::String("changed".into()));
    assert_ne!(declared(&actual), held(&changed));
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
    let recorded_sha = head("model_sha256");
    assert!(hex(text(&recorded_sha)));
    let same = blob_id::<sha1::Sha1>(model) == ids["quint/endbind.qnt"];
    assert_eq!(same, hexdigest(model) == text(&recorded_sha));
    let cases = cases().unwrap();
    let recorded = rows("inputs");
    assert_eq!(recorded.len(), 60);
    fs::write(dir.0.join(MODEL), model).unwrap();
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
            assert_eq!(actual[0].0, pair(&expected[0]).0);
            writeln!(notices, "{name}: skipped endbind.qnt digest").unwrap();
        }
    }
}

#[test]
fn recorded_argv_and_texts_hold_and_model_copy_digests_hold_under_the_recorded_model_alone() {
    let model = fs::read(source().join(MODEL)).unwrap();
    compare(&model, std::io::stderr());
    let mut changed = model;
    changed.push(b'\n');
    let mut notices = Vec::new();
    compare(&changed, &mut notices);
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
    let well_formed = Value::Array(vec![
        Value::String("case.qnt".into()),
        Value::String("0".repeat(64).as_str().into()),
    ]);
    assert_eq!(pair(&well_formed), ("case.qnt", "0".repeat(64).as_str()));
    for malformed in [
        Value::Array(vec![Value::String("endbind.qnt".into())]),
        Value::Array(vec![
            Value::String("endbind.qnt".into()),
            Value::String("A".repeat(64).as_str().into()),
        ]),
        Value::Array(vec![
            Value::String("endbind.qnt".into()),
            Value::String("0".repeat(63).as_str().into()),
        ]),
    ] {
        assert!(std::panic::catch_unwind(|| pair(&malformed)).is_err());
    }
}

#[test]
fn each_mutation_names_one_unique_text_of_the_model() {
    let model = newlines(fs::read_to_string(source().join(MODEL)).unwrap());
    let mut n = 0;
    for case in cases()
        .unwrap()
        .iter()
        .filter(|c| !c.fields().mutations.is_empty())
    {
        let f = case.fields();
        assert_eq!(f.mutations.len(), 1, "{}", f.name);
        assert_eq!(model.matches(&f.mutations[0].0).count(), 1, "{}", f.name);
        let texts = inputs(case, &source()).unwrap();
        assert_eq!(texts[0].0, MODEL);
        assert_ne!(texts[0].1, model, "{}", f.name);
        n += 1;
    }
    assert_eq!(n, 15);
    let case = case_named("endbind-mutant-end-drops-the-binding");
    let altered = Scratch::new("endbind-altered");
    let target = &case.fields().mutations[0].0;
    fs::write(
        altered.0.join(MODEL),
        model.replace(target, &target.replace("inst:", "inst :")),
    )
    .unwrap();
    assert_eq!(
        inputs(&case, &altered.0).unwrap_err().to_string(),
        "endbind-mutant-end-drops-the-binding: mutation target is not unique"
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
    }
}

#[test]
fn the_committed_traces_bind_to_the_model_and_the_declaration_and_a_changed_recipe_drifts() {
    let declared = declaration().unwrap();
    let directory = top().join(declared.directory());
    assert_eq!(declared.traces().len(), 27);
    verify_fixtures(&directory, &source(), declared.key(), declared.traces()).unwrap();
    let changed = Scratch::new("endbind-model");
    let mut model = fs::read(source().join(MODEL)).unwrap();
    fs::write(changed.0.join(MODEL), &model).unwrap();
    verify_fixtures(&directory, &changed.0, declared.key(), declared.traces()).unwrap();
    model.push(b'\n');
    fs::write(changed.0.join(MODEL), model).unwrap();
    assert_eq!(
        verify_fixtures(&directory, &changed.0, declared.key(), declared.traces())
            .unwrap_err()
            .to_string(),
        format!(
            "{}: fixture model, recipe or bounds drifted",
            declared.traces()[0].name()
        )
    );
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
    assert_eq!(CONSTANTS, [("BOUND", "9"), ("ROOT", "1")]);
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

/// `swapped` gives a recorded argv with `quint` replaced by `/opt/other/quint`, the port `9999` by `4321`
/// and `/evidence` by `/elsewhere`.
fn swapped(recorded: &[Value]) -> Vec<OsString> {
    recorded
        .iter()
        .map(|v| match text(v) {
            "quint" => "/opt/other/quint".into(),
            "127.0.0.1:9999" => "127.0.0.1:4321".into(),
            "/evidence/tlc.json" => "/elsewhere/tlc.json".into(),
            word => word.into(),
        })
        .collect()
}

#[test]
fn the_executable_port_and_directory_reach_the_argv() {
    let recorded = rows("inputs");
    let mut checked = Vec::new();
    for name in ["endbind-typecheck", "endbind-stuck-safety"] {
        let input = recorded
            .iter()
            .find(|r| text(get(r, "name")) == name)
            .unwrap();
        let expected = swapped(array(get(input, "argv")));
        assert_ne!(expected, recorded_argv(array(get(input, "argv"))));
        let argv = command(
            &case_named(name),
            OsStr::new("/opt/other/quint"),
            Path::new("/elsewhere"),
            Some(4321),
        )
        .unwrap();
        assert_eq!(argv, expected, "{name}");
        checked.push(argv.len());
    }
    assert_eq!(checked[0], 3);
    assert!(checked[1] > 3);
}

#[test]
fn an_empty_invariant_stands_as_an_empty_argument() {
    let row = selected("command", 4).pop().unwrap();
    let (last, given) = array(get(&row, "output")).split_last().unwrap();
    assert_eq!(last, &Value::Null);
    let mut expected = recorded_argv(given);
    expected.push(OsString::new());
    for command_kind in [Command::Tlc, Command::Simulate] {
        let mut f = fields(get(&row, "fields"));
        f.invariant = Some(String::new());
        f.command = command_kind;
        let case = Case::try_from(f).unwrap();
        let argv = command(&case, OsStr::new("quint"), Path::new("/evidence"), None).unwrap();
        assert_eq!(argv, expected, "{command_kind:?}");
    }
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
    assert_eq!(
        DISPATCH
            .family_checks(&typecheck)
            .err()
            .unwrap()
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

#[test]
fn a_failed_close_replaces_the_reads_outcome() {
    let dir = Scratch::new("endbind-close");
    let path = dir.0.join(MODEL);
    let failing = |file| {
        crate::fixtures::close(file)?;
        Err(std::io::Error::other("close failed"))
    };
    let refused = format!("{}: close failed", path.display());
    fs::write(&path, "a\r\nb").unwrap();
    assert_eq!(read(&path, crate::fixtures::close).unwrap(), "a\nb");
    assert_eq!(read(&path, failing).unwrap_err().to_string(), refused);
    fs::write(&path, [0xff]).unwrap();
    let decode = read(&path, crate::fixtures::close).unwrap_err().to_string();
    assert_ne!(decode, refused);
    assert_eq!(read(&path, failing).unwrap_err().to_string(), refused);
}

#[test]
fn the_recorded_head_names_the_history_commit_and_its_two_blobs_beside_the_tree_model() {
    let history = head("history");
    assert_eq!(
        text(get(&history, "commit")),
        "6cba7cd51b7b9d869d373e3296f01ca84f9152b4"
    );
    let blobs = object(get(&history, "blobs"));
    let expected = [
        (
            "quint/endbind_check.py",
            "d58be071df9042a5081d31ab23fc2bb9c50bfa12",
        ),
        (
            "quint/endbind_fixtures.py",
            "5751281c7b39c15bd09fb950568dd9a6a1bb24b9",
        ),
    ];
    assert_eq!(blobs.len(), expected.len());
    for ((path, blob), (want, id)) in blobs.iter().zip(expected) {
        assert_eq!((path.to_str(), text(blob)), (Some(want), id));
        let absent = fs::symlink_metadata(top().join(want)).unwrap_err();
        assert_eq!(absent.kind(), std::io::ErrorKind::NotFound, "{want}");
    }
    let tree: Vec<_> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    assert_eq!(tree, ["quint/endbind.qnt"]);
    assert!(top().join(&tree[0]).is_file());
}
