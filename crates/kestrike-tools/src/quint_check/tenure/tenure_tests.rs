//! The tenure recording identifies the model by its Git blob.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::family::{argv, inputs};
use super::*;
use crate::json::{Object, Value};
use crate::measure::sha256::hex;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, fields, object, pairs, text, texts};
use crate::quint_check::recorded_tests::{blobs, rows};
use crate::quint_check::standbys::reduce::{Names, entries, prune};
use crate::quint_check::{Case, DISPATCH, InputTexts, Refusal};
use crate::red_green::tree::blob_id;
use crate::text::newlines;

const RECORDED: &str = include_str!("tenure_recorded.json");
const MODEL: &str = "quint/tenure.qnt";
const OWN_INIT: Option<&str> = Some("action caseInit");

fn member(name: &str) -> Vec<Value> {
    let blob = blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py"));
    rows(RECORDED, &blob, name).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

static TREE: LazyLock<String> =
    LazyLock::new(|| newlines(fs::read_to_string(source().join("tenure.qnt")).unwrap()));

static RECORDED_MODEL: LazyLock<bool> = LazyLock::new(|| {
    let tree = blob_id::<sha1::Sha1>(&fs::read(source().join("tenure.qnt")).unwrap());
    let recorded = blobs(RECORDED).unwrap();
    let recorded = &recorded.iter().find(|(path, _)| path == MODEL).unwrap().1;
    if *recorded != tree {
        eprintln!(
            "{MODEL} is blob {tree}, recorded {recorded}: the rows that read it are passed over"
        );
    }
    *recorded == tree
});

fn passed_over(case: &str, row: &Value) -> bool {
    if *RECORDED_MODEL {
        return false;
    }
    eprintln!("{case}: passed over the row {}", crate::python::repr(row));
    true
}

fn field<'v>(row: &'v Value, key: &str) -> &'v Value {
    object(row).get(key).unwrap_or(&Value::Null)
}

fn refusals(op: &str) -> Vec<Value> {
    let rows = member("refusals").into_iter();
    rows.filter(|row| text(field(row, "op")) == op).collect()
}

fn stray(row_fields: &Value, family: &str) -> Case {
    let mut merged = Object::new();
    merged.insert("family", Value::String(family.into()));
    merged.insert("invariant", Value::String("safety".into()));
    if row_fields != &Value::Null {
        for (key, value) in object(row_fields).iter() {
            merged.insert(key.clone(), value.clone());
        }
    }
    Case::try_from(fields(&Value::Object(merged))).unwrap()
}

fn expect<T: PartialEq + std::fmt::Debug>(
    row: &Value,
    found: Result<T, Refusal>,
    value: impl FnOnce(&Value) -> T,
) {
    let result = text(field(row, "result"));
    match found {
        Ok(found) if result == "ok" => assert_eq!(found, value(field(row, "value")), "{row:?}"),
        Ok(found) => panic!("{found:?} where the script refuses {result}"),
        Err(refusal) => assert_eq!(refusal.to_string(), result, "{row:?}"),
    }
}

fn digest(text: &str) -> String {
    hex(text.as_bytes())
}

fn digests(texts: &InputTexts) -> Vec<(String, String)> {
    texts
        .iter()
        .map(|(name, text)| (name.clone(), digest(text)))
        .collect()
}

fn named_pairs(value: &Value) -> Vec<(String, String)> {
    let pair = |pair: &Value| (text(&array(pair)[0]).into(), text(&array(pair)[1]).into());
    array(value).iter().map(pair).collect()
}

fn names(cases: &[Case]) -> Vec<&str> {
    cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect()
}

fn os_texts(argv: &[OsString]) -> Vec<String> {
    argv.iter()
        .map(|arg| arg.to_str().unwrap().into())
        .collect()
}

static ALL: LazyLock<Vec<Case>> = LazyLock::new(|| family_cases().unwrap());

fn subject(row: &Value) -> Case {
    let Value::String(name) = field(row, "case") else {
        return stray(field(row, "fields"), "tenure");
    };
    let name = name.to_str().unwrap();
    let case = ALL.iter().find(|c| c.fields().name == name).unwrap();
    match field(row, "mutations") {
        Value::Null => case.clone(),
        mutations => {
            let mut f = case.fields().clone();
            f.mutations = pairs(mutations);
            Case::try_from(f).unwrap()
        }
    }
}

fn inputs_row(label: &str, row: &Value) {
    let case = subject(row);
    let Value::String(model) = field(row, "model") else {
        if field(row, "missing") == &Value::Bool(true) {
            let root = Scratch::new("tenure-missing");
            let path = root.0.join("tenure.qnt");
            let refusal = inputs(&case, &root.0).unwrap_err().to_string();
            assert_eq!(text(field(row, "result")), "FileNotFoundError");
            assert!(
                refusal.starts_with(&format!("{}: No such file", path.display())),
                "{refusal}"
            );
            return;
        }
        if passed_over(label, row) {
            return;
        }
        let found = inputs(&case, &source()).map(|texts| digests(&texts));
        return expect(row, found, named_pairs);
    };
    let root = Scratch::new("tenure-model");
    let path = root.0.join("tenure.qnt");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(&model.to_os().unwrap().into_vec()).unwrap();
    drop(file);
    let found = inputs(&case, &root.0);
    if text(field(row, "result")) == "UnicodeDecodeError" {
        let refusal = found.unwrap_err().to_string();
        assert_eq!(
            refusal,
            format!("{}: stream did not contain valid UTF-8", path.display())
        );
        return;
    }
    expect(row, found, |value| {
        let texts = object(value).iter();
        texts
            .map(|(name, text)| (name.to_str().unwrap().into(), self::text(text).into()))
            .collect()
    });
}

fn mutates(row: &Value) -> bool {
    !subject(row).fields().mutations.is_empty()
}

#[test]
fn the_recording_names_the_tree_s_family_modules_and_model_by_their_blobs() {
    let recorded = blobs(RECORDED).unwrap();
    let paths: Vec<&str> = recorded.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        ["quint/tenure_check.py", "quint/standbys_check.py", MODEL]
    );
    let tenure = blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/tenure_check.py"));
    let standbys = blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/standbys_check.py"));
    assert_eq!((&recorded[0].1, &recorded[1].1), (&tenure, &standbys));
}

#[test]
fn the_tenure_cases_equal_their_rows() {
    assert_eq!(names(&ALL), texts(&Value::Array(member("order"))));
    let arm = arm_root_cases(
        ARM_ROOT,
        ARM_TURNS,
        &ARM_CONSTANTS,
        &ARM_WITNESSES,
        &*ARM_ROOT_MUTANTS,
    )
    .unwrap();
    let reclaim = reclaim_cases(&*RECLAIM_ROOTS, &*RECLAIM_RUNS, &*RECLAIM_MUTANTS).unwrap();
    let handoff = handoff_cases(
        &*HANDOFF_ROOTS,
        &HANDOFF_REACHES,
        &*HANDOFF_RUNS,
        &*HANDOFF_MUTANTS,
        &*RECLAIM_MUTANTS,
        &MUTANTS,
    )
    .unwrap();
    assert_eq!(ALL[132..140], arm);
    assert_eq!(ALL[193..409], reclaim);
    assert_eq!(ALL[409..481], handoff);
    let own: Vec<Case> = [&ALL[..132], &ALL[140..193], &ALL[481..]].concat();
    let recorded: Vec<Case> = member("cases")
        .iter()
        .map(|row| {
            assert_eq!(object(row).len(), 16, "{row:?}");
            Case::try_from(fields(row)).unwrap()
        })
        .collect();
    assert_eq!(names(&own), names(&recorded), "names in order");
    for (ours, recorded) in own.iter().zip(&recorded) {
        assert_eq!(ours.fields(), recorded.fields(), "{}", ours.fields().name);
    }
    let mut listed = DISPATCH.cases(&source()).unwrap();
    listed.retain(|case| case.fields().family == "tenure");
    assert_eq!(listed, *ALL);
}

#[test]
fn every_tenure_case_gives_its_recorded_argv_and_texts() {
    let named = |name: &str| ALL.iter().find(|c| c.fields().name == name).unwrap();
    let rows = member("argv");
    assert_eq!(rows.len(), 482);
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an argv row holds a name and its argv: {row:?}")
        };
        let found = DISPATCH.command(named(text(name)), quint, evidence, Some(1), None);
        assert_eq!(os_texts(&found.unwrap()), texts(recorded), "{name:?}");
    }
    let rows = member("inputs");
    assert_eq!(rows.len(), 481);
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an inputs row holds a name and its texts: {row:?}")
        };
        let found = digests(&DISPATCH.inputs(named(text(name)), &source()).unwrap());
        let recorded = named_pairs(recorded);
        let files =
            |pairs: &[(String, String)]| pairs.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(files(&found), files(&recorded), "{name:?}");
        assert_eq!(found[1], recorded[1], "{name:?}");
        if !passed_over("every_tenure_case_gives_its_recorded_argv_and_texts", row) {
            assert_eq!(found[0], recorded[0], "{name:?}");
        }
    }
    let replay = DISPATCH.inputs(named("tenure-replay"), &source());
    assert_eq!(
        replay.unwrap_err().to_string(),
        "tenure-replay: the tenure replay requires committed traces"
    );
    let rows = refusals("command");
    assert_eq!(rows.len(), 12);
    for row in &rows {
        let port = match field(row, "port") {
            Value::Null => None,
            port => Some(crate::python::repr(port).parse().unwrap()),
        };
        let case = stray(field(row, "fields"), "tenure");
        let found = argv(&case, quint, evidence, port, None).map(|argv| os_texts(&argv));
        if array(field(row, "value")).contains(&Value::Null) {
            assert_eq!(
                found.unwrap_err().to_string(),
                "stray: the tenure command names no invariant"
            );
            continue;
        }
        expect(row, found, texts);
    }
}

fn keep(row: &Value) -> BTreeSet<String> {
    texts(field(row, "keep")).into_iter().collect()
}

fn namespaces(row: &Value) -> Names {
    match text(field(row, "family")) {
        "tenure" => Names::TypesApart,
        _ => Names::Shared,
    }
}

#[test]
fn prune_keeps_what_a_tenure_case_reaches() {
    let rows = refusals("prune");
    assert_eq!(rows.len(), 17);
    for row in &rows {
        let names = namespaces(row);
        let Value::String(model) = field(row, "model") else {
            if passed_over("prune_keeps_what_a_tenure_case_reaches", row) {
                continue;
            }
            let close = TREE.rfind("\n}").unwrap();
            let insert = match field(row, "insert") {
                Value::Null => "",
                insert => text(insert),
            };
            let model = format!("{}{insert}{}", &TREE[..close], &TREE[close..]);
            let found = prune(&model, &keep(row), "stray", names).map(|pruned| digest(&pruned));
            expect(row, found, |v| text(v).to_owned());
            continue;
        };
        let found = prune(model.to_str().unwrap(), &keep(row), "stray", names);
        expect(row, found, |v| text(v).to_owned());
    }
}

#[test]
fn a_tenure_case_enters_by_its_own_names() {
    let rows = refusals("entries");
    assert_eq!(rows.len(), 8);
    for row in &rows {
        let family = text(field(row, "family"));
        let own_init = if family == "tenure" { OWN_INIT } else { None };
        let names: Vec<String> = entries(&stray(field(row, "fields"), family), own_init)
            .into_iter()
            .collect();
        expect(row, Ok(names), texts);
    }
    let rows: Vec<Value> = refusals("inputs")
        .into_iter()
        .filter(|row| !mutates(row))
        .collect();
    assert_eq!(rows.len(), 11);
    for row in &rows {
        inputs_row("a_tenure_case_enters_by_its_own_names", row);
    }
}

#[test]
fn each_tenure_mutation_changes_the_instance() {
    let rows: Vec<Value> = refusals("inputs").into_iter().filter(mutates).collect();
    assert_eq!(rows.len(), 11);
    for row in &rows {
        inputs_row("each_tenure_mutation_changes_the_instance", row);
    }
}

#[test]
fn the_typecheck_reads_the_whole_model() {
    let typecheck = ALL
        .iter()
        .find(|c| c.fields().name == "tenure-typecheck")
        .unwrap();
    let texts = inputs(typecheck, &source()).unwrap();
    assert_eq!(texts[0], ("tenure.qnt".to_owned(), TREE.clone()));
    let safety = ALL
        .iter()
        .find(|c| c.fields().name == "tenure-safety")
        .unwrap();
    assert_ne!(inputs(safety, &source()).unwrap()[0].1, *TREE);
}

#[test]
fn a_missing_run_mutation_mutant_or_action_is_refused_with_no_case() {
    let runs =
        |name: &str| -> Vec<Run> { RUNS.iter().filter(|run| run.0 != name).cloned().collect() };
    let refusal = |runs: &[Run], edits: &[RunEdits], mutants: &[ModelMutant]| {
        cases(runs, edits, mutants).unwrap_err().to_string()
    };
    assert_eq!(
        refusal(&runs("recordedRefusalRerun"), &RUN_MUTATIONS, &MUTANTS),
        "tenure-reach-witnessRerunAfterRecordedRefusal: the checked runs hold no row recordedRefusalRerun"
    );
    assert_eq!(
        refusal(
            &runs("armRegistersOverUnlistedKey"),
            &RUN_MUTATIONS,
            &MUTANTS
        ),
        "tenure-run-armRegistersOverUnlistedKey-inverted: the checked runs hold no row armRegistersOverUnlistedKey"
    );
    let edits: Vec<RunEdits> = RUN_MUTATIONS
        .iter()
        .filter(|row| row.0 != "reusedAttachmentKey")
        .copied()
        .collect();
    assert_eq!(
        refusal(&*RUNS, &edits, &MUTANTS),
        "tenure-run-reusedAttachmentKey-poll-retires: the run mutations hold no row reusedAttachmentKey"
    );
    let mutants: Vec<ModelMutant> = MUTANTS
        .iter()
        .filter(|m| m.name() != "restart-drops-report-2")
        .copied()
        .collect();
    assert_eq!(
        refusal(&*RUNS, &RUN_MUTATIONS, &mutants),
        "tenure-run-midTenureReset-drop-report-2: the model mutants hold no row restart-drops-report-2"
    );
    let mut cut = RUNS.to_vec();
    let losing = cut
        .iter_mut()
        .find(|run| run.0 == "takeoverLosesToRestart")
        .unwrap();
    losing.1.retain(|action| action != "reply(3)");
    assert_eq!(
        refusal(&cut, &RUN_MUTATIONS, &MUTANTS),
        "tenure-run-takeoverLosesToRestart-ignores-e: its recipe holds no action reply(3)"
    );
    assert_eq!(cases(&*RUNS, &RUN_MUTATIONS, &MUTANTS).unwrap().len(), 482);
}
