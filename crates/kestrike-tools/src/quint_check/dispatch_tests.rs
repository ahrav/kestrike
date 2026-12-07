//! Made registrations exercise family selection independently of the families enabled in the runner.

use super::super::{
    CaseFields,
    names_tests::{array, object, rows, text},
};
use super::*;
use crate::paths::tests::Scratch;
use std::cell::Cell;

const MADE: Family = Family {
    constants: &[("BOUND", "3"), ("SIZE", "1")],
    witness_model: None,
    cases: |_| Ok(vec![forms::safety("allowance")?]),
    inputs: |case, path| {
        Ok(vec![(
            "case.qnt".into(),
            format!("{}:{}", case.fields().name, path.display()),
        )])
    },
    argv: |case, quint, dir, port| {
        let f = case.fields();
        let step = if f.recipe.is_empty() {
            f.step.as_deref()
        } else {
            Some("recipe")
        };
        Ok(forms::verify_argv(quint, dir, port, "made", "safety", step))
    },
    binds_traces: false,
};
const MADE_ROWS: Dispatch = Dispatch(&[
    ("allowance", &MADE),
    (
        "creation",
        &Family {
            binds_traces: true,
            ..MADE
        },
    ),
]);
const EMPTY: Dispatch = Dispatch(&[]);

fn fields(family: &str) -> CaseFields {
    let mut f = CaseFields::new("stray");
    f.family = family.into();
    f.invariant = Some("safety".into());
    f
}

fn check_dispatchers(d: &Dispatch, case: &Case, message: &str) {
    let dir = Path::new(".");
    for error in [
        d.family_checks(case).err().unwrap(),
        d.family_cases(case, None).unwrap_err(),
        d.constants(case).unwrap_err(),
        d.inputs(case, dir).unwrap_err(),
        d.command(case, OsStr::new("quint"), dir, Some(1))
            .unwrap_err(),
    ] {
        assert_eq!(error.to_string(), message);
    }
}

#[test]
fn every_dispatcher_refuses_an_undeclared_family() {
    for command in [
        Command::Typecheck,
        Command::Replay,
        Command::Simulate,
        Command::Tlc,
    ] {
        let case = Case::try_from(CaseFields {
            command,
            ..fields("nope")
        })
        .unwrap();
        check_dispatchers(&DISPATCH, &case, "stray: unknown family nope");
    }
    for &family in ORDER.iter().flat_map(|g| g.iter()) {
        let case = Case::try_from(fields(family)).unwrap();
        check_dispatchers(
            &EMPTY,
            &case,
            &format!("stray: family {family} is not registered"),
        );
    }
}

fn check_step(case: &Case, expected: &str, reason: &str) {
    const GOOD: Dispatch = Dispatch(&[("capture", &MADE), ("join", &MADE)]);
    const DROP: Family = Family {
        argv: |_, _, _, _| Ok(vec!["quint".into(), "verify".into()]),
        ..MADE
    };
    const OTHER: Family = Family {
        argv: |_, _, _, _| {
            Ok(vec![
                "quint".into(),
                "verify".into(),
                "--step".into(),
                "step".into(),
            ])
        },
        ..MADE
    };
    const MISSING: Dispatch = Dispatch(&[("capture", &DROP), ("join", &DROP)]);
    const WRONG: Dispatch = Dispatch(&[("capture", &OTHER), ("join", &OTHER)]);
    let call = |d: &Dispatch| d.command(case, OsStr::new("q"), Path::new("evidence"), Some(1));
    assert!(
        call(&GOOD)
            .unwrap()
            .ends_with(&[OsString::from("--step"), expected.into()])
    );
    for d in [MISSING, WRONG] {
        assert_eq!(call(&d).unwrap_err().to_string(), reason);
    }
}

#[test]
fn a_command_that_drops_a_cases_step_is_refused() {
    let mut f = fields("join");
    f.name = "join-capture-suffix-safety".into();
    f.step = Some("prefixed".into());
    check_step(
        &Case::try_from(f).unwrap(),
        "prefixed",
        "join-capture-suffix-safety: the join command drops the case's step prefixed",
    );
}

#[test]
fn a_command_that_drops_a_cases_recipe_is_refused() {
    let mut f = fields("capture");
    f.name = "capture-mutant-LoadGuardNeverFires".into();
    f.recipe = vec!["seal".into()];
    check_step(
        &Case::try_from(f).unwrap(),
        "recipe",
        "capture-mutant-LoadGuardNeverFires: the capture command drops the case's recipe",
    );
}

#[test]
fn constants_overlay_in_place_and_inputs_reach_the_selected_family() {
    let mut f = fields("allowance");
    f.settings.insert("BOUND".into(), "9".into());
    f.settings.insert("NEW".into(), "2".into());
    assert_eq!(
        MADE_ROWS
            .constants(&Case::try_from(f.clone()).unwrap())
            .unwrap()
            .entries(),
        &[
            ("BOUND".into(), "9".into()),
            ("SIZE".into(), "1".into()),
            ("NEW".into(), "2".into())
        ]
    );
    f.settings = Settings::default();
    f.settings.insert("BOUND".into(), "9".into());
    let c = Case::try_from(f).unwrap();
    assert_eq!(
        MADE_ROWS.inputs(&c, Path::new("models")).unwrap(),
        [("case.qnt".into(), "stray:models".into())]
    );
    assert_eq!(
        MADE_ROWS.family_cases(&c, None).unwrap(),
        [forms::safety("allowance").unwrap()]
    );
}

#[test]
fn recorded_inputs_commands_and_mutations_give_the_first_refusal() {
    let rows = rows("refusals");
    assert_eq!(rows.len(), 21);
    for row in &rows {
        let r = object(row);
        let get = |k| r.get(k).unwrap();
        let args = object(get("fields"));
        let mut f = fields(text(args.get("family").unwrap()));
        for (k, v) in args.iter() {
            match k.to_str().unwrap() {
                "family" => (),
                "invariant" => f.invariant = Some(text(v).into()),
                "step" => f.step = Some(text(v).into()),
                "recipe" => f.recipe = array(v).iter().map(|v| text(v).into()).collect(),
                "command" => {
                    f.command = match text(v) {
                        "replay" => Command::Replay,
                        "typecheck" => Command::Typecheck,
                        s => panic!("{s}"),
                    }
                }
                "settings" => {
                    for (k, v) in object(v).iter() {
                        f.settings
                            .insert(k.to_str().unwrap().into(), text(v).into());
                    }
                }
                "mutations" => {
                    for pair in array(v) {
                        let [a, b] = array(pair) else {
                            panic!("expected a pair")
                        };
                        f.mutations.push((text(a).into(), text(b).into()));
                    }
                }
                s => panic!("unexpected case field {s}"),
            }
        }
        let c = Case::try_from(f).unwrap();
        let refusal = match text(get("op")) {
            "family" => EMPTY.family_checks(&c).err(),
            "inputs" => MADE_ROWS.inputs(&c, Path::new(".")).err(),
            "command" => {
                let argv: Vec<OsString> =
                    array(get("argv")).iter().map(|v| text(v).into()).collect();
                checked_argv(&c, argv.clone())
                    .map(|result| assert_eq!(result, argv))
                    .err()
            }
            "mutation" => forms::mutate(&c, text(get("model")).into())
                .map(|result| assert_eq!(result, text(get("output"))))
                .err(),
            s => panic!("unexpected operation {s}"),
        };
        let script = text(get("result"));
        let expected = match r.get("difference").map(text) {
            None => script,
            Some(d) => {
                assert_eq!(script, "ok");
                match d {
                    "unregistered" => "stray: family allowance is not registered",
                    "trace binding" => "stray: the creation replay requires committed traces",
                    _ => panic!("{d}"),
                }
            }
        };
        assert_eq!(
            refusal.map_or_else(|| "ok".into(), |e| e.to_string()),
            expected,
            "{row:?}"
        );
    }
}

#[test]
fn all_model_reads_precede_generation_and_join_starts_with_typecheck() {
    thread_local! { static CALLS: Cell<usize> = const { Cell::new(0) }; }
    const READS: Dispatch = Dispatch(&[
        (
            "allowance",
            &Family {
                witness_model: Some("first.qnt"),
                cases: |model| {
                    assert_eq!(model, Some("a\nb\nc"));
                    CALLS.update(|n| n + 1);
                    Ok(vec![forms::safety("allowance")?])
                },
                ..MADE
            },
        ),
        (
            "join",
            &Family {
                witness_model: Some("last.qnt"),
                cases: |model| {
                    assert_eq!(model, Some("last"));
                    Ok(vec![forms::safety("join")?])
                },
                ..MADE
            },
        ),
    ]);
    let root = Scratch::new("dispatch-read");
    assert!(EMPTY.cases(&root.0).unwrap().is_empty());
    assert!(
        READS
            .cases(&root.0)
            .unwrap_err()
            .to_string()
            .contains("first.qnt")
    );
    std::fs::write(root.0.join("first.qnt"), "a\r\nb\rc").unwrap();
    assert!(
        READS
            .cases(&root.0)
            .unwrap_err()
            .to_string()
            .contains("last.qnt")
    );
    let failed_close = || {
        let mut closed = 0;
        let error = READS
            .cases_closing(&root.0, |file| {
                crate::fixtures::close(file)?;
                closed += 1;
                if closed == 2 {
                    Err(io::Error::other("close failed"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert_eq!(closed, 2);
        assert_eq!(
            error.to_string(),
            format!("{}: close failed", root.0.join("last.qnt").display())
        );
        assert_eq!(CALLS.get(), 0);
    };
    std::fs::write(root.0.join("last.qnt"), [0xff]).unwrap();
    failed_close();
    assert!(READS.cases(&root.0).is_err());
    assert_eq!(CALLS.get(), 0);
    std::fs::write(root.0.join("last.qnt"), "last").unwrap();
    failed_close();
    assert_eq!(
        READS.cases(&root.0).unwrap(),
        [
            forms::safety("allowance").unwrap(),
            forms::typecheck("join").unwrap(),
            forms::safety("join").unwrap()
        ]
    );
    assert_eq!(CALLS.get(), 1);
}

#[test]
fn detect_and_route_keep_one_interleaved_generation_slot() {
    const SHARED: Family = Family {
        cases: |_| {
            Ok(vec![
                forms::typecheck("detect")?,
                forms::typecheck("route")?,
                forms::safety("detect")?,
            ])
        },
        ..MADE
    };
    const BOTH: Dispatch = Dispatch(&[("detect", &SHARED), ("route", &SHARED)]);
    assert_eq!(
        BOTH.cases(Path::new(".")).unwrap(),
        [
            forms::typecheck("detect").unwrap(),
            forms::typecheck("route").unwrap(),
            forms::safety("detect").unwrap()
        ]
    );
    assert_eq!(
        Dispatch(&[("route", &SHARED)])
            .cases(Path::new("."))
            .unwrap(),
        [forms::typecheck("route").unwrap()]
    );
}
