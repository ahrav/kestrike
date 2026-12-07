use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::case_tests::{array, fields, object, text};
use super::*;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;
use crate::text::newlines;

const DOCUMENT: &str = include_str!("session_recorded.json");
const SCRIPT: &[u8] = include_bytes!("../../../../quint/check.py");

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}
fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(SCRIPT), member).unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).get(k).unwrap()
}
fn recorded_argv(v: &Value) -> Vec<OsString> {
    array(v).iter().map(|s| text(s).into()).collect()
}
fn session_case(name: &str) -> Case {
    DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .find(|c| c.fields().name == name)
        .unwrap()
}

fn declarations(expected: &[Value], actual: &[Case], same: bool) -> bool {
    let held = expected
        .iter()
        .map(|v| {
            assert_eq!(object(v).len(), 16);
            fields(v)
        })
        .filter(|f| same || !f.name.starts_with("reach-"));
    actual
        .iter()
        .map(Case::fields)
        .filter(|f| same || !f.name.starts_with("reach-"))
        .cloned()
        .eq(held)
}

fn compare(model: &[u8]) {
    let dir = Scratch::new("session-rows");
    let src = &dir.0;
    let ids: std::collections::BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(ids.len(), 2);
    let same = blob_id::<sha1::Sha1>(model) == ids["quint/session.qnt"];
    let replay = fs::read(source().join("replay.qnt")).unwrap();
    assert_eq!(blob_id::<sha1::Sha1>(&replay), ids["quint/replay.qnt"]);
    fs::write(src.join("replay.qnt"), replay).unwrap();
    fs::write(src.join("session.qnt"), model).unwrap();
    let cases = rows("cases");
    let inputs = rows("inputs");
    assert_eq!((cases.len(), inputs.len()), (43, 43));
    let session = Dispatch(&[("session", &session::FAMILY)]);
    let loaded = session.load_cases(src).unwrap();
    assert!(declarations(&cases, loaded.cases(), same));
    for (row, input) in cases.iter().zip(inputs) {
        let case = Case::try_from(fields(row)).unwrap();
        let f = case.fields();
        let name = &f.name;
        assert_eq!(name, text(get(&input, "name")));
        if same || f.command != Command::Simulate {
            assert_eq!(
                loaded
                    .command(
                        &case,
                        OsStr::new("quint"),
                        Path::new("/evidence"),
                        Some(9999)
                    )
                    .unwrap(),
                recorded_argv(get(&input, "argv")),
                "{name}"
            );
        } else {
            eprintln!("{name}: skipped simulation argv");
        }
        let expected = array(get(&input, "texts"));
        assert_eq!(expected.len(), 2);
        let mut probe = f.clone();
        if !same {
            if name.starts_with("reach-") {
                eprintln!("{name}: skipped reach declaration");
            }
            eprintln!("{name}: skipped session.qnt digest");
            probe.mutations.clear();
        }
        let actual = DISPATCH
            .inputs(&Case::try_from(probe).unwrap(), src)
            .unwrap();
        assert_eq!(actual.len(), 2);
        for (i, ((file, body), pair)) in actual.iter().zip(expected).enumerate() {
            let [n, digest] = array(pair) else {
                panic!("{name}: input pair")
            };
            assert_eq!(file, text(n), "{name}");
            if same || i != 0 {
                assert_eq!(hexdigest(body.as_bytes()), text(digest), "{name}: {file}");
            }
        }
    }
}

#[test]
fn recorded_cases_argv_and_texts_skip_only_witness_rows_simulation_argv_and_model_digests_on_model_change()
 {
    compare(&fs::read(source().join("session.qnt")).unwrap());
    compare(b"  val witnessOther = true\r\n");
}

fn selected(op: &str, n: usize) -> Vec<Value> {
    let all = rows("refusals");
    assert_eq!(all.len(), 20);
    let group: Vec<_> = all
        .into_iter()
        .filter(|v| text(get(v, "op")) == op)
        .collect();
    assert_eq!(group.len(), n);
    group
}

#[test]
fn a_mutation_target_absent_or_repeated_refuses() {
    for row in selected("mutation", 6) {
        let mut f = CaseFields::new("stray");
        f.invariant = Some("safety".into());
        f.mutations
            .push((text(get(&row, "old")).into(), "b".into()));
        let got =
            session::apply_mutations(&Case::try_from(f).unwrap(), text(get(&row, "model")).into());
        match text(get(&row, "result")) {
            "ok" => assert_eq!(got.unwrap(), text(get(&row, "output"))),
            reason => assert_eq!(got.unwrap_err().to_string(), reason),
        }
    }
}

fn settings_refusals(commands: &[Command]) {
    let mut seen = Vec::new();
    for row in selected("settings", 3) {
        let case = Case::try_from(fields(get(&row, "fields"))).unwrap();
        let cmd = case.fields().command;
        if commands.contains(&cmd) {
            assert_eq!(
                DISPATCH.inputs(&case, &source()).unwrap_err().to_string(),
                text(get(&row, "result"))
            );
            seen.push(cmd);
        }
    }
    assert_eq!(seen, commands);
}
#[test]
fn a_setting_that_names_no_constant_of_its_family_refuses() {
    settings_refusals(&[Command::Tlc]);
}
#[test]
fn a_setting_on_a_typecheck_or_replay_refuses() {
    settings_refusals(&[Command::Typecheck, Command::Replay]);
}

#[test]
fn the_replay_instance_binds_the_runner_constants() {
    let case = session_case("connect-replay");
    let replay = fs::read_to_string(source().join("replay.qnt")).unwrap();
    let inputs = DISPATCH.inputs(&case, &source()).unwrap();
    assert_eq!(
        inputs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["session.qnt", "replay.qnt"]
    );
    assert_eq!(inputs[1].1, newlines(replay.clone()));
    assert_eq!(replay.matches("FAULTS = 2").count(), 1);
    let copy = Scratch::new("session-bindings");
    fs::copy(source().join("session.qnt"), copy.0.join("session.qnt")).unwrap();
    for row in selected("bindings", 5) {
        fs::write(
            copy.0.join("replay.qnt"),
            replay.replace("FAULTS = 2", text(get(&row, "replacement"))),
        )
        .unwrap();
        let got = DISPATCH.inputs(&case, &copy.0);
        match text(get(&row, "result")) {
            "ok" => assert_eq!(
                hexdigest(got.unwrap()[1].1.as_bytes()),
                text(get(&row, "output"))
            ),
            reason => assert_eq!(got.unwrap_err().to_string(), reason),
        }
    }
}

#[test]
fn each_mutation_names_one_unique_text_of_the_model() {
    let src = source();
    let model = newlines(fs::read_to_string(src.join("session.qnt")).unwrap());
    let cases = DISPATCH.cases(&src).unwrap();
    let mut n = 0;
    for case in cases
        .iter()
        .filter(|c| c.fields().family == "session" && !c.fields().mutations.is_empty())
    {
        let f = case.fields();
        assert_eq!(model.matches(&f.mutations[0].0).count(), 1, "{}", f.name);
        let texts = DISPATCH.inputs(case, &src).unwrap();
        assert_eq!(texts[0].0, "session.qnt");
        assert_ne!(texts[0].1, model, "{}", f.name);
        n += 1;
    }
    assert_eq!(n, 8);
}

#[test]
fn an_unset_port_is_an_endpoint_and_an_unset_simulation_invariant_refuses() {
    let mut seen = Vec::new();
    for row in selected("command", 2) {
        let c = Case::try_from(fields(get(&row, "fields"))).unwrap();
        assert_eq!(text(get(&row, "result")), "ok");
        let got = DISPATCH.command(
            &c,
            OsStr::new("quint"),
            Path::new("/evidence"),
            None,
            Some(""),
        );
        if let Some(diff) = object(&row).get("difference") {
            assert_eq!(text(diff), "no invariant for simulate");
            assert!(
                array(get(&row, "output"))
                    .windows(2)
                    .any(|p| p[1] == Value::Null && text(&p[0]) == "--invariant")
            );
            assert_eq!(
                got.unwrap_err().to_string(),
                "stray: simulate needs an invariant"
            );
        } else {
            assert_eq!(got.unwrap(), recorded_argv(get(&row, "output")));
        }
        seen.push(c.fields().command);
    }
    assert_eq!(seen, [Command::Tlc, Command::Simulate]);
}

#[test]
fn tlc_config_argument_uses_the_lexical_directory() {
    let case = session_case("safety");
    for (directory, expected) in [
        ("a/./b", "a/b/tlc.json"),
        ("a//b", "a/b/tlc.json"),
        ("//a/b", "//a/b/tlc.json"),
    ] {
        let argv = DISPATCH
            .command(&case, OsStr::new("quint"), Path::new(directory), None, None)
            .unwrap();
        assert_eq!(&argv[9..11], ["--tlc-config", expected], "{directory}");
    }
}

#[test]
fn a_different_recorded_row_or_script_blob_fails_the_comparison() {
    let mut expected = rows("cases");
    let model = newlines(fs::read_to_string(source().join("session.qnt")).unwrap());
    let cases = DISPATCH
        .family_cases(&session_case("typecheck"), Some(&model))
        .unwrap();
    assert!(declarations(&expected, &cases, false));
    let Value::Object(row) = &mut expected[0] else {
        panic!("declaration")
    };
    row.insert("extra", Value::String("changed".into()));
    assert!(!declarations(&expected, &cases, false));
    let mut changed = SCRIPT.to_vec();
    changed.push(b'\n');
    assert!(
        recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(&changed), "cases")
            .unwrap_err()
            .starts_with("recorded.blob is ")
    );
}

#[test]
fn simulation_uses_the_generation_text_while_inputs_read_the_current_copy() {
    let dir = Scratch::new("session-witness");
    let path = dir.0.join("session.qnt");
    let raw = "  val witness² = 1\r\n  val witness = 2\r  val witnessα = 3\r\n  val witnessá = 4\n   val witnessExtra = 5\n  val witness² = 6";
    fs::write(&path, raw).unwrap();
    let family = Dispatch(&[("session", &session::FAMILY)]);
    let loaded = family.load_cases(&dir.0).unwrap();
    let generated = loaded.cases();
    assert_eq!(
        generated
            .iter()
            .map(Case::fields)
            .filter(|f| f.name.starts_with("reach-"))
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["reach-witness²", "reach-witnessα", "reach-witness²"]
    );
    let sim = generated
        .iter()
        .find(|c| c.fields().command == Command::Simulate)
        .unwrap();
    fs::write(path, "new\rtext\r\n").unwrap();
    assert_eq!(DISPATCH.inputs(sim, &dir.0).unwrap()[0].1, "new\ntext\n");
    assert!(
        loaded
            .command(sim, OsStr::new("quint"), Path::new("/evidence"), None)
            .unwrap()
            .ends_with(&["--witnesses", "witness²", "witnessα", "witness²"].map(OsString::from))
    );
    assert_eq!(
        DISPATCH
            .command(sim, OsStr::new("quint"), Path::new("/evidence"), None, None)
            .unwrap_err()
            .to_string(),
        "session.qnt: witness model is required"
    );
}

#[test]
fn missing_and_invalid_model_or_replay_text_names_the_unreadable_file() {
    let c = session_case("connect-replay");
    let mut seen = Vec::new();
    for row in selected("read", 4) {
        let dir = Scratch::new("session-unreadable");
        let name = text(get(&row, "name"));
        let state = text(get(&row, "state"));
        let path = dir.0.join(name);
        assert_eq!(text(get(&row, "difference")), "file read error");
        for other in ["session.qnt", "replay.qnt"]
            .into_iter()
            .filter(|&s| s != name)
        {
            fs::copy(source().join(other), dir.0.join(other)).unwrap();
        }
        match (state, text(get(&row, "result"))) {
            ("missing", "FileNotFoundError") => (),
            ("invalid", "UnicodeDecodeError") => fs::write(&path, [0xff]).unwrap(),
            pair => panic!("unknown read result {pair:?}"),
        }
        let prefix = format!("{}: ", path.display());
        assert!(
            DISPATCH
                .inputs(&c, &dir.0)
                .unwrap_err()
                .to_string()
                .starts_with(&prefix)
        );
        if name == "session.qnt" {
            assert!(
                DISPATCH
                    .cases(&dir.0)
                    .unwrap_err()
                    .to_string()
                    .starts_with(&prefix)
            );
        }
        fs::copy(source().join(name), path).unwrap();
        assert_eq!(DISPATCH.inputs(&c, &dir.0).unwrap().len(), 2);
        seen.push((name.to_owned(), state.to_owned()));
    }
    assert_eq!(
        seen.len(),
        seen.iter().collect::<std::collections::BTreeSet<_>>().len()
    );
}
