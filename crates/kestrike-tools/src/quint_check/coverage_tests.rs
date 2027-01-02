//! Each recorded case row holds the case's fields, its argv and the names of its input texts with
//! their SHA-256 digests. `compare` checks every name and argv, and the digest of each text that
//! `holds` admits.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::dispatch::Family;
use super::super::keyops::tests::bound;
use super::super::{Case, DISPATCH, InputTexts, Refusal, Traces, names_tests, recorded_tests};
use super::super::{CaseFields, Command, forms};
use super::FAMILY;
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest as hex;
use crate::text::Text;

pub(in crate::quint_check) struct Recorded {
    pub(in crate::quint_check) cases: Vec<Value>,
    pub(in crate::quint_check) refusals: Vec<Value>,
    pub(in crate::quint_check) held: BTreeSet<String>,
    pub(in crate::quint_check) passed: Vec<String>,
}

pub(in crate::quint_check) fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn is_digest(pin: &str) -> bool {
    pin.len() == 64 && pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn copied_unmutated(cases: &[Value], name: &str, tree: &[u8]) -> bool {
    if tree.contains(&b'\r') {
        return false;
    }
    let digest = hex(tree);
    cases.iter().map(object).any(|row| {
        let declared = object(row.get("fields").unwrap());
        text(declared.get("command").unwrap()) == "typecheck"
            && array(declared.get("mutations").unwrap()).is_empty()
            && array(row.get("texts").unwrap()).iter().any(|pair| {
                matches!(array(pair), [file, copy] if text(file) == name && text(copy) == digest)
            })
    })
}

pub(in crate::quint_check) fn recorded(document: &str, module: &str, models: &[&str]) -> Recorded {
    recorded_from(document, module, models, &source())
}

pub(in crate::quint_check) fn recorded_from(
    document: &str,
    module: &str,
    models: &[&str],
    source: &Path,
) -> Recorded {
    let rows = |member| recorded_tests::rows(document, member).unwrap();
    let Value::Object(doc) = json::parse_unique(document).unwrap() else {
        panic!("the recording is an object")
    };
    let head = object(doc.get("recorded").unwrap());
    assert_eq!(
        text(head.get("module").unwrap()),
        module,
        "the recording names another blob of the family's module"
    );
    let pins = rows("models");
    let names: Vec<&str> = pins
        .iter()
        .map(|model| match array(model) {
            [name, Value::String(_)] => text(name),
            _ => panic!("a model row is a name and a digest: {model:?}"),
        })
        .collect();
    assert_eq!(names, models, "the recording pins other models");
    let cases = rows("cases");
    let mut held = BTreeSet::new();
    let mut passed = Vec::new();
    for (name, model) in names.into_iter().zip(&pins) {
        let digest = text(&array(model)[1]);
        assert!(is_digest(digest), "{name}: its pin is no SHA-256: {digest}");
        let mut tree = crate::quint_check::sweep_tests::read_bytes(source, name).unwrap();
        if name != "joins.qnt" {
            tree.truncate(forms::opening_end(&tree));
        }
        if hex(&tree) == digest {
            held.insert(name.to_owned());
            continue;
        }
        assert!(
            !copied_unmutated(&cases, name, &tree),
            "{name}: its pin {digest} is not the SHA-256 of the tree's model, whose text the typecheck row holds"
        );
        passed.push(name.to_owned());
    }
    Recorded {
        cases,
        refusals: rows("refusals"),
        held,
        passed,
    }
}

fn strings(argv: &[OsString]) -> Vec<&str> {
    argv.iter().map(|arg| arg.to_str().unwrap()).collect()
}

pub(in crate::quint_check) fn compare(
    cases: &[Case],
    rows: &[Value],
    holds: impl Fn(&str) -> bool,
    inputs: impl Fn(&Case) -> Result<InputTexts, Refusal>,
    command: impl Fn(&Case) -> Result<Vec<OsString>, Refusal>,
) -> Result<(), String> {
    if cases.len() != rows.len() {
        return Err(format!("{} cases against {} rows", cases.len(), rows.len()));
    }
    for (case, row) in cases.iter().zip(rows) {
        let row = object(row);
        let name = &case.fields().name;
        let declared = object(row.get("fields").unwrap());
        assert_eq!(declared.len(), 16, "{name}");
        let want = fields(row.get("fields").unwrap());
        if case.fields() != &want {
            return Err(format!("{name}: {:?} differs from {want:?}", case.fields()));
        }
        let argv = command(case).map_err(|e| e.to_string())?;
        let recorded: Vec<&str> = array(row.get("argv").unwrap()).iter().map(text).collect();
        if strings(&argv) != recorded {
            return Err(format!("{name}: argv {argv:?} differs from {recorded:?}"));
        }
        let texts = inputs(case).map_err(|e| e.to_string())?;
        let recorded = array(row.get("texts").unwrap());
        if texts.len() != recorded.len() {
            return Err(format!(
                "{name}: {} texts against {}",
                texts.len(),
                recorded.len()
            ));
        }
        for ((file, body), row) in texts.iter().zip(recorded) {
            let [want, digest] = array(row) else {
                panic!("a text row is a name and a digest: {row:?}")
            };
            let digest = text(digest);
            assert!(
                is_digest(digest),
                "{name}: the digest of {file} is no SHA-256"
            );
            if file != text(want) || holds(file) && hex(body.as_bytes()) != digest {
                return Err(format!("{name}: text {file} differs from the row {row:?}"));
            }
        }
    }
    Ok(())
}

fn notices(recorded: &Recorded) -> Vec<String> {
    let notice = |name| {
        format!(
            "{name}: the tree's digest differs from the recording; its copies' digests are passed over"
        )
    };
    recorded.passed.iter().map(notice).collect()
}

/// Holds the family's cases to their recorded rows. A case of `added_cases.json` has no row and is left out.
pub(in crate::quint_check) fn holds_recording(
    family: &Family,
    direct: &[Case],
    recorded: &Recorded,
    holds: impl Fn(&str) -> bool + Copy,
) {
    for notice in notices(recorded) {
        println!("{notice}");
    }
    let owner = &direct[0].fields().family;
    for model in &recorded.held {
        recorded_tests::stands(owner, model, true).unwrap();
    }
    for model in &recorded.passed {
        recorded_tests::stands(owner, model, false).unwrap();
    }
    let source = source();
    let evidence = Path::new("/evidence");
    let quint = OsStr::new("quint");
    let recorded_of = |cases: &[Case]| -> Vec<Case> {
        let held = |case: &&Case| !names_tests::added(&case.fields().name);
        cases.iter().filter(held).cloned().collect()
    };
    compare(
        &recorded_of(direct),
        &recorded.cases,
        holds,
        |case| (family.inputs)(case, &source),
        |case| (family.argv)(case, quint, evidence, Some(1), None),
    )
    .unwrap();
    let mut listed = DISPATCH.cases(&source).unwrap();
    listed.retain(|case| case.fields().family == direct[0].fields().family);
    listed.retain(|case| !names_tests::added(&case.fields().name));
    let through = |rows: &[Value]| {
        compare(
            &listed,
            rows,
            holds,
            |case| DISPATCH.inputs(case, &source),
            |case| DISPATCH.command(case, quint, evidence, Some(1), None),
        )
    };
    through(&recorded.cases).unwrap();
    let mut changed = recorded.cases.clone();
    let Some(Value::Object(row)) = changed.last_mut() else {
        panic!("the recording holds a case row")
    };
    let Some(Value::Array(argv)) = row.get_mut("argv") else {
        panic!("a case row holds its argv")
    };
    argv.push(Value::String(Text::from("--changed")));
    assert!(through(&changed).unwrap_err().contains("argv"));
    let mut changed = recorded.cases.clone();
    let Some(Value::Object(row)) = changed.last_mut() else {
        panic!("the recording holds a case row")
    };
    let Some(Value::Array(texts)) = row.get_mut("texts") else {
        panic!("a case row holds its texts")
    };
    let Some(Value::Array(pair)) = texts.iter_mut().find(|pair| holds(text(&array(pair)[0])))
    else {
        println!("no text of the last row is held; the digest control is passed over");
        return;
    };
    let file = text(&pair[0]).to_owned();
    pair[1] = Value::String(Text::from("0".repeat(64).as_str()));
    assert!(
        through(&changed)
            .unwrap_err()
            .contains(&format!("text {file}"))
    );
}

pub(in crate::quint_check) fn probes(family: &str) -> Vec<CaseFields> {
    let probe =
        |command, invariant: Option<&str>, temporal: Option<&str>, step: Option<&str>| CaseFields {
            command,
            invariant: invariant.map(Into::into),
            temporal: temporal.map(Into::into),
            step: step.map(Into::into),
            family: family.into(),
            ..CaseFields::new("stray")
        };
    let mut probes = Vec::new();
    for command in [Command::Replay, Command::Simulate] {
        probes.push(probe(command, None, None, None));
        probes.push(probe(command, Some("safety"), None, None));
        probes.push(probe(command, Some("safety"), None, Some("next")));
    }
    probes.push(probe(Command::Tlc, None, Some("live"), None));
    probes.push(probe(Command::Tlc, Some(""), Some("live"), None));
    probes.push(probe(Command::Tlc, Some(""), Some("live"), Some("next")));
    probes
}

pub(in crate::quint_check) fn command_row(recorded: &Recorded, probe: &CaseFields) -> Value {
    let declares = |row: &&Value| {
        let row = object(row);
        text(row.get("op").unwrap()) == "command" && &fields(row.get("fields").unwrap()) == probe
    };
    recorded.refusals.iter().find(declares).unwrap().clone()
}

pub(in crate::quint_check) fn with_result(mut row: Value, result: Value) -> Value {
    let Value::Object(members) = &mut row else {
        panic!("a refusal row is an object")
    };
    *members.get_mut("result").unwrap() = result;
    row
}

pub(in crate::quint_check) fn command_failure(
    refusals: Vec<Value>,
    family: &str,
    probes: &[CaseFields],
) -> String {
    let changed = Recorded {
        cases: Vec::new(),
        refusals,
        held: BTreeSet::new(),
        passed: Vec::new(),
    };
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        recorded_commands_give_the_scripts_argv_or_refuse(&changed, family, probes)
    }))
    .unwrap_err();
    refused.downcast_ref::<String>().unwrap().clone()
}

/// For a `tlc` probe with a nonempty step and no invariant, a family whose argv holds the step
/// under a named invariant records the script's argv, and a family whose argv drops the step
/// records the script's refusal. The command rows declare `probes`, each once and in the given order. The script gave
/// a stray replay the argv of a search; a family that binds traces gives it the Cargo argv of its replay's test, which
/// the family's own cases hold to the test's name, and refuses a stray replay that names a property or a step. The
/// family `join` refuses it, since its name is that of no projection's replay.
pub(in crate::quint_check) fn recorded_commands_give_the_scripts_argv_or_refuse(
    recorded: &Recorded,
    family: &str,
    probes: &[CaseFields],
) {
    let quint = OsStr::new("quint");
    let evidence = Path::new("/evidence");
    let mut walked = Vec::new();
    for row in recorded.refusals.iter().map(object) {
        if text(row.get("op").unwrap()) != "command" {
            continue;
        }
        let declared = fields(row.get("fields").unwrap());
        assert_eq!(
            declared.family, family,
            "a command row declares the family {family}: {row:?}"
        );
        walked.push(declared.clone());
        let case = Case::try_from(declared.clone()).unwrap();
        let result = DISPATCH.command(&case, quint, evidence, Some(1), None);
        let binds = DISPATCH.family_checks(&case).unwrap().binds_traces;
        if declared.command == Command::Replay && !matches!(binds, Traces::None) {
            let listed = DISPATCH.family_cases(&case, None).unwrap();
            let own = listed
                .iter()
                .find(|case| case.fields().command == Command::Replay);
            let own = DISPATCH.command(own.unwrap(), quint, evidence, Some(1), None);
            let named = (&declared.invariant, &declared.temporal, &declared.step);
            let want = match named {
                (None, None, None) if family == "join" => {
                    Err(Refusal("stray: names no replay of a projection".into()))
                }
                (None, None, None) => own,
                _ => Err(Refusal(
                    "stray: a replay of committed traces checks no invariant, temporal property or step"
                        .into(),
                )),
            };
            assert_eq!(result, want, "{row:?}");
            assert!(
                matches!(row.get("result"), Some(Value::Array(_))),
                "{row:?}"
            );
            continue;
        }
        let no_invariant = format!("stray: the {family} command names no invariant");
        let unnamed = declared.invariant.as_deref().unwrap_or_default().is_empty();
        let step = declared.step.as_deref().filter(|step| !step.is_empty());
        let stepped = declared.command == Command::Tlc && step.is_some();
        let dropped =
            step.map(|step| format!("stray: the {family} command drops the case's step {step}"));
        let keeps = || {
            let named = Case::try_from(CaseFields {
                invariant: Some("safety".into()),
                temporal: None,
                ..declared.clone()
            })
            .unwrap();
            match DISPATCH.command(&named, quint, evidence, Some(1), None) {
                Ok(_) => true,
                Err(refusal) => {
                    assert_eq!(Some(refusal.to_string()), dropped, "{row:?}");
                    false
                }
            }
        };
        let kept = stepped && keeps();
        let script = match row.get("result").unwrap() {
            Value::Array(script) => script,
            sentence => {
                assert!(
                    stepped && unnamed && !kept,
                    "a refusal row declares a tlc case with no invariant and a step the family's argv drops: {row:?}"
                );
                assert_eq!(Some(text(sentence)), dropped.as_deref());
                assert_eq!(result.unwrap_err().to_string(), no_invariant, "{row:?}");
                continue;
            }
        };
        let after = |flag: &str| {
            let at = script
                .iter()
                .position(|v| v == &Value::String(Text::from(flag)));
            at.and_then(|at| script.get(at + 1))
        };
        let empty = Value::String(Text::from(""));
        let hole = match &declared.invariant {
            None => &Value::Null,
            Some(_) => &empty,
        };
        if unnamed && declared.command != Command::Typecheck {
            assert_eq!(after("--invariant"), Some(hole), "{row:?}");
            let named = step.map(|step| Value::String(Text::from(step)));
            assert!(
                !stepped || kept && after("--step") == named.as_ref(),
                "the script refuses a tlc case whose step the family's argv drops: {row:?}"
            );
            assert_eq!(result.unwrap_err().to_string(), no_invariant, "{row:?}");
        } else if after("--step") == Some(&Value::Null) {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("stray: the {family} command names no step"),
                "{row:?}"
            );
        } else {
            let want: Vec<&str> = script.iter().map(text).collect();
            assert_eq!(strings(&result.unwrap()), want, "{row:?}");
        }
    }
    assert_eq!(
        walked, probes,
        "the command rows declare the family's probes, each once and in the recorder's order"
    );
}

const DOCUMENT: &str = include_str!("coverage_recorded.json");
const PREFIX: &str = include_str!("prefix_recorded.json");

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| Recorded {
    cases: Vec::new(),
    refusals: recorded_tests::rows(DOCUMENT, "refusals").unwrap(),
    held: BTreeSet::new(),
    passed: Vec::new(),
});

fn prefix_module() -> &'static str {
    crate::quint_check::sweep_tests::frozen_blob("quint/prefix_check.py")
}

#[test]
fn every_case_gives_the_recorded_fields_argv_and_input_texts_and_each_control_fails() {
    let cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 44 + ADDED.len() + STEPPED.len() + 1);
    recorded_tests::control(DOCUMENT, "coverage", 44);
}

/// One row for each coverage case of `added_cases.json`, in that document's order, but for the
/// cases of [`STEPPED`] and the replay, which stand behind them: the case, a recorded case with the
/// same argv, and SHA-256 digests for the case's `coverage.qnt` and `case.qnt`.
const ADDED: [[&str; 4]; 22] = [
    [
        "coverage-run-repeatRestsOnAcknowledgedWrite",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "d554f9fe350ebc0115ce946c64761b1cc472e4fb6ec01b0d72bcd02988e14d43",
    ],
    [
        "coverage-mutant-repeat-from-coverage",
        "coverage-mutant-ack-on-failed-reply",
        "66302cd98236a9382881a44b6158b86e043dc76961f333dda6f9e797c64a28c5",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-mutant-repeat-on-committed-timeout",
        "coverage-mutant-ack-on-failed-reply",
        "a085607667b1b72481d97c4ecfca5b333262ed5614b2d7496d17195eff5c6f87",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-run-repeatBesideSuccessorsFences",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "3fc97247ec5aa791f083fa7eaa55a784361fca593669524db1d68ffd69c431ad",
    ],
    [
        "coverage-mutant-repeat-without-acknowledged-write",
        "coverage-mutant-ack-on-failed-reply",
        "3e6b66e06b2e6dff7c92acfa7da06c680d96d23eaee288000ec7d35926bf4976",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-run-repeatRestsOnSuccessorsFenceWrite",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "866e762dfcab3f5c6eba6be362983bb088978b1af8f77e14dcca760bad162c8c",
    ],
    [
        "coverage-mutant-repeat-before-fenced",
        "coverage-mutant-ack-on-failed-reply",
        "0ec51081c90ddcf92d4ab6bdd757acef0d3878288d0710e9a74425ec641bb786",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-run-heldEntriesShareOneWrite",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "67a7a09aa0a9848a542ea60cbd064c0282c6fc0639cc4f1620581cc90333542b",
    ],
    [
        "coverage-run-heldBesideAWriteLeavesWithTheNext",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "016e35db913451cafd0b07cf5de337df3feab1752cadbbd771a984d146dd37c0",
    ],
    [
        "coverage-run-answerWaitsForTheWriteThatCarriedIt",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "8db256df6487af721abb8eb1f9e93b3745f7a937846457e14d46eaf4341e4404",
    ],
    [
        "coverage-run-answersBehindTheWithdrawal",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "5e161f26b6edd658f4f868e5ca5dc4e3464bf8d1f158db44146ac92d85daf329",
    ],
    [
        "coverage-mutant-answer-on-a-write-that-did-not-carry-it",
        "coverage-mutant-ack-on-failed-reply",
        "d89138f54a7d7d844766bb96165d6cfb7ed123a420c5b5a13bfe9e5510e81686",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-mutant-answer-on-an-unlearned-commit",
        "coverage-mutant-ack-on-failed-reply",
        "a4cc58964fbf1cc045c32c156c3fbc3b3150f559d5332514768fa7e6fa800bba",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-mutant-hold-leaves-the-resident",
        "coverage-mutant-fill-before-fenced",
        "6f9921b6271b05f015f897e3d984d888e6b8841f11dd49ea7536f01e1371eea7",
        "87de0a6588535b5a892906a5d7c2c2d60c470ea3d3265c5635c4a2fbd36d1017",
    ],
    [
        "coverage-run-purgeSparesTheNewerVersion",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "a5bb4fa6b8b380dc175750a12b0ea94a212e5d5eb2c80fe0d42c478487f7c1c0",
    ],
    [
        "coverage-run-hullTakesTheVersionBetween",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "96fd7fff30e4efd0d259ebb9fd6ed64d342ecc74ed7cb5367b6405e6b4b70c11",
    ],
    [
        "coverage-run-purgeThatSaturatesSparesNothing",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "054e8a6a368321af036dfe096f0f4184bf4177cffb2bbaadee7b3b4b0ec85ff9",
    ],
    [
        "coverage-run-invalidateOverAConditionReread",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "44d02c5cb71f47ca0e869dc135c85e328ac72ea5d4f3e5d4d95da9ed3d0d5ab0",
    ],
    [
        "coverage-run-invalidateOverARejectionReread",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "ed8af9f4f9f28f6e7ba5c7b1729af38f3d9adb128924968b64bae6dc39684dd2",
    ],
    [
        "coverage-run-secondEntryBehindAnUnknownWrite",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "a4111d938d2e05d6090b0b81ee38829e8d25a8b0b860c33bc89bdae00066ad81",
    ],
    [
        "coverage-run-secondEntryAloneBehindAnUnknownWrite",
        "coverage-run-fencedBeforeFirstFill",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "3fb1aaee9a56f42fe313fa0904bdbf7505c008d9260b1e7ce0ee4fcd989307c8",
    ],
    [
        "coverage-mutant-invalidate-past-the-reread",
        "coverage-mutant-fence-unconditional",
        "e56e8c718692ac8d3e026b469d364452bc1fcee84f3bf732e215dddc50895d6f",
        "daad1d4daccf6b418398a8dfa07c1fd149de4ad4f8da41d0dbcb5d1c6877dcf6",
    ],
];

/// One row for each coverage case that searches `stepVersions`, in the order of `added_cases.json`: the
/// case, a recorded case whose argv it shares but for its last word, SHA-256 digests for the case's
/// `coverage.qnt` and `case.qnt`, and the invariant that stands as that last word, ahead of the step.
const STEPPED: [[&str; 5]; 4] = [
    [
        "coverage-safety-versions",
        "coverage-safety",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "daad1d4daccf6b418398a8dfa07c1fd149de4ad4f8da41d0dbcb5d1c6877dcf6",
        "safety",
    ],
    [
        "coverage-safety-versions-successor",
        "coverage-safety",
        "ae1c048f38b3b615afa1c340c2c337f54738f87e3b7bb306d58c02fcb05b27f8",
        "86c0a5d18bd47b81427e977c52904f3775ee70c936f4c34668912f0a764bbeac",
        "safety",
    ],
    [
        "coverage-mutant-spare-foresees-no-hull",
        "coverage-mutant-ack-on-failed-reply",
        "1f46c6959ce6d74ae04417308f8475a992d3bdf5d50bb25c424a04f8a83b3d11",
        "daad1d4daccf6b418398a8dfa07c1fd149de4ad4f8da41d0dbcb5d1c6877dcf6",
        "SparedIsAdmitted",
    ],
    [
        "coverage-mutant-spare-foresees-no-saturation",
        "coverage-mutant-ack-on-failed-reply",
        "3067b6f5dc9fa235c9a6f4ed53a5fecb82716ea8eb502e5e75f7ba126bb7dcda",
        "daad1d4daccf6b418398a8dfa07c1fd149de4ad4f8da41d0dbcb5d1c6877dcf6",
        "SparedIsAdmitted",
    ],
];

#[test]
fn each_added_case_shares_a_recorded_argv_and_renders_the_input_texts_of_its_row() {
    let listed: Vec<&str> = super::super::names_tests::ADDED
        .iter()
        .filter(|case| case.family == "coverage")
        .map(|case| case.name.as_str())
        .collect();
    let mut rows = ADDED.map(|row| row[0]).to_vec();
    rows.extend(STEPPED.map(|row| row[0]));
    rows.push("coverage-replay");
    assert_eq!(listed, rows);
    let inputs = recorded_tests::rows(DOCUMENT, "inputs").unwrap();
    let cases = (FAMILY.module.cases)(None).unwrap();
    let plain = ADDED.map(|row| (row, None));
    let stepped = STEPPED.map(|[name, recorded, model, instance, invariant]| {
        ([name, recorded, model, instance], Some(invariant))
    });
    for ([name, recorded, model, instance], invariant) in plain.into_iter().chain(stepped) {
        let named = |row: &&Value| text(object(row).get("name").unwrap()) == recorded;
        let row = inputs.iter().find(named).expect(recorded);
        let mut argv: Vec<OsString> = array(object(row).get("argv").unwrap())
            .iter()
            .map(|word| text(word).into())
            .collect();
        if let Some(invariant) = invariant {
            *argv.last_mut().unwrap() = invariant.into();
            argv.extend(["--step".into(), "stepVersions".into()]);
        }
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let texts = [("coverage.qnt", model), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let held = recorded_tests::row_holds(case, &texts, &source(), "coverage.qnt", true);
        assert_eq!(held, Ok(()), "{name}");
    }
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED, "coverage", &probes("coverage"));
}

fn stray(f: CaseFields) -> Case {
    Case::try_from(CaseFields {
        family: "coverage".into(),
        ..CaseFields {
            name: "stray".into(),
            ..f
        }
    })
    .unwrap()
}

#[test]
fn the_registered_coverage_line_refuses_unknown_and_inapplicable_settings_and_binds_its_traces() {
    let mut unknown = CaseFields::new("stray");
    unknown.invariant = Some("safety".into());
    unknown.settings.insert("BOUNDS".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(unknown), &source())
            .unwrap_err()
            .to_string(),
        "stray: settings ['BOUNDS'] name no coverage constant"
    );
    let mut typecheck = CaseFields::new("stray");
    typecheck.command = Command::Typecheck;
    typecheck.settings.insert("BOUND".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(typecheck), &source())
            .unwrap_err()
            .to_string(),
        "stray: a typecheck applies no settings"
    );
    let mut replay = CaseFields::new("stray");
    replay.command = Command::Replay;
    let texts = DISPATCH.inputs(&stray(replay), &source()).unwrap();
    let names: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["coverage.qnt", "case.qnt"]);
    assert!(matches!(FAMILY.binds_traces, Traces::Bound(_)));
    let constants = DISPATCH
        .constants(&forms::safety("coverage").unwrap())
        .unwrap();
    assert_eq!(
        constants.entries(),
        &[
            ("BOUND".into(), "9".into()),
            ("TENURES".into(), "2".into()),
            ("FENCED_FIRST".into(), "true".into())
        ]
    );
}

#[test]
fn an_empty_invariant_refuses_as_an_unset_one_and_a_named_one_gives_the_verify_argv() {
    let argv = |invariant: Option<&str>, step: Option<&str>| {
        let mut f = CaseFields::new("stray");
        f.invariant = invariant.map(Into::into);
        f.temporal = Some("live".into());
        if invariant.is_some_and(|p| !p.is_empty()) {
            f.temporal = None;
        }
        f.step = step.map(Into::into);
        DISPATCH.command(
            &stray(f),
            OsStr::new("quint"),
            Path::new("/e"),
            Some(1),
            None,
        )
    };
    for invariant in [None, Some("")] {
        for step in [None, Some("next")] {
            assert_eq!(
                argv(invariant, step).unwrap_err().to_string(),
                "stray: the coverage command names no invariant"
            );
        }
    }
    let named = argv(Some("safety"), None).unwrap();
    assert_eq!(
        strings(&named[named.len() - 2..]),
        ["--invariant", "safety"]
    );
}

/// The family's last case, its one replay, with the fields that a replay has.
fn replay() -> Case {
    let listed = (FAMILY.module.cases)(None).unwrap();
    let replays = |case: &&Case| case.fields().command == Command::Replay;
    assert_eq!(listed.iter().filter(replays).count(), 1);
    let replay = listed.last().unwrap().clone();
    let fields = CaseFields {
        command: Command::Replay,
        family: "coverage".into(),
        ..CaseFields::new("coverage-replay")
    };
    assert_eq!(replay.fields(), &fields);
    replay
}

#[test]
fn the_replay_s_argv_names_its_test_and_its_case_text_binds_the_defaults() {
    let replay = replay();
    let argv = DISPATCH.command(&replay, OsStr::new("quint"), Path::new("/e"), None, None);
    let test = "storage::coverage_replay_tests::generated_coverage_traces_replay";
    assert_eq!(argv, Ok(forms::replay_argv(test)));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    let case = concat!(
        "module coverageCase {\n",
        "  import coverage(BOUND = 9, TENURES = 2, FENCED_FIRST = true).* from \"./coverage\"\n}\n"
    );
    assert_eq!(texts[1], ("case.qnt".into(), case.into()));
}

#[test]
fn the_replay_declares_a_trace_for_each_run_with_its_steps() {
    let steps = [
        16usize, 20, 16, 6, 4, 10, 12, 13, 16, 12, 19, 19, 17, 18, 17, 20, 14, 17, 13, 19, 18,
    ];
    assert_eq!(steps.iter().sum::<usize>(), 316);
    let replay = replay();
    let declared = DISPATCH.replay_steps(&replay).unwrap().unwrap();
    assert_eq!(declared, steps.map(Integer::from));
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    let fixtures = "crates/kestrike/src/storage/coverage_replay_fixtures";
    assert_eq!(
        (declared.directory(), declared.key()),
        (fixtures, "coverage")
    );
    let listed = (FAMILY.module.cases)(None).unwrap();
    let runs = listed
        .iter()
        .filter_map(|case| case.fields().name.strip_prefix("coverage-run-"));
    let runs: Vec<&str> = runs.collect();
    let repeats = [
        "repeatRestsOnAcknowledgedWrite",
        "repeatBesideSuccessorsFences",
        "repeatRestsOnSuccessorsFenceWrite",
        "answerWaitsForTheWriteThatCarriedIt",
        "answersBehindTheWithdrawal",
        "purgeSparesTheNewerVersion",
        "hullTakesTheVersionBetween",
        "purgeThatSaturatesSparesNothing",
    ];
    assert!(repeats.iter().all(|run| runs.contains(run)));
    let runs = runs.into_iter().filter(|run| !repeats.contains(run));
    assert!(declared.traces().iter().map(|trace| trace.name()).eq(runs));
}

#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    let first = "successorRefusesAckedFill";
    bound(
        &replay(),
        (first, "coverage", "coverage.qnt"),
        &["coverage.qnt", "case.qnt"],
    );
}

#[test]
fn the_inputs_refuse_a_missing_or_undecodable_model_and_a_failed_close_and_mutate_the_normalized_text()
 {
    let root = Scratch::new("coverage-read");
    let model = root.0.join("coverage.qnt");
    let mut f = CaseFields::new("stray");
    f.invariant = Some("safety".into());
    let missing = DISPATCH
        .inputs(&stray(f.clone()), &root.0)
        .unwrap_err()
        .to_string();
    assert!(
        missing.starts_with(&format!("{}: ", model.display())),
        "{missing}"
    );
    std::fs::write(&model, [b'a', 0xff]).unwrap();
    let undecodable = DISPATCH
        .inputs(&stray(f.clone()), &root.0)
        .unwrap_err()
        .to_string();
    assert!(undecodable.contains("valid UTF-8"), "{undecodable}");
    let read = |name: &str| super::read(&root.0, name).unwrap_err().to_string();
    assert!(read("coverage.qnt").contains("valid UTF-8"));
    let absent = root.0.join("absent.qnt");
    assert!(read("absent.qnt").starts_with(&format!("{}: ", absent.display())));
    std::fs::write(&model, "module coverage {}\n").unwrap();
    let closed = forms::framed_with(
        &stray(f.clone()),
        &root.0,
        "coverage",
        "BOUND = 9",
        crate::fixtures::case::grouped,
        |path| {
            let failed = |e| Refusal(format!("{}: {e}", path.display()));
            super::super::dispatch::read_model_closing(path, |file| {
                crate::fixtures::close(file)?;
                Err(std::io::Error::other("close failed"))
            })
            .map_err(failed)
        },
    );
    assert_eq!(
        closed.unwrap_err().to_string(),
        format!("{}: close failed", model.display())
    );
    std::fs::write(&model, "one\r\ntwo\rthree\n").unwrap();
    f.mutations = vec![("one\ntwo\nthree".into(), "joined".into())];
    let texts = DISPATCH.inputs(&stray(f.clone()), &root.0).unwrap();
    assert_eq!(texts[0], ("coverage.qnt".into(), "joined\n".into()));
    f.mutations = vec![("one\r\ntwo".into(), "x".into())];
    assert_eq!(
        DISPATCH.inputs(&stray(f), &root.0).unwrap_err().to_string(),
        "stray: mutation target is not unique"
    );
}

#[test]
#[should_panic(expected = "the recording pins other models")]
fn a_recording_that_pins_no_model_fails_the_family() {
    let pin = PREFIX
        .lines()
        .find(|line| line.starts_with("[\"prefix.qnt\""))
        .unwrap();
    let emptied = PREFIX.replacen(pin, "],", 1);
    recorded(&emptied, prefix_module(), &["prefix.qnt"]);
}

#[test]
#[should_panic(expected = "the recording names another blob of the family's module")]
fn a_recording_of_another_blob_of_the_family_module_fails_the_family() {
    let module = prefix_module();
    let other = if module.starts_with('0') { "1" } else { "0" };
    recorded(PREFIX, &format!("{other}{}", &module[1..]), &["prefix.qnt"]);
}

#[test]
fn a_pin_is_sixty_four_lowercase_hexadecimal_digits() {
    let pin = hex(b"model");
    assert!(is_digest(&pin));
    for malformed in ["", &pin[..63], &pin.to_uppercase(), &pin.replace('a', "g")] {
        assert!(!is_digest(malformed), "{malformed}");
    }
    let row = PREFIX
        .lines()
        .find(|line| line.starts_with("[\"prefix.qnt\""))
        .unwrap();
    let shortened = PREFIX.replacen(row, &row.replacen('0', "", 1), 1);
    let refused = std::panic::catch_unwind(|| {
        recorded(&shortened, prefix_module(), &["prefix.qnt"]);
    })
    .unwrap_err();
    let message = refused.downcast_ref::<String>().unwrap();
    assert!(message.contains("its pin is no SHA-256"), "{message}");
}

fn recording_of(model: &str) -> String {
    let row = PREFIX
        .lines()
        .find(|line| line.starts_with("[\"prefix.qnt\""))
        .unwrap();
    let pinned = row.split('"').nth(3).unwrap();
    assert!(is_digest(pinned));
    PREFIX.replace(pinned, &hex(model.as_bytes()))
}

#[test]
fn a_well_formed_pin_of_another_model_fails_while_the_source_holds_the_recorded_model() {
    let root = Scratch::new("coverage-pin");
    let model = "module prefix {}\n";
    std::fs::write(root.0.join("prefix.qnt"), model).unwrap();
    let document = recording_of(model);
    let held = recorded_from(&document, prefix_module(), &["prefix.qnt"], &root.0);
    assert!(held.held.contains("prefix.qnt") && held.passed.is_empty());
    let wrong = hex(b"model");
    let row = document
        .lines()
        .find(|line| line.starts_with("[\"prefix.qnt\""))
        .unwrap();
    let changed = document.replacen(row, &row.replace(&hex(model.as_bytes()), &wrong), 1);
    assert_ne!(changed, document);
    let refused = std::panic::catch_unwind(|| {
        recorded_from(&changed, prefix_module(), &["prefix.qnt"], &root.0);
    })
    .unwrap_err();
    let message = refused.downcast_ref::<String>().unwrap();
    assert!(
        message.contains(&format!("prefix.qnt: its pin {wrong} is not the SHA-256")),
        "{message}"
    );
}

#[test]
fn a_model_that_differs_from_the_recorded_one_in_line_ends_alone_is_passed_over() {
    let root = Scratch::new("coverage-line-ends");
    std::fs::write(root.0.join("prefix.qnt"), "module prefix {}\r\n").unwrap();
    let document = recording_of("module prefix {}\n");
    let passed = recorded_from(&document, prefix_module(), &["prefix.qnt"], &root.0);
    assert!(passed.held.is_empty());
    assert_eq!(passed.passed, ["prefix.qnt"]);
    assert_eq!(notices(&passed).len(), 1);
}

#[test]
fn a_model_edited_with_line_feeds_alone_is_passed_over_where_no_typecheck_row_holds_its_copy() {
    let root = Scratch::new("coverage-line-feeds");
    std::fs::write(root.0.join("prefix.qnt"), "module prefix { }\n").unwrap();
    let document = recording_of("module prefix {}\n");
    let passed = recorded_from(&document, prefix_module(), &["prefix.qnt"], &root.0);
    assert!(passed.held.is_empty());
    assert_eq!(passed.passed, ["prefix.qnt"]);
}

#[test]
fn a_command_row_of_another_family_fails_the_command_comparison() {
    let mut row = RECORDED
        .refusals
        .iter()
        .find(|row| {
            let declared = fields(object(row).get("fields").unwrap());
            declared.command == Command::Simulate && declared.invariant.is_none()
        })
        .unwrap()
        .clone();
    let Value::Object(members) = &mut row else {
        panic!("a refusal row is an object")
    };
    let Some(Value::Object(declared)) = members.get_mut("fields") else {
        panic!("a refusal row holds its fields")
    };
    *declared.get_mut("family").unwrap() = Value::String(Text::from("loss"));
    let message = command_failure(vec![row], "coverage", &[]);
    assert!(
        message.contains("a command row declares the family"),
        "{message}"
    );
}

#[test]
fn the_two_empty_invariant_rows_fail_the_command_comparison_with_their_results_exchanged() {
    let declared = |at: usize| fields(object(&RECORDED.refusals[at]).get("fields").unwrap());
    let empty: Vec<usize> = (0..RECORDED.refusals.len())
        .filter(|&at| {
            text(object(&RECORDED.refusals[at]).get("op").unwrap()) == "command"
                && declared(at).invariant.as_deref() == Some("")
        })
        .collect();
    let [stepless, stepped] = empty[..] else {
        panic!("two command rows declare an empty invariant: {empty:?}")
    };
    assert_eq!(declared(stepless).step, None);
    assert_eq!(declared(stepped).step.as_deref(), Some("next"));
    for (kept, taken, sentence) in [
        (stepless, stepped, "a refusal row declares a tlc case"),
        (
            stepped,
            stepless,
            "the script refuses a tlc case whose step",
        ),
    ] {
        let taken = object(&RECORDED.refusals[taken]).get("result").unwrap();
        let row = with_result(RECORDED.refusals[kept].clone(), taken.clone());
        let message = command_failure(vec![row], "coverage", &[]);
        assert!(message.contains(sentence), "{message}");
    }
}
