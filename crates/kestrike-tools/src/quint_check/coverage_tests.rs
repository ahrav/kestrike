//! Each recorded case row holds the case's fields, its argv and the names of its input texts with
//! their SHA-256 digests. `compare` checks every name and argv, and the digest of each text that
//! `holds` admits.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::dispatch::Family;
use super::super::{Case, DISPATCH, InputTexts, Refusal, recorded_tests};
use super::FAMILY;
use crate::json::{self, Value};
use crate::measure::sha256::hex;
use crate::red_green::tree::blob_id;
use crate::text::Text;

pub(in crate::quint_check) struct Recorded {
    pub(in crate::quint_check) cases: Vec<Value>,
    pub(in crate::quint_check) refusals: Vec<Value>,
    pub(in crate::quint_check) held: BTreeSet<String>,
}

pub(in crate::quint_check) fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

pub(in crate::quint_check) fn recorded(document: &str, module: &[u8]) -> Recorded {
    let runner = blob_id::<sha1::Sha1>(include_bytes!("../../../../quint/check.py"));
    let rows = |member| recorded_tests::rows(document, &runner, member).unwrap();
    let Value::Object(doc) = json::parse_unique(document).unwrap() else {
        panic!("the recording is an object")
    };
    let head = object(doc.get("recorded").unwrap());
    assert_eq!(
        text(head.get("module").unwrap()),
        blob_id::<sha1::Sha1>(module),
        "the recording names another blob of the family's module"
    );
    let mut held = BTreeSet::new();
    for model in rows("models") {
        let [name, digest] = array(&model) else {
            panic!("a model row is a name and a digest: {model:?}")
        };
        let name = text(name);
        if hex(&std::fs::read(source().join(name)).unwrap()) == text(digest) {
            held.insert(name.to_owned());
        } else {
            println!(
                "{name}: the tree's digest differs from the recording; its copies' digests are passed over"
            );
        }
    }
    Recorded {
        cases: rows("cases"),
        refusals: rows("refusals"),
        held,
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
            if file != text(want) || holds(file) && hex(body.as_bytes()) != text(digest) {
                return Err(format!("{name}: text {file} differs from the row {row:?}"));
            }
        }
    }
    Ok(())
}

pub(in crate::quint_check) fn holds_recording(
    family: &Family,
    direct: &[Case],
    recorded: &Recorded,
    holds: impl Fn(&str) -> bool + Copy,
) {
    let source = source();
    let evidence = Path::new("/evidence");
    let quint = OsStr::new("quint");
    compare(
        direct,
        &recorded.cases,
        holds,
        |case| (family.inputs)(case, &source),
        |case| (family.argv)(case, quint, evidence, Some(1), None),
    )
    .unwrap();
    let through = |rows: &[Value]| {
        compare(
            &DISPATCH.family_cases(&direct[0], None).unwrap(),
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
}

pub(in crate::quint_check) fn recorded_commands_give_the_scripts_argv_or_refuse(
    recorded: &Recorded,
) -> usize {
    let mut count = 0;
    for row in recorded.refusals.iter().map(object) {
        if text(row.get("op").unwrap()) != "command" {
            continue;
        }
        count += 1;
        let declared = fields(row.get("fields").unwrap());
        let case = Case::try_from(declared.clone()).unwrap();
        let result = DISPATCH.command(
            &case,
            OsStr::new("quint"),
            Path::new("/evidence"),
            Some(1),
            None,
        );
        let script = array(row.get("result").unwrap());
        if script.contains(&Value::Null) {
            let missing = if declared.invariant.is_none() {
                "invariant"
            } else {
                "step"
            };
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("stray: the {} command names no {missing}", declared.family),
                "{row:?}"
            );
        } else {
            let want: Vec<&str> = script.iter().map(text).collect();
            assert_eq!(strings(&result.unwrap()), want, "{row:?}");
        }
    }
    count
}

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("coverage_recorded.json"),
        include_bytes!("../../../../quint/coverage_check.py"),
    )
});

#[test]
fn every_case_gives_the_recorded_fields_argv_and_instance_and_its_model_copy_while_the_model_is_recorded()
 {
    let cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 44);
    holds_recording(&FAMILY, &cases, &RECORDED, |name| {
        name == "case.qnt" || RECORDED.held.contains(name)
    });
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    assert_eq!(
        recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED),
        7
    );
}
