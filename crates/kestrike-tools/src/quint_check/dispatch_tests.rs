//! Made registrations exercise family selection independently of the families enabled in the runner.

use super::super::{
    CaseFields,
    case_tests::{array, fields as recorded_fields, object, text},
    names_tests::rows,
};
use super::*;
use crate::paths::tests::Scratch;
use std::cell::Cell;

const MADE: Family = Family {
    constants: &[("BOUND", "3"), ("SIZE", "1")],
    module: &Module {
        witness_model: None,
        cases: |_| Ok(vec![forms::safety("allowance")?]),
    },
    inputs: |case, path| {
        Ok(vec![(
            "case.qnt".into(),
            format!("{}:{}", case.fields().name, path.display()),
        )])
    },
    argv: |case, quint, dir, port, _model| {
        let f = case.fields();
        let step = if f.recipe.is_empty() {
            f.step.as_deref()
        } else {
            Some("recipe")
        };
        Ok(forms::verify_argv(quint, dir, port, "made", "safety", step))
    },
    binds_traces: Traces::None,
};
const MADE_ROWS: Dispatch = Dispatch(&[
    ("allowance", &MADE),
    (
        "creation",
        &Family {
            constants: &[("BOUND", "8")],
            module: &Module {
                witness_model: None,
                cases: |_| Ok(vec![forms::safety("creation")?]),
            },
            inputs: |_, source| Ok(vec![("creation.qnt".into(), source.display().to_string())]),
            argv: |_, q, dir, port, model| {
                Ok(vec![
                    q.into(),
                    dir.into(),
                    port.map_or_else(|| "absent".to_string(), |p| p.to_string())
                        .into(),
                    model.unwrap_or("absent").into(),
                ])
            },
            binds_traces: Traces::Pending,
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
        d.command(case, OsStr::new("quint"), dir, Some(1), None)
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
        check_dispatchers(&MADE_ROWS, &case, "stray: unknown family nope");
    }
    check_dispatchers(
        &MADE_ROWS,
        &Case::try_from(fields("join")).unwrap(),
        "stray: family join is not registered",
    );
    for family in family_names() {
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
        argv: |_, _, _, _, _| Ok(vec!["quint".into(), "verify".into()]),
        ..MADE
    };
    const OTHER: Family = Family {
        argv: |_, _, _, _, _| {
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
    let call =
        |d: &Dispatch| d.command(case, OsStr::new("q"), Path::new("evidence"), Some(1), None);
    assert!(
        call(&GOOD)
            .unwrap()
            .ends_with(&[OsString::from("--step"), expected.into()])
    );
    let repeated: Vec<_> = ["--step", expected, "--step", "conflict"]
        .map(OsString::from)
        .into();
    assert_eq!(checked_argv(case, repeated.clone()).unwrap(), repeated);
    for d in [MISSING, WRONG] {
        assert_eq!(call(&d).unwrap_err().to_string(), reason);
    }
}

#[test]
fn only_tlc_requires_a_nonempty_scheduler() {
    for (command, step, recipe) in [
        (Command::Simulate, Some("next"), vec![]),
        (Command::Simulate, None, vec!["act".into()]),
        (Command::Tlc, Some(""), vec![]),
    ] {
        let c = Case::try_from(CaseFields {
            command,
            step: step.map(Into::into),
            recipe,
            ..fields("board")
        })
        .unwrap();
        let argv = vec![OsString::from("no scheduler")];
        assert_eq!(checked_argv(&c, argv.clone()).unwrap(), argv);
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
    for command in [Command::Tlc, Command::Simulate] {
        let mut f = fields("allowance");
        f.command = command;
        f.settings.insert("BOUND".into(), "9".into());
        assert_eq!(
            MADE_ROWS
                .inputs(&Case::try_from(f).unwrap(), Path::new("models"))
                .unwrap(),
            [("case.qnt".into(), "stray:models".into())]
        );
    }
    f = fields("creation");
    let c = Case::try_from(f).unwrap();
    assert_eq!(
        MADE_ROWS.constants(&c).unwrap().entries(),
        &[("BOUND".into(), "8".into())]
    );
    let dir = Path::new("missing evidence");
    assert_eq!(
        MADE_ROWS.inputs(&c, dir).unwrap(),
        [("creation.qnt".into(), "missing evidence".into())]
    );
    assert_eq!(
        MADE_ROWS
            .command(&c, OsStr::new("chosen quint"), dir, None, None)
            .unwrap(),
        ["chosen quint", "missing evidence", "absent", "absent"]
    );
    for model in ["first witness", "other witness", "first witness"] {
        assert_eq!(
            MADE_ROWS
                .command(&c, OsStr::new("chosen quint"), dir, Some(93), Some(model))
                .unwrap(),
            ["chosen quint", "missing evidence", "93", model]
        );
    }
    assert_eq!(
        MADE_ROWS.family_cases(&c, None).unwrap(),
        [forms::safety("creation").unwrap()]
    );
}

#[test]
fn trace_binding_follows_both_settings_checks_and_precedes_the_input_read() {
    thread_local! { static CALLS: Cell<u32> = const { Cell::new(0) }; }
    const COUNT: Family = Family {
        inputs: |_, _| {
            CALLS.update(|n| n + 1);
            Ok(vec![("seen".into(), "contents".into())])
        },
        ..MADE
    };
    const TABLE: Dispatch = Dispatch(&[
        ("allowance", &COUNT),
        (
            "creation",
            &Family {
                binds_traces: Traces::Pending,
                ..COUNT
            },
        ),
    ]);
    let run = |family, command, key: Option<&str>| {
        let mut f = fields(family);
        f.command = command;
        if let Some(key) = key {
            f.settings.insert(key.into(), "1".into());
        }
        TABLE.inputs(&Case::try_from(f).unwrap(), Path::new("."))
    };
    for (key, reason) in [
        (Some("X"), "stray: settings ['X'] name no creation constant"),
        (Some("BOUND"), "stray: a replay applies no settings"),
        (None, "stray: the creation replay requires committed traces"),
    ] {
        assert_eq!(
            run("creation", Command::Replay, key)
                .unwrap_err()
                .to_string(),
            reason
        );
        assert_eq!(CALLS.get(), 0);
    }
    for (family, command) in [("creation", Command::Tlc), ("allowance", Command::Replay)] {
        assert_eq!(
            run(family, command, None).unwrap(),
            [("seen".into(), "contents".into())]
        );
    }
    assert_eq!(CALLS.get(), 2);
}

#[test]
fn recorded_inputs_commands_and_mutations_give_the_first_refusal() {
    let no_property =
        crate::json::parse_unique(r#"{"family":"allowance","step":"declared"}"#).unwrap();
    assert!(Case::try_from(recorded_fields(&no_property)).is_err());
    let rows = rows("refusals");
    assert_eq!(rows.len(), 21);
    for (i, row) in rows.iter().enumerate() {
        assert!(!rows[..i].contains(row), "duplicate refusal row: {row:?}");
        let r = object(row);
        let get = |k| r.get(k).unwrap();
        let args = get("fields");
        let family = text(object(args).get("family").unwrap());
        let c = Case::try_from(recorded_fields(args)).unwrap();
        assert_eq!(c.fields().family, family);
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
                module: &Module {
                    witness_model: Some("first.qnt"),
                    cases: |model| {
                        assert_eq!(model, Some("a\nb\nc"));
                        CALLS.update(|n| n + 1);
                        Ok(vec![forms::safety("allowance")?])
                    },
                },
                ..MADE
            },
        ),
        (
            "join",
            &Family {
                module: &Module {
                    witness_model: Some("last.qnt"),
                    cases: |model| {
                        CALLS.update(|n| n + 1);
                        assert_eq!(model, Some("last"));
                        Ok(vec![forms::safety("join")?])
                    },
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
            .load_closing(&root.0, |file| {
                crate::fixtures::close(file)?;
                closed += 1;
                if closed == 2 {
                    Err(io::Error::other("close failed"))
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap();
        assert_eq!(closed, 2);
        assert_eq!(
            error.to_string(),
            format!("{}: close failed", root.0.join("last.qnt").display())
        );
        assert_eq!(CALLS.get(), 0);
    };
    let path = root.0.join("last.qnt");
    std::fs::create_dir(&path).unwrap();
    let error = std::fs::read_to_string(&path).unwrap_err();
    assert_eq!(
        READS.cases(&root.0).unwrap_err().to_string(),
        format!("{}: {error}", path.display())
    );
    assert_eq!(CALLS.get(), 0);
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, [0xff]).unwrap();
    failed_close();
    let expected = std::fs::read_to_string(&path).unwrap_err();
    assert_eq!(
        READS.cases(&root.0).unwrap_err().to_string(),
        format!("{}: {expected}", path.display())
    );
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
    assert_eq!(CALLS.get(), 2);
    assert_eq!(
        READS
            .family_cases(&forms::safety("join").unwrap(), Some("last"))
            .unwrap(),
        [
            forms::typecheck("join").unwrap(),
            forms::safety("join").unwrap()
        ]
    );
}

#[test]
fn generated_cases_follow_module_order_and_keep_registered_owners() {
    const TABLE: Dispatch = Dispatch(&[
        ("allowance", &MADE),
        (
            "board",
            &Family {
                module: &Module {
                    witness_model: None,
                    cases: |_| {
                        Ok(vec![
                            forms::safety("board")?,
                            forms::typecheck("allowance")?,
                        ])
                    },
                },
                ..MADE
            },
        ),
    ]);
    assert_eq!(
        TABLE.cases(Path::new(".")).unwrap(),
        [
            forms::safety("board").unwrap(),
            forms::typecheck("allowance").unwrap(),
            forms::safety("allowance").unwrap()
        ]
    );
    assert_eq!(
        TABLE
            .family_cases(&forms::safety("board").unwrap(), None)
            .unwrap(),
        [forms::safety("board").unwrap()]
    );
    assert_eq!(
        TABLE
            .family_cases(&forms::safety("allowance").unwrap(), None)
            .unwrap(),
        [forms::safety("allowance").unwrap()]
    );
}

#[test]
fn a_generated_unknown_owner_survives_listing_until_dispatch() {
    const BOARD: Dispatch = Dispatch(&[(
        "board",
        &Family {
            module: &Module {
                witness_model: None,
                cases: |_| Ok(vec![forms::safety("board")?, forms::safety("baord")?]),
            },
            ..MADE
        },
    )]);
    let listed = BOARD.cases(Path::new(".")).unwrap();
    assert_eq!(
        listed,
        [
            forms::safety("board").unwrap(),
            forms::safety("baord").unwrap()
        ]
    );
    check_dispatchers(&BOARD, &listed[1], "baord-safety: unknown family baord");
}

#[test]
fn simulation_arguments_use_the_witnesses_of_their_listing() {
    const TABLE: Dispatch = Dispatch(&[(
        "session",
        &Family {
            module: &Module {
                witness_model: Some("model.qnt"),
                cases: |model| {
                    let mut cases = vec![Case::try_from(CaseFields {
                        command: Command::Simulate,
                        ..fields("session")
                    })?];
                    for name in model
                        .unwrap()
                        .split('\n')
                        .filter(|line| line.starts_with("witness"))
                    {
                        cases.push(forms::reach("session", name)?);
                    }
                    Ok(cases)
                },
            },
            argv: |_, _, _, _, model| {
                Ok(std::iter::once("--witnesses")
                    .chain(
                        model
                            .unwrap_or_default()
                            .split('\n')
                            .filter(|line| line.starts_with("witness")),
                    )
                    .map(Into::into)
                    .collect())
            },
            ..MADE
        },
    )]);
    let root = Scratch::new("witness-listings");
    let path = root.0.join("model.qnt");
    std::fs::write(&path, "witnessZ\r\nwitnessA\n  action step = any {\n  }").unwrap();
    let first = TABLE.load_cases(&root.0).unwrap();
    std::fs::write(&path, "witnessB\rwitnessX\n  action step = any {\n  }").unwrap();
    let second = TABLE.load_cases(&root.0).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(first.cases()[0], second.cases()[0]);
    for (listing, a, b) in [
        (&first, "witnessZ", "witnessA"),
        (&second, "witnessB", "witnessX"),
        (&first, "witnessZ", "witnessA"),
    ] {
        assert_eq!(
            &listing.cases()[1..],
            [
                forms::reach("session", a).unwrap(),
                forms::reach("session", b).unwrap()
            ]
        );
        assert_eq!(
            listing
                .command(
                    &listing.cases()[0],
                    OsStr::new("quint"),
                    &root.0.join("absent"),
                    None
                )
                .unwrap(),
            ["--witnesses", a, b]
        );
    }
}

#[test]
fn callback_refusals_reach_the_caller_including_join_generation() {
    const TABLE: Dispatch = Dispatch(&[(
        "join",
        &Family {
            module: &Module {
                witness_model: None,
                cases: |_| Err(Refusal("generation failed".into())),
            },
            inputs: |_, _| Err(Refusal("inputs failed".into())),
            argv: |_, _, _, _, _| Err(Refusal("argv failed".into())),
            ..MADE
        },
    )]);
    let c = forms::safety("join").unwrap();
    let dir = Path::new(".");
    assert_eq!(
        TABLE.cases(dir).unwrap_err().to_string(),
        "generation failed"
    );
    assert_eq!(
        TABLE.family_cases(&c, None).unwrap_err().to_string(),
        "generation failed"
    );
    assert_eq!(
        TABLE.inputs(&c, dir).unwrap_err().to_string(),
        "inputs failed"
    );
    assert_eq!(
        TABLE
            .command(&c, OsStr::new("q"), dir, None, None)
            .unwrap_err()
            .to_string(),
        "argv failed"
    );
}

#[test]
fn a_load_gives_each_member_of_a_group_the_witness_text_it_read() {
    static SHARED: Module = Module {
        witness_model: Some("model.qnt"),
        cases: |_| Ok(Vec::new()),
    };
    const TABLE: Dispatch = Dispatch(&[
        ("allowance", &MADE),
        (
            "detect",
            &Family {
                module: &SHARED,
                ..MADE
            },
        ),
        (
            "route",
            &Family {
                module: &SHARED,
                ..MADE
            },
        ),
    ]);
    let root = Scratch::new("witness-texts");
    let path = root.0.join("model.qnt");
    std::fs::write(&path, "first\r\nsecond\r").unwrap();
    let loaded = TABLE.load_cases(&root.0).unwrap();
    std::fs::write(&path, "changed").unwrap();
    for family in ["detect", "route"] {
        assert_eq!(loaded.model(family), Some("first\nsecond\n"), "{family}");
    }
    for family in ["allowance", "session", "nope"] {
        assert_eq!(loaded.model(family), None, "{family}");
    }
}

fn shared_modules_agree(table: &Dispatch) -> bool {
    ORDER.iter().all(|group| {
        let mut modules = group
            .iter()
            .filter_map(|name| table.registered(name))
            .map(|f| f.module);
        modules
            .next()
            .is_none_or(|first| modules.all(|m| std::ptr::eq(m, first)))
    })
}

#[test]
fn detect_and_route_keep_one_interleaved_generation_slot() {
    static SHARED_MODULE: Module = Module {
        witness_model: None,
        cases: |_| {
            Ok(vec![
                forms::typecheck("detect")?,
                forms::typecheck("route")?,
                forms::safety("detect")?,
            ])
        },
    };
    const SHARED: Family = Family {
        module: &SHARED_MODULE,
        ..MADE
    };
    const BOTH: Dispatch = Dispatch(&[("detect", &SHARED), ("route", &SHARED)]);
    assert!(shared_modules_agree(&DISPATCH));
    assert!(shared_modules_agree(&BOTH));
    assert!(!shared_modules_agree(&Dispatch(&[
        ("detect", &SHARED),
        ("route", &MADE)
    ])));
    assert_eq!(
        BOTH.family_cases(&forms::safety("route").unwrap(), None)
            .unwrap(),
        [forms::typecheck("route").unwrap()]
    );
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

#[test]
fn a_sized_read_takes_a_file_of_its_size_and_refuses_one_byte_more_or_fewer() {
    let scratch = Scratch::new("dispatch-read-sized");
    let path = scratch.0.join("model.qnt");
    std::fs::write(&path, "a\r\nb\n").unwrap();
    let read = |size| read_sized(File::open(&path).unwrap(), size, crate::fixtures::close);
    assert_eq!(read(5).unwrap(), "a\nb\n");
    for size in [0, 4] {
        let error = read(size).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{size}");
    }
    for size in [6, u64::MAX] {
        let error = read(size).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof, "{size}");
    }
    let failing = |file: File| {
        crate::fixtures::close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    for size in [4, 6] {
        let error = read_sized(File::open(&path).unwrap(), size, failing).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{size}");
    }

    // A file of three read requests: each read fits a size that their sum passes.
    let request = 1 << 16;
    let long = "a".repeat(3 * request);
    std::fs::write(&path, &long).unwrap();
    let size = u64::try_from(long.len()).unwrap();
    assert_eq!(read(size).unwrap(), long);
    for less in [size - 1, size - 2, 2 * size / 3, size / 3] {
        let error = read(less).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{less}");
    }
    let error = read(size + 1).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}
