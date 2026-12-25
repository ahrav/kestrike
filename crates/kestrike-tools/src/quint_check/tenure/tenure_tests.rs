//! The tenure recording identifies the model by its Git blob.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::cases::{Run, RunEdits, cases, family_cases};
use super::family::{argv, inputs};
use super::*;
use crate::json::{Object, Value};
use crate::measure::sha256::hex;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, fields, object, pairs, text, texts};
use crate::quint_check::recorded_tests::{
    self, blobs, changed_copy, frozen_modules_hold, noticed, other_blob, rows,
};
use crate::quint_check::standbys::reduce::{Names, entries, prune};
use crate::quint_check::{Case, DISPATCH, InputTexts, Refusal, names_tests};
use crate::red_green::tree::blob_id;
use crate::text::newlines;

const RECORDED: &str = include_str!("tenure_recorded.json");
const MODEL: &str = "quint/tenure.qnt";
const OWN_INIT: Option<&str> = Some("action caseInit");

const ADDED: [[&str; 5]; 15] = [
    [
        "tenure-run-unheldTakeoverSuccessorExits",
        "runSafety",
        "--step recipe",
        "426d7a39db3d7a6457c36d3fd08488513cc0899ee29abdedb4803049b0caca00",
        "3185d0d91da44fd073c0165c84743c73c0a23007b57752850b2f710b2e0955ae",
    ],
    [
        "tenure-run-unheldTakeoverSuccessorExits-reached",
        "runWitness",
        "--step recipe",
        "29d7c43462228bfd9fff9bfbb43519914e756fe3cf74733d13c6c61a38a5f857",
        "73aa8b435409cfa0dcea55acac4e80e0dce0992b71dfc018151fa1925bc2f2a6",
    ],
    [
        "tenure-run-unheldExitRereadRefusesALaterAttach",
        "runSafety",
        "--step recipe",
        "55b941d4d7cee704bd09faef989058962fdd8ff170dca07282069e53c0a357de",
        "0cfaa2251c77ebc7c99b4b4f5fb371427cdbccefa7163b43575238e0dea6457a",
    ],
    [
        "tenure-run-unheldExitRereadRefusesALaterAttach-reached",
        "runWitness",
        "--step recipe",
        "358846464f1744f7d005bb5806cc293e188d41f47d7bda9414c4cc552d0fd032",
        "30d24e091559f4cc11e175a78cc23119c7c46b9dc19dbc1d7978b56cbf7cd22e",
    ],
    [
        "tenure-run-unheldExitMeetsASecondSuccessorsHolding",
        "runSafety",
        "--step recipe",
        "8db2a66667434274a47e212e7abe737b75bc679ba49e392b4cfe3c8c3b17c72e",
        "3f79adae4812bfc655abf03bca89c5bd2a4289efaa51b0320033ebfe28bb979e",
    ],
    [
        "tenure-run-unheldExitMeetsASecondSuccessorsHolding-reached",
        "runWitness",
        "--step recipe",
        "0fe5267d61851e8020215ffab9b8e141ea76a4eaae80d9eb8465d6643b7c362b",
        "5736767c68f3c368395f42475df935a232000bb2d536ba83f8bd0268e899630e",
    ],
    [
        "tenure-unheldExit-safety",
        "exitSafety",
        "--step prefixed",
        "35e7b771fbe73a3730572c0c864f1ef7d7c48c68f58786739f92aadba93a8517",
        "d985c34ab6bfe206614d070fb159763b89b47196ebe94487e8b2abe0bf79399a",
    ],
    [
        "tenure-reach-witnessUnheldExitFb",
        "unreached",
        "--step prefixed",
        "f992b50b9cb2b66df239ac53bafaf05e5f45e52c0cbfb6c8ee234f690e5b2b7c",
        "dca89258911e4071299b077eee5237abd67b04693550f7a2fc2e5bb320c186a1",
    ],
    [
        "tenure-mutant-unheld-exit-skips-mark",
        "UnheldExitBehindFence",
        "--step recipe",
        "e76c6faf895e2ae01b4dfb2511e470ff68564424cf5014570fc402c7d755e95b",
        "93f8192b1f731cec0951b19af4a8ece3bc88f16ada8eb0114ace94330da7b094",
    ],
    [
        "tenure-mutant-unheld-exit-reread-skips-fence",
        "UnheldExitBehindFence",
        "--step recipe",
        "ba956797e2f47185ca4ea54d2edd24455b4955092ccfb950f1abd15b32b926be",
        "4e264067b295ad8947f5c8d8d9cc7d57e68c7e757e2d46c90126b25262af2258",
    ],
    [
        "tenure-mutant-unheld-exit-without-carrier",
        "UnheldExitBehindOwnTakeover",
        "--step recipe",
        "f56f36af16a93e02520d9b6a13638091f8ceae1256992aaca4ff2c6d36ca21cd",
        "f577b5e0a89308937e6ed18e9f8e630e24469d6697e00e1f5b93a9277d734a01",
    ],
    [
        "tenure-mutant-unheld-exit-serves-without-report2",
        "UnheldExitFbConfirmed",
        "--step recipe",
        "6b2859705db3cd1f670335606f80414b69a6b9fd912977f0400a7ad85814840a",
        "1014d763b6f645118314d1e5e5d6654d72699137f063afb5139e6b9c480a2753",
    ],
    [
        "tenure-unheldExit-exclusion",
        "NoPredecessorEffectAfterFB",
        "--init caseInit --step prefixed",
        "adc212609a20628433dd096a6f4d63178540735fccbadc2a6fd2ac5734f217fd",
        "e53cbe8c4ae1330494cffef3d02e9acf6b1180ee59f4a9afaf4df408f09508c7",
    ],
    [
        "tenure-unheldExit-exclusion-reach-witnessUnheldExitFb",
        "unreached",
        "--init caseInit --step prefixed",
        "aacc33914acd1668f4363252065826c9c04ff1514680e123556603c7431e05d5",
        "ae9b6798c46254604166b03e57494f1429a22c6a2042921215c2f293d6676036",
    ],
    [
        "tenure-mutant-unheld-exit-without-exclusion",
        "NoPredecessorEffectAfterFB",
        "--init caseInit --step recipe",
        "da43eed7147830e094a5f98b60b8e6ac90882b6c058a4f03227db7541bfd9694",
        "f9e7932e399054228c037de816c666b373e0408aec236c175c8ac2cd0439ca1f",
    ],
];

static FAMILY_BLOBS: LazyLock<()> = LazyLock::new(|| {
    let recorded = blobs(RECORDED).unwrap();
    let [tenure, standbys, model] = recorded.as_slice() else {
        panic!("expected two family blob pins and one model blob pin");
    };
    let [expected_tenure, expected_standbys] = super::head_tests::source_blobs();
    assert_eq!(tenure, &expected_tenure);
    assert_eq!(standbys, &expected_standbys);
    assert_eq!(model.0, MODEL);
});

fn member(name: &str) -> Vec<Value> {
    LazyLock::force(&FAMILY_BLOBS);
    rows(RECORDED, name).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

static TREE: LazyLock<String> = LazyLock::new(|| {
    newlines(super::super::sweep_tests::source_text(
        &source(),
        "tenure.qnt",
    ))
});

fn model_gate(document: &str, source: &Path, say: &dyn Fn(&str)) -> bool {
    let recorded = blobs(document).unwrap();
    let recorded = &recorded.iter().find(|(path, _)| path == MODEL).unwrap().1;
    let other = other_blob(&source.join("tenure.qnt"), recorded);
    if let Some(tree) = &other {
        say(&format!(
            "{MODEL} is blob {tree}, recorded {recorded}: passed over are the digest of the model's \
             copy, the prune rows that read it and the refused inputs rows that read it"
        ));
    }
    other.is_none()
}

static RECORDED_MODEL: LazyLock<bool> = LazyLock::new(|| model_gate(RECORDED, &source(), &noticed));

fn passes_over(same: bool, case: &str, what: &str, row: &Value, say: &dyn Fn(&str)) -> bool {
    if same {
        return false;
    }
    let row = crate::python::repr(row);
    say(&format!("{case}: passed over {what} of the row {row}"));
    true
}

fn passed_over(case: &str, what: &str, row: &Value) -> bool {
    passes_over(*RECORDED_MODEL, case, what, row, &noticed)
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

static FAMILY: LazyLock<Vec<Case>> = LazyLock::new(|| family_cases().unwrap());

static ALL: LazyLock<Vec<Case>> = LazyLock::new(|| {
    let recorded = |case: &&Case| !names_tests::added(&case.fields().name);
    FAMILY.iter().filter(recorded).cloned().collect()
});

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

fn row_holds(
    case: &Case,
    recorded: &[(String, String)],
    source: &Path,
    same: bool,
) -> Result<(), String> {
    recorded_tests::row_holds(case, recorded, source, "tenure.qnt", same)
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
        if text(field(row, "result")) == "ok" {
            let same = !passed_over(label, "the tenure.qnt digest", row);
            let recorded = pairs(field(row, "value"));
            return row_holds(&case, &recorded, &source(), same).unwrap();
        }
        if passed_over(label, "the whole comparison", row) {
            return;
        }
        let found = inputs(&case, &source()).map(|texts| digests(&texts));
        return expect(row, found, pairs);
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
    LazyLock::force(&FAMILY_BLOBS);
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
    assert_eq!(ALL[133..141], arm);
    assert_eq!(ALL[196..425], reclaim);
    assert_eq!(ALL[425..499], handoff);
    let own: Vec<Case> = [&ALL[..133], &ALL[141..196], &ALL[499..]].concat();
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
    assert_eq!(listed, *FAMILY);
}

#[test]
fn each_added_tenure_case_starts_its_check_on_the_input_texts_of_its_row() {
    let listed = names_tests::ADDED.iter().filter(|c| c.family == "tenure");
    let listed: Vec<&str> = listed.map(|c| c.name.as_str()).collect();
    assert_eq!(listed, ADDED.map(|row| row[0]));
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for [name, invariant, steps, model, instance] in ADDED {
        let case = FAMILY.iter().find(|c| c.fields().name == name).unwrap();
        let found = DISPATCH.command(case, quint, evidence, Some(1), None);
        let argv = "quint verify case.qnt --main coreCase --server-endpoint 127.0.0.1:1 --backend tlc \
                    --tlc-config evidence/tlc.json --invariant";
        let argv: Vec<&str> = argv
            .split(' ')
            .chain([invariant])
            .chain(steps.split(' '))
            .collect();
        assert_eq!(os_texts(&found.unwrap()), argv, "{name}");
        let texts = [("tenure.qnt", model), ("case.qnt", instance)];
        let texts = texts.map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        assert_eq!(
            digests(&DISPATCH.inputs(case, &source()).unwrap()),
            texts,
            "{name}"
        );
    }
}

#[test]
fn every_tenure_case_gives_its_recorded_argv_and_texts() {
    let named = |name: &str| ALL.iter().find(|c| c.fields().name == name).unwrap();
    let row_names = |rows: &[Value]| -> Vec<String> {
        rows.iter()
            .map(|row| text(&array(row)[0]).to_owned())
            .collect()
    };
    let rows = member("argv");
    assert_eq!(
        row_names(&rows),
        names(&ALL),
        "one argv row for each case, in order"
    );
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an argv row holds a name and its argv: {row:?}")
        };
        let found = DISPATCH.command(named(text(name)), quint, evidence, Some(1), None);
        assert_eq!(os_texts(&found.unwrap()), texts(recorded), "{name:?}");
    }
    let rows = member("inputs");
    let read: Vec<&str> = names(&ALL)
        .into_iter()
        .filter(|name| *name != "tenure-replay")
        .collect();
    assert_eq!(
        (row_names(&rows), read.len()),
        (read.iter().map(|n| n.to_string()).collect(), 499)
    );
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an inputs row holds a name and its texts: {row:?}")
        };
        let label = "every_tenure_case_gives_its_recorded_argv_and_texts";
        let same = !passed_over(label, "the tenure.qnt digest", row);
        let case = named(text(name));
        row_holds(case, &pairs(recorded), &source(), same).unwrap();
    }
    let replay = named("tenure-replay");
    let declared = DISPATCH.replay_traces(replay).unwrap().unwrap();
    assert_eq!(declared.traces().len(), 22);
    assert_eq!(
        DISPATCH.inputs(replay, &source()).unwrap()[0].0,
        "tenure.qnt"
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

fn rules(row: &Value) -> (&'static str, Option<&'static str>, Names) {
    match text(field(row, "family")) {
        "tenure" => ("tenure", OWN_INIT, Names::TypesApart),
        "standbys" => ("standbys", None, Names::Shared),
        other => panic!("a row names the family tenure or standbys, not {other}"),
    }
}

#[test]
fn prune_keeps_what_a_tenure_case_reaches() {
    let rows = refusals("prune");
    assert_eq!(rows.len(), 18);
    for row in &rows {
        let (.., names) = rules(row);
        let Value::String(model) = field(row, "model") else {
            let label = "prune_keeps_what_a_tenure_case_reaches";
            if passed_over(label, "the whole comparison", row) {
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
    assert_eq!(rows.len(), 10);
    for row in &rows {
        let (family, own_init, _) = rules(row);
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
    let made = |row: &&Value| matches!(field(row, "model"), Value::String(_));
    assert_eq!((rows.len(), rows.iter().filter(made).count()), (21, 10));
    let second = "stray: mutation 2 cannot be left out: a later mutation needs it";
    let needed = |row: &&Value| text(field(row, "result")) == second;
    assert_eq!(rows.iter().filter(made).filter(needed).count(), 1);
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
    assert_eq!(
        refusal(
            &runs("takeoverPredecessorLanding"),
            &RUN_MUTATIONS,
            &MUTANTS
        ),
        "tenure-reach-witnessLandAfterTakeoverFb: the checked runs hold no row takeoverPredecessorLanding"
    );
    let mut unlanded = RUNS.to_vec();
    let landing = unlanded
        .iter_mut()
        .find(|run| run.0 == "takeoverPredecessorLanding")
        .unwrap();
    landing.1.retain(|action| action != "land");
    assert_eq!(
        refusal(&unlanded, &RUN_MUTATIONS, &MUTANTS),
        "tenure-reach-witnessLandAfterTakeoverFb: its recipe holds no action land"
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
    assert_eq!(cases(&*RUNS, &RUN_MUTATIONS, &MUTANTS).unwrap().len(), 515);
}

fn emptied(name: &str) -> Vec<ModelMutant> {
    let mut mutants = MUTANTS.to_vec();
    let row = mutants.iter_mut().find(|m| m.name() == name).unwrap();
    *row = mutant(row.name(), row.invariant(), &[]);
    mutants
}

#[test]
fn cases_refuses_a_restart_drops_report_2_mutant_that_holds_no_replacement() {
    let built = cases(&*RUNS, &RUN_MUTATIONS, &emptied("restart-drops-report-2"));
    assert_eq!(
        built.unwrap_err().to_string(),
        "tenure-run-midTenureReset-drop-report-2: the model mutant restart-drops-report-2 holds no replacement"
    );
}

#[test]
fn cases_refuses_a_target_activates_on_read_mutant_that_holds_no_replacement() {
    let built = cases(&*RUNS, &RUN_MUTATIONS, &emptied("target-activates-on-read"));
    assert_eq!(
        built.unwrap_err().to_string(),
        "tenure-run-armPreemptsBeforeBump: the model mutant target-activates-on-read holds no replacement"
    );
}

#[test]
fn cases_builds_from_the_rows_it_is_given() {
    const MADE: &[Replacement] = &[("made old", "made new"), ("second old", "second new")];
    let made: Vec<(String, String)> = MADE
        .iter()
        .map(|&(old, new)| (old.to_owned(), new.to_owned()))
        .collect();
    let mut runs = RUNS.to_vec();
    let unregisters = |run: &&mut Run| run.0 == "midTenureResetUnregisters";
    runs.iter_mut().find(unregisters).unwrap().2 = "madeEnd";
    let rerun = |run: &&mut Run| run.0 == "recordedRefusalRerun";
    let rerun = runs.iter_mut().find(rerun).unwrap();
    rerun.1.insert(0, "madeAction".to_owned());
    let rerun = rerun.1.clone();
    let mut edits = RUN_MUTATIONS.to_vec();
    let reused = |row: &&mut RunEdits| row.0 == "reusedAttachmentKey";
    edits.iter_mut().find(reused).unwrap().1 = MADE;
    let mut mutants = MUTANTS.to_vec();
    let drops = |m: &&mut ModelMutant| m.name() == "restart-drops-report-2";
    let dropped = mutants.iter_mut().find(drops).unwrap();
    *dropped = mutant(dropped.name(), dropped.invariant(), MADE);
    const READ: &[Replacement] = &[("read old", "read new"), ("read second", "read third")];
    let read: Vec<(String, String)> = READ.iter().copied().map(edit).collect();
    let activates = |m: &&mut ModelMutant| m.name() == "target-activates-on-read";
    let on_read = mutants.iter_mut().find(activates).unwrap();
    *on_read = mutant(on_read.name(), on_read.invariant(), READ);
    let built = cases(&runs, &edits, &mutants).unwrap();
    let named = |cases: &'_ [Case], name: &str| -> crate::quint_check::CaseFields {
        let case = cases.iter().find(|c| c.fields().name == name);
        case.unwrap().fields().clone()
    };
    for (name, supplied) in [
        ("tenure-run-reusedAttachmentKey", &made[..]),
        ("tenure-run-midTenureReset-drop-report-2", &made[..1]),
        ("tenure-mutant-restart-drops-report-2", &made[..]),
    ] {
        assert_eq!(named(&built, name).mutations, supplied, "{name}");
        assert_ne!(named(&ALL, name).mutations, supplied, "{name}");
    }
    let retires = "tenure-run-reusedAttachmentKey-poll-retires";
    let own = |row: &&(&str, Replacement, usize)| row.0 == "reusedAttachmentKey-poll-retires";
    let own = REUSED_KEY_CONTROLS.iter().find(own).unwrap().1;
    let derived = [&made[..], &[edit(own)]].concat();
    assert_eq!(named(&built, retires).mutations, derived);
    assert_ne!(named(&ALL, retires).mutations, derived);
    let keeps = "tenure-run-midTenureResetUnregisters-keeps-registration";
    assert!(named(&built, keeps).extra.ends_with(" implies (madeEnd)\n"));
    assert!(!named(&ALL, keeps).extra.contains("madeEnd"));
    let unregisters = "tenure-run-midTenureResetUnregisters";
    assert!(
        named(&built, unregisters)
            .extra
            .ends_with(" implies madeEnd)\n")
    );
    assert!(!named(&ALL, unregisters).extra.contains("madeEnd"));
    let reach = "tenure-reach-witnessRerunAfterRecordedRefusal";
    for name in ["tenure-run-recordedRefusalRerun", reach] {
        assert_eq!(named(&built, name).recipe, rerun, "{name}");
        assert_eq!(named(&ALL, name).recipe, rerun[1..], "{name}");
    }
    let later =
        |cases: &[Case]| crate::python::repr(&Value::Integer(named(cases, reach).trace.unwrap()));
    let (ours, supplied): (usize, usize) =
        (later(&ALL).parse().unwrap(), later(&built).parse().unwrap());
    assert_eq!(supplied, ours + 1);
    let serves = "tenure-mutant-handoff-target-serves-on-read";
    let confirmed = CONFIRMED.replace("rec.e == q.n + 1))\n", "rec.e == q.n))\n");
    assert_ne!(confirmed, CONFIRMED);
    let supplied = [
        ("tenure-mutant-target-activates-on-read", read.clone()),
        (
            "tenure-run-armPreemptsBeforeBump",
            vec![edit(EMAX_FOUR), read[0].clone(), edit(ON_READ)],
        ),
        (
            serves,
            vec![
                read[0].clone(),
                edit(ON_READ),
                (CONFIRMED.to_owned(), confirmed),
            ],
        ),
    ];
    for (name, mutations) in &supplied {
        assert_eq!(named(&built, name).mutations, *mutations, "{name}");
        assert_ne!(named(&ALL, name).mutations, *mutations, "{name}");
    }
}

#[test]
fn tenure_s_prune_refuses_what_items_cannot_split() {
    let standbys = include_str!("../standbys/standbys_recorded.json");
    frozen_modules_hold(standbys, &["quint/standbys_check.py"]).unwrap();
    let split: Vec<Value> = rows(standbys, "refusals")
        .unwrap()
        .into_iter()
        .filter(|row| {
            text(field(row, "op")) == "prune" && matches!(field(row, "model"), Value::String(_))
        })
        .filter(|row| {
            let result = text(field(row, "result"));
            result.starts_with("stray: the model holds ")
                || result.contains(" ends in a doc comment")
        })
        .collect();
    assert_eq!(split.len(), 50);
    for row in &split {
        let found = prune(
            text(field(row, "model")),
            &keep(row),
            "stray",
            Names::TypesApart,
        );
        assert_eq!(
            found.unwrap_err().to_string(),
            text(field(row, "result")),
            "{row:?}"
        );
    }
    let quoted =
        "module stray {\n  val a = \"x\" // one\n  val b = \"y\"\n  val c = 1 /* open\nbad */\n}\n";
    let refusal = prune(quoted, &BTreeSet::new(), "stray", Names::TypesApart).unwrap_err();
    let reason =
        "a string or a block comment that continues onto a line not indented past two spaces";
    assert_eq!(
        refusal.to_string(),
        format!("stray: the model holds {reason}: 'bad */'")
    );
}

#[test]
fn a_quoted_span_behind_another_across_lines_is_refused_by_its_own_line() {
    let continues = "continues onto a line not indented past two spaces";
    let rows = [
        (
            "module stray {\n  val a = 1 /* one\n   two */\n  val b = 2 /* three\nbad */\n}\n",
            format!("{continues}: 'bad */'"),
        ),
        (
            "module stray {\n  val a = \"one\n   two\"\n  val b = \"three\nbad\"\n}\n",
            format!("{continues}: 'bad\"'"),
        ),
        (
            "module stray {\n  val a = 1 /* one\n   two */\n  val b = \"open\n}\n",
            "has no end: '  val b = \"open'".to_owned(),
        ),
    ];
    for (model, refusal) in &rows {
        for names in [Names::TypesApart, Names::Shared] {
            let found = prune(model, &BTreeSet::new(), "stray", names);
            assert_eq!(
                found.unwrap_err().to_string(),
                format!("stray: the model holds a string or a block comment that {refusal}"),
                "{names:?}"
            );
        }
    }
}

#[test]
fn the_dispatch_gives_the_family_s_constants_and_reads_the_model_by_its_pure_path() {
    let named = |name: &str| ALL.iter().find(|c| c.fields().name == name).unwrap();
    let bound = |name: &str| DISPATCH.constants(named(name)).unwrap().entries().to_vec();
    assert_eq!(
        bound("tenure-safety"),
        [("BOUND".to_owned(), "9".to_owned())]
    );
    assert_eq!(
        bound("tenure-RecordsBeforeDevice"),
        [("BOUND".to_owned(), "15".to_owned())]
    );
    let long = format!("{}{}", source().display(), "/.".repeat(4096));
    let texts = inputs(named("tenure-typecheck"), Path::new(&long)).unwrap();
    assert_eq!(texts, inputs(named("tenure-typecheck"), &source()).unwrap());
}

#[test]
fn the_standbys_family_keeps_init_beside_a_case_s_own_initial_action() {
    let model = "module stray {\n  const N: int\n  action init = true\n  action other = true\n  \
                 action step = true\n  val safety = true\n}\n";
    let extra = Value::String("  action caseInit = other\n".into());
    let mut fields = Object::new();
    fields.insert("extra", extra);
    let fields = Value::Object(fields);
    let kept = |family: &str| {
        let root = Scratch::new("tenure-own-init");
        fs::write(root.0.join(format!("{family}.qnt")), model).unwrap();
        let texts = DISPATCH.inputs(&stray(&fields, family), &root.0).unwrap();
        texts[0].1.contains("  action init = true\n")
    };
    assert_eq!((kept("standbys"), kept("tenure")), (true, false));
}

const MADE: &str = "module stray {\n  const BOUND: int\n  pure def used(): int = 1\n  val safety = used() > 0\n  \
                    action init = true\n  action step = true\n}\n";

fn made_source(label: &str, model: &str) -> Scratch {
    let root = Scratch::new(label);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.0.join("tenure.qnt"))
        .unwrap();
    file.write_all(model.as_bytes()).unwrap();
    root
}

fn wrong(recorded: &[(String, String)], file: &str) -> Vec<(String, String)> {
    let flipped = |digest: &str| {
        let first = if digest.starts_with('0') { '1' } else { '0' };
        format!("{first}{}", &digest[1..])
    };
    let pair = |(name, digest): &(String, String)| {
        let digest = if name == file {
            flipped(digest)
        } else {
            digest.clone()
        };
        (name.clone(), digest)
    };
    recorded.iter().map(pair).collect()
}

#[test]
fn equal_model_blobs_hold_a_row_to_its_model_digest_and_other_blobs_pass_it_over() {
    let mutations = r#"{"mutations": [["def used(): int = 1", "def used(): int = 2"]]}"#;
    let case = stray(&crate::json::parse_unique(mutations).unwrap(), "tenure");
    let source = made_source("tenure-blobs", MADE);
    let file = source.0.join("tenure.qnt");
    let recorded = blob_id::<sha1::Sha1>(MADE.as_bytes());
    let another = blob_id::<sha1::Sha1>(b"module other {}\n");
    assert_eq!(other_blob(&file, &recorded), None);
    assert_eq!(other_blob(&file, &another), Some(recorded.clone()));
    let row = digests(&DISPATCH.inputs(&case, &source.0).unwrap());
    let wrong_model = wrong(&row, "tenure.qnt");
    let same = other_blob(&file, &recorded).is_none();
    assert_eq!(row_holds(&case, &row, &source.0, same), Ok(()));
    assert_eq!(
        row_holds(&case, &wrong_model, &source.0, same),
        Err("stray: tenure.qnt differs from its recorded digest".into())
    );
    let changed = MADE.replace("used(): int = 1", "used(): int = 3");
    let changed = made_source("tenure-blobs-changed", &changed);
    assert_eq!(
        DISPATCH.inputs(&case, &changed.0).unwrap_err().to_string(),
        "stray: mutation target is not unique"
    );
    let same = other_blob(&changed.0.join("tenure.qnt"), &recorded).is_none();
    assert!(!same);
    assert_eq!(row_holds(&case, &wrong_model, &changed.0, same), Ok(()));
    assert_eq!(
        row_holds(&case, &wrong(&row, "case.qnt"), &changed.0, same),
        Err("stray: case.qnt differs from its recorded digest".into())
    );
    let said = RefCell::new(Vec::new());
    let say = |line: &str| said.borrow_mut().push(line.to_owned());
    let skipped = |same| passes_over(same, "control", "the digest", &Value::Null, &say);
    assert_eq!((skipped(true), skipped(false)), (false, true));
    assert_eq!(
        said.take(),
        ["control: passed over the digest of the row None"]
    );
}

#[test]
fn a_changed_model_that_lacks_a_mutation_s_target_still_holds_the_row_s_case_text() {
    let mutations = r#"{"mutations": [["def used(): int = 1", "def used(): int = 2"]]}"#;
    let case = stray(&crate::json::parse_unique(mutations).unwrap(), "tenure");
    let recorded = made_source("tenure-held", MADE);
    let row = digests(&DISPATCH.inputs(&case, &recorded.0).unwrap());
    let changed = MADE.replace("used(): int = 1", "used(): int = 3");
    let changed = made_source("tenure-held-changed", &changed);
    assert_eq!(
        DISPATCH.inputs(&case, &changed.0).unwrap_err().to_string(),
        "stray: mutation target is not unique"
    );
    assert_eq!(row_holds(&case, &row, &changed.0, false), Ok(()));
    assert_eq!(
        row_holds(&case, &wrong(&row, "case.qnt"), &changed.0, false),
        Err("stray: case.qnt differs from its recorded digest".into())
    );
    assert_eq!(
        row_holds(&case, &row, &changed.0, true),
        Err("stray: mutation target is not unique".into())
    );
    let full = r#"{"mutations": [["def used(): int = 1", "def used(): int = 2"]], "settings": {"BOUND": "2"},
        "recipe": ["init", "step"], "extra": "  val other = used()\n"}"#;
    let full = stray(&crate::json::parse_unique(full).unwrap(), "tenure");
    let full_row = digests(&DISPATCH.inputs(&full, &recorded.0).unwrap());
    assert_ne!(full_row[1], row[1]);
    assert_eq!(row_holds(&full, &full_row, &changed.0, false), Ok(()));
    assert_eq!(
        row_holds(&full, &row, &changed.0, false),
        Err("stray: case.qnt differs from its recorded digest".into())
    );
}

#[test]
fn the_model_gate_reads_true_on_the_recorded_model_and_false_on_a_changed_copy() {
    let tree = super::super::sweep_tests::source_text(&source(), "tenure.qnt");
    let recorded = blobs(RECORDED).unwrap();
    let recorded = &recorded.iter().find(|(path, _)| path == MODEL).unwrap().1;
    let holds = blob_id::<sha1::Sha1>(tree.as_bytes()) == *recorded;
    assert_eq!(
        (*RECORDED_MODEL, model_gate(RECORDED, &source(), &noticed)),
        (holds, holds)
    );
    let changed = changed_copy(&tree, recorded);
    let copy = made_source("tenure-gate", &changed);
    let said = RefCell::new(Vec::new());
    let say = |line: &str| said.borrow_mut().push(line.to_owned());
    assert!(!model_gate(RECORDED, &copy.0, &say));
    let other = blob_id::<sha1::Sha1>(changed.as_bytes());
    let document = RECORDED.replacen(recorded.as_str(), &other, 1);
    assert!(model_gate(&document, &copy.0, &say));
    assert!(!model_gate(&document, &source(), &say));
    let notice = |tree: &str, recorded: &str| {
        format!(
            "{MODEL} is blob {tree}, recorded {recorded}: passed over are the digest of the model's \
             copy, the prune rows that read it and the refused inputs rows that read it"
        )
    };
    let tree = blob_id::<sha1::Sha1>(tree.as_bytes());
    assert_eq!(
        said.take(),
        [notice(&other, recorded), notice(&tree, &other)]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_cases_of_tenure_leave_the_standard_error_of_their_process_empty() {
    use crate::restart::case_id;
    const NAME: &str = "the_cases_of_tenure_leave_the_standard_error_of_their_process_empty";
    let notices = [
        "equal_model_blobs_hold_a_row_to_its_model_digest_and_other_blobs_pass_it_over",
        "the_model_gate_reads_true_on_the_recorded_model_and_false_on_a_changed_copy",
    ]
    .map(|name| case_id(module_path!(), name));
    let cases: Vec<&str> = notices.iter().map(String::as_str).collect();
    crate::restart::quiet(
        &case_id(module_path!(), ""),
        &case_id(module_path!(), NAME),
        &cases,
    );
}
