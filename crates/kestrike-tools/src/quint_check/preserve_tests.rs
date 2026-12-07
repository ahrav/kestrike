//! Each preserve run check requires a turn from 1 through the recipe's length.

use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::coverage::tests::{
    Recorded, holds_recording, recorded, recorded_commands_give_the_scripts_argv_or_refuse, source,
};
use super::super::{CaseFields, DISPATCH};
use super::*;
use crate::json::Value;
use crate::python::hexdigest as hex;

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("preserve_recorded.json"),
        include_bytes!("../../../../quint/preserve_check.py"),
        &["preserve.qnt"],
    )
});

fn refusals(op: &str) -> Vec<&crate::json::Object> {
    RECORDED
        .refusals
        .iter()
        .map(object)
        .filter(|row| text(row.get("op").unwrap()) == op)
        .collect()
}

#[test]
fn every_case_gives_the_recorded_fields_argv_and_instance_and_its_model_copy_while_the_model_is_recorded()
 {
    let cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 82);
    holds_recording(&FAMILY, &cases, &RECORDED, |name| {
        name == "case.qnt" || RECORDED.held.contains(name)
    });
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    assert_eq!(
        recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED),
        9
    );
}

fn stray(at: i64) -> Vec<Run> {
    let mut runs = runs();
    runs.push(row(
        "stray",
        steps(&["fill(0)", "capture"]),
        "true",
        [(at, "true")],
    ));
    runs
}

#[test]
fn a_run_check_outside_its_recipe_refuses() {
    let rows = refusals("runs");
    assert_eq!(rows.len(), 6);
    for row in &rows[..5] {
        let Value::Object(given) = row.get("fields").unwrap() else {
            panic!("a run row names its turn")
        };
        let Value::Integer(at) = given.get("at").unwrap() else {
            panic!("the turn is an integer")
        };
        let at: i64 = at.to_string().parse().unwrap();
        let result = cases_with(&stray(at));
        match row.get("result").unwrap() {
            Value::Array(want) => {
                assert!((1..=2).contains(&at));
                let made: Vec<_> = result
                    .unwrap()
                    .into_iter()
                    .filter(|c| c.fields().name.starts_with("preserve-run-stray"))
                    .collect();
                assert_eq!(made.len(), want.len());
                for (case, want) in made.iter().zip(want) {
                    assert_eq!(case.fields(), &fields(want));
                }
            }
            sentence => {
                assert!(!(1..=2).contains(&at));
                assert!(text(sentence).contains("outside its recipe"));
                assert_eq!(result.unwrap_err().to_string(), text(sentence));
            }
        }
    }
    let absent = rows[5];
    assert_eq!(text(absent.get("result").unwrap()), "KeyError: 'chainABC'");
    let mut runs = runs();
    runs.retain(|run| run.name != "chainABC");
    assert_eq!(
        cases_with(&runs).unwrap_err().to_string(),
        "preserve-run-chainABC-no-end: no run is named chainABC"
    );
}

fn stray_case(mutations: &[(&str, &str)]) -> Case {
    Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        mutations: mutations
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect(),
        ..declared("preserve", "stray".into())
    })
    .unwrap()
}

#[test]
fn a_preserve_mutation_target_absent_repeated_or_removed_refuses() {
    let first = ("pure val END = true", "pure val END = false");
    let texts = DISPATCH.inputs(&stray_case(&[first]), &source()).unwrap();
    assert_eq!(texts[0].0, "preserve.qnt");
    assert!(texts[0].1.contains("pure val END = false"));
    for mutations in [
        &[("no such text", "x")][..],
        &[("st.srv", "x")],
        &[first, first],
    ] {
        assert_eq!(
            DISPATCH
                .inputs(&stray_case(mutations), &source())
                .unwrap_err()
                .to_string(),
            "stray: mutation target is not unique"
        );
    }
    let rows = refusals("inputs");
    assert_eq!(rows.len(), 4);
    for row in rows {
        let case = Case::try_from(fields(row.get("fields").unwrap())).unwrap();
        let result = DISPATCH.inputs(&case, &source());
        match row.get("result").unwrap() {
            Value::Array(want) => {
                let texts = result.unwrap();
                assert_eq!(texts.len(), want.len());
                for ((name, body), want) in texts.iter().zip(want) {
                    let [file, digest] = array(want) else {
                        panic!("a text row is a name and a digest")
                    };
                    assert_eq!(name, text(file));
                    if name == "case.qnt" || RECORDED.held.contains(name) {
                        assert_eq!(hex(body.as_bytes()), text(digest), "{name}");
                    }
                }
            }
            sentence => assert_eq!(result.unwrap_err().to_string(), text(sentence)),
        }
    }
}

#[test]
fn a_case_with_a_step_and_no_recipe_steps_under_it_and_one_without_a_step_names_none() {
    let plain = forms::safety("preserve").unwrap();
    let stepped = Case::try_from(CaseFields {
        step: Some("damageStep".into()),
        ..plain.fields().clone()
    })
    .unwrap();
    let argv = |case| {
        DISPATCH
            .command(case, OsStr::new("q"), Path::new("/e"), None, None)
            .unwrap()
    };
    let stepped = argv(&stepped);
    assert_eq!(stepped[stepped.len() - 2..], ["--step", "damageStep"]);
    assert!(!argv(&plain).iter().any(|a| a == "--step"));
}
