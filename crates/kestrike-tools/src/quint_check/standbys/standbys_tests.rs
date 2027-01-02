use std::collections::BTreeSet;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::cases::{cases, family_cases};
use super::family::{argv, inputs};
use super::reduce::{Item, Items, Names, entries, items, model, prune};
use super::tables::{MutantRecipeRow, RecipeRow, RunRow};
use crate::json::{self, Object, Value};
use crate::measure::sha256::hex;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, fields, object, pairs, settings, text, texts};
use crate::quint_check::forms::mutated;
use crate::quint_check::recorded_tests::{
    self, blobs, changed_copy, frozen_modules_hold, other_blob, rows,
};
use crate::quint_check::{Case, DISPATCH, InputTexts, Refusal};
use crate::red_green::tree::blob_id;
use crate::text::newlines;

const RECORDED: &str = include_str!("standbys_recorded.json");
const MODEL: &str = "quint/standbys.qnt";
/// The cases behind the recorded ones: a name, a recorded case with the same argv, and the SHA-256 of the model's copy
/// and of `case.qnt`.
const ADDED: [[&str; 4]; 2] = [
    [
        "standbys-fenced-safety",
        "standbys-ending-safety",
        "31f5d29a9d005e58ace3c2af0c17efdaa64b14a9e7851b3b51f869aed985dadb",
        "6d089f737a133c1b7ba40b0cccd379339f84721850e6145a357c1b14bb97b9e9",
    ],
    [
        "standbys-fenced-reach-witnessOwnerFenced",
        "standbys-ending-reach-witnessTransferred",
        "ecb14535f32501f35a892c7716d78fc2ce69e9e463b009b67b5ec5107d5c5855",
        "d64a5617a29430561eabdecd3e27f521d9918830df850acf0d6c7fc6fd7d1bed",
    ],
];

/// The family's cases with a recorded row, without those of [`ADDED`] behind them.
fn recorded_cases() -> Vec<Case> {
    let mut all = family_cases().unwrap();
    let added = all.split_off(all.len() - ADDED.len());
    let names: Vec<&str> = added
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect();
    assert_eq!(names, ADDED.map(|row| row[0]));
    all
}

static FAMILY_BLOB: LazyLock<()> = LazyLock::new(|| {
    let recorded = blobs(RECORDED).unwrap();
    let paths: Vec<&str> = recorded.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["quint/standbys_check.py", MODEL]);
    frozen_modules_hold(RECORDED, &["quint/standbys_check.py"]).unwrap();
});

fn member(name: &str) -> Vec<Value> {
    LazyLock::force(&FAMILY_BLOB);
    rows(RECORDED, name).unwrap()
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

static TREE: LazyLock<String> = LazyLock::new(|| {
    newlines(super::super::sweep_tests::source_text(
        &source(),
        "standbys.qnt",
    ))
});

fn model_gate(document: &str, source: &Path) -> bool {
    let recorded = blobs(document).unwrap();
    let recorded = &recorded.iter().find(|(path, _)| path == MODEL).unwrap().1;
    let other = other_blob(&source.join("standbys.qnt"), recorded);
    if let Some(tree) = &other {
        eprintln!(
            "{MODEL} is blob {tree}, recorded {recorded}: passed over are the digest of the model's copy, \
             the prune rows that give a digest of its pruned text and the refused inputs rows that read it"
        );
    }
    other.is_none()
}

static RECORDED_MODEL: LazyLock<bool> = LazyLock::new(|| {
    let same = model_gate(RECORDED, &source());
    recorded_tests::stands("standbys", "standbys.qnt", same).unwrap();
    same
});

fn passes_over(same: bool, case: &str, row: &Value) -> bool {
    if same {
        return false;
    }
    eprintln!("{case}: passed over the row {}", crate::python::repr(row));
    true
}

fn passed_over(case: &str, row: &Value) -> bool {
    passes_over(*RECORDED_MODEL, case, row)
}

fn field<'v>(row: &'v Value, key: &str) -> &'v Value {
    object(row).get(key).unwrap_or(&Value::Null)
}

fn refusals(op: &str) -> Vec<Value> {
    member("refusals")
        .into_iter()
        .filter(|row| text(field(row, "op")) == op)
        .collect()
}

fn stray(row_fields: &Value) -> Case {
    let mut merged = Object::new();
    merged.insert("family", Value::String("standbys".into()));
    merged.insert("invariant", Value::String("safety".into()));
    if row_fields != &Value::Null {
        for (key, value) in object(row_fields).iter() {
            merged.insert(key.clone(), value.clone());
        }
    }
    Case::try_from(fields(&Value::Object(merged))).unwrap()
}

fn case_rows(values: &Value) -> Vec<Case> {
    array(values)
        .iter()
        .map(|row| {
            assert_eq!(object(row).iter().count(), 16, "{row:?}");
            Case::try_from(fields(row)).unwrap()
        })
        .collect()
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

fn leak(text: &str) -> &'static str {
    Box::leak(text.into())
}

fn count(value: &Value) -> usize {
    crate::python::repr(value).parse().unwrap()
}

fn instance(value: &Value) -> Option<crate::quint_check::Settings> {
    (value != &Value::Null).then(|| settings(value))
}

fn made_runs(value: &Value) -> Vec<RunRow> {
    array(value)
        .iter()
        .map(|row| {
            let [name, recipe, outcome, checks, at] = array(row) else {
                panic!("a run row holds five parts: {row:?}")
            };
            let checks: Vec<(i64, &'static str)> = array(checks)
                .iter()
                .map(|check| {
                    let turn = crate::python::repr(&array(check)[0]).parse().unwrap();
                    (turn, leak(text(&array(check)[1])))
                })
                .collect();
            let checks: &'static [(i64, &'static str)] = Box::leak(checks.into());
            (
                leak(text(name)),
                texts(recipe),
                leak(text(outcome)),
                checks,
                instance(at),
            )
        })
        .collect()
}

fn made_mutants(value: &Value) -> Vec<MutantRecipeRow> {
    array(value)
        .iter()
        .map(|row| {
            let [name, property, recipe, mutations, at] = array(row) else {
                panic!("a mutant row holds five parts: {row:?}")
            };
            let mutations: Vec<(&'static str, &'static str)> = pairs(mutations)
                .iter()
                .map(|(old, new)| (leak(old), leak(new)))
                .collect();
            let mutations: &'static [(&'static str, &'static str)] = Box::leak(mutations.into());
            (
                leak(text(name)),
                leak(text(property)),
                texts(recipe),
                mutations,
                instance(at),
            )
        })
        .collect()
}

fn made_recipes(value: &Value) -> Vec<RecipeRow> {
    array(value)
        .iter()
        .map(|row| {
            let [name, recipe, outcome, at] = array(row) else {
                panic!("a recipe row holds four parts: {row:?}")
            };
            (
                leak(text(name)),
                texts(recipe),
                leak(text(outcome)),
                instance(at),
            )
        })
        .collect()
}

fn made<T>(row: &Value, key: &str, build: fn(&Value) -> Vec<T>) -> Vec<T> {
    match field(row, key) {
        Value::Null => Vec::new(),
        value => build(value),
    }
}

#[test]
fn the_recording_names_the_trees_family_module_and_model_by_their_blobs() {
    LazyLock::force(&FAMILY_BLOB);
}

#[test]
fn the_standbys_cases_equal_their_rows() {
    let recorded = case_rows(&Value::Array(member("cases")));
    assert_eq!(recorded.len(), 252);
    assert_eq!(recorded_cases(), recorded);
    let mut listed = DISPATCH.cases(&source()).unwrap();
    listed.retain(|case| case.fields().family == "standbys");
    assert_eq!(listed, family_cases().unwrap());
    let made_rows = refusals("cases");
    assert_eq!(made_rows.len(), 6);
    for row in &made_rows {
        let runs = made(row, "runs", made_runs);
        let mutants = made(row, "mutants", made_mutants);
        let recipes = made(row, "recipes", made_recipes);
        expect(row, cases(&runs, &mutants, &recipes), case_rows);
    }
}

fn keep(row: &Value) -> BTreeSet<String> {
    texts(field(row, "keep")).into_iter().collect()
}

fn digest(text: &str) -> String {
    hex(text.as_bytes())
}

const FOLDED: &str =
    "module stray {\n  pure def a(): int = 1; pure def b(): int = 2\n  val safety = b()\n}\n";

fn prune_row(case: &str, row: &Value) {
    let Value::String(model) = field(row, "model") else {
        if text(field(row, "result")) == "ok" && passed_over(case, row) {
            return;
        }
        let close = TREE.rfind("\n}").unwrap();
        let model = format!(
            "{}{}{}",
            &TREE[..close],
            text(field(row, "insert")),
            &TREE[close..]
        );
        let found = prune(&model, &keep(row), "stray", Names::Shared).map(|pruned| digest(&pruned));
        return expect(row, found, |v| text(v).to_owned());
    };
    let model = model.to_str().unwrap();
    if model == FOLDED && keep(row) == BTreeSet::from(["safety".into()]) {
        assert_eq!(text(field(row, "result")), "ok");
        assert_eq!(
            text(field(row, "value")),
            "module stray {\n  val safety = b()\n}\n"
        );
        assert_eq!(
            prune(model, &keep(row), "stray", Names::Shared)
                .unwrap_err()
                .0,
            "stray: the model holds a second declaration on an item's line: '  pure def a(): int = 1; pure def b(): int = 2'",
        );
        return;
    }
    expect(row, prune(model, &keep(row), "stray", Names::Shared), |v| {
        text(v).to_owned()
    });
}

fn refuses_the_split(row: &Value) -> bool {
    let result = text(field(row, "result"));
    result.starts_with("stray: the model holds ") || result.contains(" ends in a doc comment")
}

#[test]
fn prune_keeps_what_a_case_reaches() {
    let rows: Vec<Value> = refusals("prune")
        .into_iter()
        .filter(|row| !refuses_the_split(row))
        .collect();
    assert_eq!(rows.len(), 42);
    for row in &rows {
        prune_row("prune_keeps_what_a_case_reaches", row);
    }
    let Items { head, found, tail } = items(&TREE, "stray").unwrap();
    let lines = found.iter().flat_map(|item| item.lines.iter().copied());
    let whole: Vec<&str> = head.iter().copied().chain(lines).chain(tail).collect();
    assert_eq!(whole.join("\n"), *TREE);
    let every: BTreeSet<String> = found.iter().map(|item| item.name.into()).collect();
    assert_eq!(prune(&TREE, &every, "stray", Names::Shared).unwrap(), *TREE);
}

type Split = (Vec<String>, Vec<(String, String, Vec<String>)>, Vec<String>);

fn owned(items: Items<'_>) -> Split {
    let lines = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
    let found = items
        .found
        .iter()
        .map(|item: &Item<'_>| (item.kind.into(), item.name.into(), lines(&item.lines)))
        .collect();
    (lines(&items.head), found, lines(&items.tail))
}

fn split_value(value: &Value) -> Split {
    let [head, found, tail] = array(value) else {
        panic!("a split holds three parts: {value:?}")
    };
    let found = array(found)
        .iter()
        .map(|item| {
            let [kind, name, block] = array(item) else {
                panic!("an item holds three parts: {item:?}")
            };
            (text(kind).into(), text(name).into(), texts(block))
        })
        .collect();
    (texts(head), found, texts(tail))
}

#[test]
fn items_refuses_what_it_cannot_split() {
    let split: Vec<Value> = refusals("prune")
        .into_iter()
        .filter(refuses_the_split)
        .collect();
    assert_eq!(split.len(), 52);
    for row in &split {
        prune_row("items_refuses_what_it_cannot_split", row);
    }
    let rows = refusals("items");
    assert_eq!(rows.len(), 10);
    for row in &rows {
        let model = text(field(row, "model"));
        let found = items(model, "stray");
        match text(field(row, "result")) {
            "ValueError" => assert_eq!(
                found.unwrap_err().to_string(),
                "stray: the model holds no line that closes its module"
            ),
            "StopIteration" => assert_eq!(
                found.unwrap_err().to_string(),
                "stray: the model holds no line that opens a module"
            ),
            _ => expect(row, found.map(owned), split_value),
        }
    }
    let two_spans = [
        (
            "module stray {\n  val a = 1 /* one\n   two */\n  val b = 2 /* three\nbad */\n}\n",
            "continues onto a line not indented past two spaces: 'bad */'",
        ),
        (
            "module stray {\n  val a = 1 /* one\n   two */\n  val b = \"open\n}\n",
            "has no end: '  val b = \"open'",
        ),
    ];
    for (model, refusal) in two_spans {
        assert_eq!(
            items(model, "stray").unwrap_err().to_string(),
            format!("stray: the model holds a string or a block comment that {refusal}")
        );
    }
}

fn subject(row: &Value) -> Case {
    let Value::String(name) = field(row, "case") else {
        return stray(field(row, "fields"));
    };
    let name = name.to_str().unwrap();
    let all = family_cases().unwrap();
    let case = all.iter().find(|c| c.fields().name == name).unwrap();
    match field(row, "mutations") {
        Value::Null => case.clone(),
        mutations => {
            let mut f = case.fields().clone();
            f.mutations = pairs(mutations);
            Case::try_from(f).unwrap()
        }
    }
}

fn digests(texts: &InputTexts) -> Vec<(String, String)> {
    texts
        .iter()
        .map(|(name, text)| (name.clone(), digest(text)))
        .collect()
}

fn row_holds(
    case: &Case,
    recorded: &[(String, String)],
    source: &Path,
    same: bool,
) -> Result<(), String> {
    recorded_tests::row_holds(case, recorded, source, "standbys.qnt", same)
}

fn inputs_row(label: &str, row: &Value) {
    let case = subject(row);
    let Value::String(model) = field(row, "model") else {
        if field(row, "missing") == &Value::Bool(true) {
            let root = Scratch::new("standbys-missing");
            let path = root.0.join("standbys.qnt");
            let refusal = inputs(&case, &root.0).unwrap_err().to_string();
            assert_eq!(text(field(row, "result")), "FileNotFoundError");
            assert!(refusal.starts_with(&format!("{}: No such file", path.display())));
            return;
        }
        if text(field(row, "result")) == "ok" {
            let same = *RECORDED_MODEL;
            if !same {
                let row = crate::python::repr(row);
                eprintln!("{label}: passed over the digest of standbys.qnt of the row {row}");
            }
            let recorded = pairs(field(row, "value"));
            return row_holds(&case, &recorded, &source(), same).unwrap();
        }
        if passed_over(label, row) {
            return;
        }
        let found = inputs(&case, &source()).map(|texts| digests(&texts));
        return expect(row, found, pairs);
    };
    let root = Scratch::new("standbys-model");
    let path = root.0.join("standbys.qnt");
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
        object(value)
            .iter()
            .map(|(name, text)| (name.to_str().unwrap().into(), self::text(text).into()))
            .collect()
    });
}

fn mutates(row: &Value) -> bool {
    !subject(row).fields().mutations.is_empty()
}

#[test]
fn a_case_enters_by_its_own_names() {
    let rows = refusals("entries");
    assert_eq!(rows.len(), 9);
    for row in &rows {
        let names: Vec<String> = entries(&subject(row), None).into_iter().collect();
        expect(row, Ok(names), texts);
    }
    let rows: Vec<Value> = refusals("inputs")
        .into_iter()
        .filter(|row| !mutates(row))
        .collect();
    assert_eq!(rows.len(), 13);
    for row in &rows {
        inputs_row("a_case_enters_by_its_own_names", row);
    }
}

#[test]
fn each_mutation_changes_the_instance() {
    let rows: Vec<Value> = refusals("inputs").into_iter().filter(mutates).collect();
    assert_eq!(rows.len(), 15);
    for row in &rows {
        inputs_row("each_mutation_changes_the_instance", row);
    }
    let rows = refusals("mutated");
    assert_eq!(rows.len(), 5);
    for row in &rows {
        let model = text(field(row, "model"));
        let mutations = pairs(field(row, "mutations"));
        expect(row, mutated("stray", model.to_owned(), &mutations), |v| {
            text(v).into()
        });
    }
    let model = "module stray {\n  const N: int\n  pure def used(): int = 1\n  val safety = used() > 0\n  \
                 action init = true\n  action step = true\n}\n";
    let source = made_source("standbys-second", model);
    let chain = [
        r#"["val safety = used() > 0", "val safety = used() > 1"]"#,
        r#"["def used(): int = 1", "def used(): int = 5"]"#,
        r#"["int = 5", "int = 6"]"#,
    ];
    let given = |edits: &[&str]| {
        let fields = format!(r#"{{"mutations": [{}]}}"#, edits.join(", "));
        let case = stray(&json::parse_unique(&fields).unwrap());
        inputs(&case, &source.0).map(|texts| texts.len())
    };
    assert_eq!(given(&chain[..2]).unwrap(), 2);
    assert_eq!(
        given(&chain).unwrap_err().to_string(),
        "stray: mutation 2 cannot be left out: a later mutation needs it"
    );
}

fn os_texts(argv: &[OsString]) -> Vec<String> {
    argv.iter()
        .map(|arg| arg.to_str().unwrap().into())
        .collect()
}

#[test]
fn each_added_case_shares_a_recorded_argv_and_renders_the_input_texts_of_its_row() {
    let all = family_cases().unwrap();
    let rows = member("argv");
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for [name, recorded, copy, instance] in ADDED {
        let case = all.iter().find(|c| c.fields().name == name).unwrap();
        let row = rows.iter().map(array).find(|row| text(&row[0]) == recorded);
        let found = DISPATCH.command(case, quint, evidence, Some(1), None);
        assert_eq!(os_texts(&found.unwrap()), texts(&row.unwrap()[1]), "{name}");
        let held = [("standbys.qnt", copy), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        row_holds(case, &held, &source(), *RECORDED_MODEL).unwrap();
    }
}

#[test]
fn every_case_gives_its_recorded_argv_and_texts() {
    let all = recorded_cases();
    let named = |name: &str| all.iter().find(|c| c.fields().name == name).unwrap();
    let names = |rows: &[Value]| -> Vec<String> {
        rows.iter()
            .map(|row| text(&array(row)[0]).to_owned())
            .collect()
    };
    let listed: Vec<String> = all.iter().map(|c| c.fields().name.clone()).collect();
    let rows = member("argv");
    assert_eq!(names(&rows), listed);
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an argv row holds a name and its argv: {row:?}")
        };
        let found = DISPATCH.command(named(text(name)), quint, evidence, Some(1), None);
        assert_eq!(os_texts(&found.unwrap()), texts(recorded), "{name:?}");
    }
    let rows = member("inputs");
    let admitted: Vec<String> = listed
        .iter()
        .filter(|name| *name != "standbys-replay")
        .cloned()
        .collect();
    assert_eq!(admitted.len(), 251);
    assert_eq!(names(&rows), admitted);
    for row in &rows {
        let [name, recorded] = array(row) else {
            panic!("an inputs row holds a name and its texts: {row:?}")
        };
        let same = *RECORDED_MODEL;
        if !same {
            eprintln!("{name:?}: passed over the digest of standbys.qnt");
        }
        row_holds(named(text(name)), &pairs(recorded), &source(), same).unwrap();
    }
    let expected = json::parse_unique(include_str!("writer_recorded.json")).unwrap();
    let replay = DISPATCH
        .inputs(named("standbys-replay"), &source())
        .unwrap();
    assert_eq!(digests(&replay), pairs(field(&expected, "replay_inputs")));
    let rows = refusals("command");
    assert_eq!(rows.len(), 10);
    for row in &rows {
        let port = match field(row, "port") {
            Value::Null => None,
            port => Some(u16::try_from(count(port)).unwrap()),
        };
        let case = stray(field(row, "fields"));
        let found = argv(&case, quint, evidence, port, None).map(|argv| os_texts(&argv));
        if array(field(row, "value")).contains(&Value::Null) {
            let refusal = found.unwrap_err().to_string();
            assert_eq!(refusal, "stray: the standbys command names no invariant");
            continue;
        }
        expect(row, found, texts);
    }
}

#[test]
fn two_checks_of_one_turn_stand_in_text_order() {
    let recipe = vec!["init".to_owned(), "step".to_owned()];
    let checks: &[(i64, &str)] = &[(2, "later"), (1, "zeta"), (1, "alpha")];
    let runs: Vec<RunRow> = vec![("tie", recipe, "done", checks, None)];
    let made = cases(&runs, &[], &[]).unwrap();
    let run = made
        .iter()
        .find(|c| c.fields().name == "standbys-run-tie")
        .unwrap();
    assert_eq!(
        run.fields().extra,
        "  val runSafety = safety and (turn == 2 implies (done)) and (turn == 1 implies (alpha)) \
         and (turn == 1 implies (zeta)) and (turn == 2 implies (later))\n"
    );
}

#[test]
fn the_argv_carries_the_callers_executable_directory_and_port() {
    let all = family_cases().unwrap();
    let named = |name: &str| all.iter().find(|c| c.fields().name == name).unwrap();
    let (quint, evidence) = (OsStr::new("/opt/pin/quint"), Path::new("runs/../kept/case"));
    let verify = DISPATCH.command(named("standbys-safety"), quint, evidence, Some(4711), None);
    assert_eq!(
        os_texts(&verify.unwrap()),
        [
            "/opt/pin/quint",
            "verify",
            "case.qnt",
            "--main",
            "standbysCase",
            "--server-endpoint",
            "127.0.0.1:4711",
            "--backend",
            "tlc",
            "--tlc-config",
            "runs/../kept/case/tlc.json",
            "--invariant",
            "safety",
        ]
    );
    let typecheck = DISPATCH.command(named("standbys-typecheck"), quint, evidence, None, None);
    assert_eq!(
        os_texts(&typecheck.unwrap()),
        ["/opt/pin/quint", "typecheck", "standbys.qnt"]
    );
}

const MADE: &str = "module stray {\n  const N: int\n  pure def used(): int = 1\n  val safety = used() > 0\n  \
                    action init = true\n  action step = true\n}\n";

fn made_source(label: &str, model: &str) -> Scratch {
    let root = Scratch::new(label);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.0.join("standbys.qnt"))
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

fn made_mutant() -> Case {
    let mutations = r#"{"mutations": [["def used(): int = 1", "def used(): int = 2"]]}"#;
    stray(&json::parse_unique(mutations).unwrap())
}

#[test]
fn a_changed_model_that_lacks_a_mutation_s_target_still_holds_the_row_s_case_text() {
    let case = made_mutant();
    let recorded = made_source("standbys-held", MADE);
    let row = digests(&DISPATCH.inputs(&case, &recorded.0).unwrap());
    let changed = MADE.replace("used(): int = 1", "used(): int = 3");
    let changed = made_source("standbys-held-changed", &changed);
    assert_eq!(
        DISPATCH.inputs(&case, &changed.0).unwrap_err().to_string(),
        "stray: mutation target is not unique"
    );
    assert_eq!(row_holds(&case, &row, &changed.0, false), Ok(()));
    assert_eq!(
        row_holds(&case, &wrong(&row, "case.qnt"), &changed.0, false),
        Err("stray: case.qnt differs from its recorded digest".into())
    );
    let full = r#"{"mutations": [["def used(): int = 1", "def used(): int = 2"]],
        "settings": {"CAP": "4", "BOUND": "2"}, "recipe": ["init", "step"], "extra": "  val other = used()\n"}"#;
    let full = stray(&json::parse_unique(full).unwrap());
    let full_row = digests(&DISPATCH.inputs(&full, &recorded.0).unwrap());
    assert_ne!(full_row[1], row[1]);
    assert_eq!(row_holds(&full, &full_row, &changed.0, false), Ok(()));
    assert_eq!(
        row_holds(&full, &row, &changed.0, false),
        Err("stray: case.qnt differs from its recorded digest".into())
    );
    let unsplit = MADE.replace("  val safety", "  nondet h = 1\n  val safety");
    let unsplit = made_source("standbys-held-unsplit", &unsplit);
    assert_eq!(
        row_holds(&case, &row, &unsplit.0, false),
        Err(
            "stray: the model holds a module-level line that opens no item: '  nondet h = 1'"
                .into()
        )
    );
}

#[test]
fn equal_model_blobs_hold_a_row_to_its_model_digest_and_other_blobs_pass_it_over() {
    let case = made_mutant();
    let source = made_source("standbys-blobs", MADE);
    let file = source.0.join("standbys.qnt");
    let recorded = blob_id::<sha1::Sha1>(MADE.as_bytes());
    let another = blob_id::<sha1::Sha1>(b"module other {}\n");
    assert_eq!(other_blob(&file, &recorded), None);
    assert_eq!(other_blob(&file, &another), Some(recorded.clone()));
    let row = digests(&DISPATCH.inputs(&case, &source.0).unwrap());
    let wrong = wrong(&row, "standbys.qnt");
    let same = other_blob(&file, &recorded).is_none();
    assert_eq!(row_holds(&case, &row, &source.0, same), Ok(()));
    assert_eq!(
        row_holds(&case, &wrong, &source.0, same),
        Err("stray: standbys.qnt differs from its recorded digest".into())
    );
    let same = other_blob(&file, &another).is_none();
    assert_eq!(row_holds(&case, &wrong, &source.0, same), Ok(()));
    let skipped = |same| passes_over(same, "control", &Value::Null);
    assert_eq!((skipped(true), skipped(false)), (false, true));
}

#[test]
fn a_folded_module_declaration_is_refused_but_local_bindings_stay() {
    let keep = BTreeSet::from(["first".into()]);
    for body in [
        "  val first = 1 val dropped = 2",
        "  action first = all { true } pure def dropped(x) = x",
        "  val first = 1 val (left, right) = (2, 3)",
        "  val first = 1 assume true",
        "  val first = 1 temporal later = true",
        "  val first = 1 import Other.*",
        "  val first = 1 run later = true",
        "  val first = 1 export Other.*",
        "  val first = 1 val\n    dropped = 2",
        "  action first = all {\n    true\n  } val dropped = 2",
    ] {
        let model = format!("module standbys {{\n{body}\n}}\n");
        assert!(
            prune(&model, &keep, "standbys", Names::Shared)
                .unwrap_err()
                .0
                .starts_with("standbys: the model holds a second declaration on an item's line:"),
            "{body}"
        );
    }
    for body in [
        "  pure def first(): int =\n    val local = 1\n    local",
        "  val first = (val local = 1; local)",
        "  val first = val local = 1; local",
        "  action first = all {\n    val local = true\n    local\n  }",
        "  val first = \"val literal\" // pure def comment",
    ] {
        let model = format!("module standbys {{\n{body}\n}}\n");
        assert_eq!(
            prune(&model, &keep, "standbys", Names::Shared).unwrap(),
            model,
            "{body}"
        );
    }
}

#[test]
fn the_model_gate_reads_true_on_the_recorded_model_and_false_on_a_changed_copy() {
    let tree = super::super::sweep_tests::source_text(&source(), "standbys.qnt");
    let recorded = blobs(RECORDED).unwrap();
    let recorded = &recorded.iter().find(|(path, _)| path == MODEL).unwrap().1;
    let holds = blob_id::<sha1::Sha1>(tree.as_bytes()) == *recorded;
    assert_eq!(
        (*RECORDED_MODEL, model_gate(RECORDED, &source())),
        (holds, holds)
    );
    let changed = changed_copy(&tree, recorded);
    let copy = made_source("standbys-gate", &changed);
    assert!(!model_gate(RECORDED, &copy.0));
    let other = blob_id::<sha1::Sha1>(changed.as_bytes());
    let document = RECORDED.replacen(recorded.as_str(), &other, 1);
    assert!(model_gate(&document, &copy.0));
    assert!(!model_gate(&document, &source()));
}

fn fifo(label: &str) -> Scratch {
    let root = Scratch::new(label);
    let path = root.0.join("standbys.qnt");
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
    root
}

fn read_within_bound(source: &Path) -> Result<String, String> {
    let (sent, received) = std::sync::mpsc::channel();
    let source = source.to_owned();
    std::thread::spawn(move || sent.send(model(&source, "standbys.qnt")));
    let found = received.recv_timeout(Duration::from_secs(30));
    found
        .expect("the reader returns within 30 seconds")
        .map_err(|refusal| refusal.to_string())
}

#[test]
fn the_model_reader_refuses_a_fifo_with_or_without_a_writer_and_reads_a_regular_file() {
    let text = "module stray {}\n";
    let regular = made_source("standbys-regular", text);
    assert_eq!(read_within_bound(&regular.0), Ok(text.to_owned()));
    let refused = |root: &Scratch| {
        let path = root.0.join("standbys.qnt");
        Err(format!("{}: not a regular file", path.display()))
    };
    let unwritten = fifo("standbys-fifo");
    assert_eq!(read_within_bound(&unwritten.0), refused(&unwritten));
    let written = fifo("standbys-fifo-written");
    let mut writer = OpenOptions::new()
        .read(true)
        .write(true)
        .open(written.0.join("standbys.qnt"))
        .unwrap();
    writer.write_all(text.as_bytes()).unwrap();
    assert_eq!(read_within_bound(&written.0), refused(&written));
    drop(writer);
}

#[test]
fn a_model_past_the_limit_is_refused_with_the_file_s_name() {
    use crate::quint_check::FIXTURE_LIMIT;
    let root = made_source("standbys-limit", "");
    let path = root.0.join("standbys.qnt");
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    let length = || {
        let read = model(&root.0, "standbys.qnt");
        read.map(|text| text.len())
            .map_err(|refusal| refusal.to_string())
    };
    file.set_len(FIXTURE_LIMIT).unwrap();
    assert_eq!(length(), Ok(usize::try_from(FIXTURE_LIMIT).unwrap()));
    file.set_len(FIXTURE_LIMIT + 1).unwrap();
    let refusal = format!(
        "{}: the file holds more than {FIXTURE_LIMIT} bytes",
        path.display()
    );
    assert_eq!(length(), Err(refusal));
}

#[cfg(target_os = "linux")]
#[test]
fn a_model_whose_read_passes_the_limit_behind_a_smaller_reported_length_is_refused() {
    use crate::quint_check::FIXTURE_LIMIT;
    // The kernel reports a length of zero for the regular file `/proc/self/pagemap`, whose read
    // serves eight bytes for each page of the address space.
    let pagemap = fs::metadata("/proc/self/pagemap").unwrap();
    assert!(pagemap.is_file() && pagemap.len() == 0);
    // The heap limit ends a read that passes twice the limit with `OutOfMemory`.
    let twice = usize::try_from(2 * FIXTURE_LIMIT).unwrap();
    let refusal = crate::heap::limited(twice, || {
        let read = model(Path::new("/proc/self"), "pagemap");
        read.err().map(|refusal| refusal.to_string())
    });
    let past = "/proc/self/pagemap: the file holds more bytes than its bound";
    assert_eq!(refusal.as_deref(), Some(past));
}

fn lined(lines: usize) -> String {
    let blank = "\n".repeat(lines - 3);
    format!("module stray {{\n  val a = 1\n{blank}}}")
}

fn split_lines(text: &str) -> Result<usize, String> {
    let Items { head, found, tail } = items(text, "stray").map_err(|refusal| refusal.0)?;
    let held: usize = found.iter().map(|item| item.lines.len()).sum();
    Ok(head.len() + held + tail.len())
}

#[test]
fn a_model_of_more_lines_than_the_bound_is_refused_and_the_bound_of_lines_is_split() {
    let bound = 262_144;
    let more = "stray: the model holds more than 262144 lines".to_owned();
    assert_eq!(split_lines(&lined(bound)), Ok(bound));
    assert_eq!(split_lines(&lined(bound + 1)), Err(more.clone()));
    assert_eq!(split_lines(&"\n".repeat(bound)), Err(more.clone()));
    let pruned = prune(&lined(bound + 1), &BTreeSet::new(), "stray", Names::Shared);
    assert_eq!(pruned.unwrap_err().0, more);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn the_line_table_asks_for_no_more_than_the_bound_of_slices_and_reports_a_refused_reservation() {
    let text = lined(6_000_000);
    // The heap limit rejects line-table allocations larger than 262,144 slices.
    let full = 262_144 * size_of::<&str>();
    let split = crate::heap::limited(full, || split_lines(&text));
    let more = "stray: the model holds more than 262144 lines".to_owned();
    assert_eq!(split, Err(more));
    let split = crate::heap::limited(64 * size_of::<&str>(), || split_lines(&lined(100)));
    let unreserved = "stray: out of memory for the model's lines";
    assert_eq!(split, Err(unreserved.to_owned()));
}

#[test]
fn a_blanked_copy_that_finds_no_room_is_refused_for_the_case_and_noted() {
    use crate::quint_check::dispatch::unreserved;
    let long = format!("module stray {{\n  val a = \"{}\"\n}}", "x".repeat(1 << 20));
    assert_eq!(split_lines(&long), Ok(3));
    assert!(!unreserved());
    let split = crate::heap::limited(1 << 19, || split_lines(&long));
    let unroomed = "stray: out of memory for the model's text";
    assert_eq!(split, Err(unroomed.to_owned()));
    assert!(unreserved());
}
