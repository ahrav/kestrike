use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::coverage::declared;
use super::super::coverage::tests::{
    Recorded, holds_recording, recorded, recorded_commands_give_the_scripts_argv_or_refuse, source,
};
use super::super::{CaseFields, DISPATCH, Depth};
use super::*;
use crate::json::Value;
use crate::python::hexdigest as hex;

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("join_recorded.json"),
        include_bytes!("../../../../quint/join_check.py"),
        &[
            "joins.qnt",
            "capture.qnt",
            "coverage.qnt",
            "prefix.qnt",
            "preserve.qnt",
            "saturation.qnt",
            "suffix.qnt",
        ],
    )
});

fn holds(name: &str) -> bool {
    let copied = if name == "case.qnt" {
        "joins.qnt"
    } else {
        name
    };
    RECORDED.held.contains(copied)
}

#[test]
fn every_case_gives_the_recorded_fields_argv_and_texts_while_their_models_are_recorded() {
    let mut cases = vec![forms::typecheck("join").unwrap()];
    cases.extend((FAMILY.module.cases)(None).unwrap());
    assert_eq!(cases.len(), 24);
    holds_recording(&FAMILY, &cases, &RECORDED, holds);
}

#[test]
fn a_command_without_its_invariant_or_step_refuses_where_the_script_leaves_a_hole() {
    assert_eq!(
        recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED),
        10
    );
}

fn edited(edit: &Value) -> impl Fn(&str) -> Result<String, Refusal> + '_ {
    move |name| {
        let text_of = read(&source(), name)?;
        Ok(match edit {
            Value::Null => text_of,
            edit => {
                let [file, old, new] = array(edit) else {
                    panic!("an edit is a file, a target and its replacement")
                };
                if text(file) == name {
                    text_of.replace(text(old), text(new))
                } else {
                    text_of
                }
            }
        })
    }
}

#[test]
fn a_case_of_no_projection_a_reduction_or_mutation_target_not_once_and_a_missing_module_refuse() {
    let outside = [Row {
        reductions: &[("capture.qnt", "pure val CAP = 2", "pure val CAP = 1")],
        ..PROJECTIONS[1]
    }];
    let rows: Vec<_> = RECORDED
        .refusals
        .iter()
        .map(object)
        .filter(|row| text(row.get("op").unwrap()) == "inputs")
        .collect();
    assert_eq!(rows.len(), 12);
    let mut refused = 0;
    for row in rows {
        let case = Case::try_from(fields(row.get("fields").unwrap())).unwrap();
        let read = edited(row.get("edit").unwrap());
        match row.get("result").unwrap() {
            Value::Array(want) => {
                let texts = texts(&case, PROJECTIONS, read).unwrap();
                assert_eq!(texts.len(), want.len());
                for ((name, body), want) in texts.iter().zip(want) {
                    let [file, digest] = array(want) else {
                        panic!("a text row is a name and a digest")
                    };
                    assert_eq!(name, text(file));
                    if holds(name) {
                        assert_eq!(hex(body.as_bytes()), text(digest), "{name} of {row:?}");
                    }
                }
            }
            sentence if text(sentence) == "KeyError: 'capture.qnt'" => {
                refused += 1;
                assert_eq!(
                    texts(&case, &outside, read).unwrap_err().to_string(),
                    "join-coverage-preserve-stray: a reduction names capture.qnt, which is no source of its projection"
                );
            }
            sentence => {
                refused += 1;
                assert_eq!(
                    texts(&case, PROJECTIONS, read).unwrap_err().to_string(),
                    text(sentence),
                    "{row:?}"
                );
            }
        }
    }
    assert_eq!(refused, 8);
}

#[test]
fn a_module_name_is_literal_text_and_a_module_whose_braces_a_mutation_removes_refuses() {
    assert_eq!(
        module_text("module a.b {\n}\nmodule axb {\n  x\n}\n", "a.b").unwrap(),
        "module a.b {\n}\n"
    );
    assert_eq!(
        module_text("module axb {\n}\n", "a.b")
            .unwrap_err()
            .to_string(),
        "joins.qnt declares no module a.b"
    );
    let case = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        mutations: vec![("}".into(), String::new())],
        ..declared("join", "join-prefix-saturation-braces".into())
    })
    .unwrap();
    let made = |name: &str| {
        Ok(if name == "joins.qnt" {
            "module prefixSaturation {\n  const BOUND: int\n}\n".into()
        } else {
            String::new()
        })
    };
    assert_eq!(
        texts(&case, PROJECTIONS, made).unwrap_err().to_string(),
        "join-prefix-saturation-braces: the mutated module holds no closing brace"
    );
    let kept = Case::try_from(CaseFields {
        mutations: Vec::new(),
        ..case.fields().clone()
    })
    .unwrap();
    let texts = texts(&kept, PROJECTIONS, made).unwrap();
    assert_eq!(
        texts.last().unwrap(),
        &(
            "case.qnt".into(),
            "module joinCase {\n  pure val BOUND = 12\n}\n".into()
        )
    );
}

#[test]
fn every_declared_projection_runs_its_scheduler_after_its_prefix() {
    let cases = DISPATCH.cases(&source()).unwrap();
    for row in PROJECTIONS {
        let bound: usize = row.bound.parse().unwrap();
        let step = if row.prefix.is_empty() {
            row.step
        } else {
            "component"
        };
        let base = format!("join-{}", row.name);
        let names = std::iter::once(format!("{base}-safety"))
            .chain(row.witnesses.iter().map(|w| format!("{base}-reach-{w}")))
            .chain(row.mutants.iter().map(|m| format!("{base}-mutant-{}", m.0)));
        for name in names {
            let case = cases.iter().find(|c| c.fields().name == name).unwrap();
            let f = case.fields();
            let argv = DISPATCH
                .command(
                    case,
                    OsStr::new("quint"),
                    Path::new("/evidence"),
                    Some(1),
                    None,
                )
                .unwrap();
            let at = argv.iter().position(|a| a == "--step").unwrap();
            assert_eq!(argv[at + 1], step, "{name}");
            let texts = DISPATCH.inputs(case, &source()).unwrap();
            let (file, text) = texts.last().unwrap();
            assert_eq!(file, "case.qnt");
            assert!(text.starts_with("module joinCase {\n"), "{}", &text[..80]);
            assert!(text.contains(&format!("  pure val BOUND = {bound}\n")));
            if row.prefix.is_empty() {
                assert!(!f.extra.contains("action component"), "{name}");
            } else {
                assert!(f.extra.contains("  action component = any {\n"), "{name}");
                for (at, action) in row.prefix.iter().enumerate() {
                    assert!(
                        f.extra
                            .contains(&format!("    all {{ turn == {at}, {action} }},\n"))
                    );
                }
                let len = row.prefix.len();
                assert!(
                    f.extra
                        .contains(&format!("    all {{ turn >= {len}, {} }},\n", row.step))
                );
            }
            if name.ends_with("-safety") {
                assert_eq!(
                    f.depth,
                    Some(Depth::from(crate::json::Integer::from(bound + 1)))
                );
                assert_eq!(f.after, None);
            } else {
                assert_eq!(f.depth, None);
                assert_eq!(f.after, Some((row.prefix.len() + 1).into()));
            }
        }
    }
}

#[test]
fn every_reduction_and_mutation_target_occurs_once_in_its_file() {
    let joins = read(&source(), "joins.qnt").unwrap();
    for row in PROJECTIONS {
        let module = module_text(&joins, row.module).unwrap();
        for &(file, old, _) in row.reductions {
            let text = read(&source(), file).unwrap();
            assert_eq!(text.matches(old).count(), 1, "{} {old}", row.name);
        }
        for &(mutant, _, _, mutations) in row.mutants {
            for &(old, _) in mutations {
                assert_eq!(
                    module.matches(old).count(),
                    1,
                    "{} {mutant} {old}",
                    row.name
                );
            }
        }
    }
}

#[test]
fn the_floor_rule_is_the_prefix_models_shrink_condition() {
    let prefix = read(&source(), "prefix.qnt").unwrap();
    let joins = read(&source(), "joins.qnt").unwrap();
    assert!(prefix.contains("val newest = p.at + 1 >= known\n"));
    assert!(prefix.contains(
        "val shrink = newest and submitted.forall(q => q == p.id or succeeded.contains(q) or q < p.id)\n"
    ));
    assert!(joins.contains(concat!(
        "    p.at + 1 >= P::known and P::submitted.forall(q => q == p.id or P::succeeded.contains(q) ",
        "or q < p.id)\n"
    )));
}
