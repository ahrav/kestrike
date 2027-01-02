//! Made registrations exercise family selection independently of the families enabled in the runner.

use super::super::CaseFields;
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

const fn prefixed(file: &'static str) -> Option<WitnessModel> {
    let bare_names = false;
    Some(WitnessModel { file, bare_names })
}

const fn bare(file: &'static str) -> Option<WitnessModel> {
    let bare_names = true;
    Some(WitnessModel { file, bare_names })
}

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

/// A case of `family` named `stray`, under `command` with `settings`.
fn stray(family: &str, command: Command, settings: &[(&str, &str)]) -> Case {
    let mut f = fields(family);
    f.command = command;
    for &(key, value) in settings {
        f.settings.insert(key.into(), value.into());
    }
    Case::try_from(f).unwrap()
}

fn sentence<T>(ended: Result<T, Refusal>) -> Option<String> {
    ended.err().map(|refusal| refusal.to_string())
}

#[test]
fn a_family_outside_the_table_is_unknown_or_unregistered() {
    for (family, reason) in [
        ("nope", "stray: unknown family nope"),
        ("allowance", "stray: family allowance is not registered"),
    ] {
        let case = stray(family, Command::Tlc, &[]);
        assert_eq!(sentence(EMPTY.family_checks(&case)).unwrap(), reason);
    }
}

/// Of two breaches the inputs refuse the unknown setting first. A replay whose traces the family
/// has yet to bind is refused behind both settings checks.
#[test]
fn the_inputs_refuse_an_unknown_setting_ahead_of_a_setting_the_command_does_not_apply() {
    let unknown = "stray: settings ['OTHER'] name no allowance constant";
    for (family, command, settings, reason) in [
        (
            "allowance",
            Command::Tlc,
            &[("z", "0"), ("a'z", "1")][..],
            "stray: settings [\"a'z\", 'z'] name no allowance constant",
        ),
        (
            "allowance",
            Command::Typecheck,
            &[("BOUND", "9")],
            "stray: a typecheck applies no settings",
        ),
        ("allowance", Command::Typecheck, &[("OTHER", "0")], unknown),
        (
            "allowance",
            Command::Replay,
            &[("BOUND", "9")],
            "stray: a replay applies no settings",
        ),
        ("allowance", Command::Replay, &[("OTHER", "0")], unknown),
        (
            "creation",
            Command::Replay,
            &[],
            "stray: the creation replay requires committed traces",
        ),
    ] {
        let case = stray(family, command, settings);
        let refused = sentence(MADE_ROWS.inputs(&case, Path::new(".")));
        assert_eq!(refused.as_deref(), Some(reason));
    }
}

#[test]
fn a_command_that_drops_the_step_or_the_recipe_of_its_case_is_refused() {
    let mut stepped = fields("allowance");
    stepped.step = Some("declared".into());
    let mut scripted = fields("allowance");
    scripted.recipe = vec!["seal".into()];
    for (f, step, dropped) in [
        (stepped, "declared", "step declared"),
        (scripted, "recipe", "recipe"),
    ] {
        let case = Case::try_from(f).unwrap();
        let words = |behind: &[&str]| -> Vec<OsString> {
            let words = ["quint", "verify"].iter().chain(behind);
            words.map(OsString::from).collect()
        };
        let whole = words(&["--step", step]);
        assert_eq!(checked_argv(&case, whole.clone()).unwrap(), whole);
        for behind in [
            &[][..],
            &["--step"],
            &["--step", "step"],
            &["--step", "step", "--step", step],
        ] {
            assert_eq!(
                sentence(checked_argv(&case, words(behind))),
                Some(format!(
                    "stray: the allowance command drops the case's {dropped}"
                )),
                "{behind:?}"
            );
        }
    }
}

#[test]
fn a_mutation_replaces_its_one_target_and_refuses_a_text_with_none_or_two() {
    let mut f = fields("allowance");
    f.mutations = vec![("needle".into(), "changed".into())];
    let case = Case::try_from(f).unwrap();
    let mutated = |model: &str| forms::mutate(&case, model.into());
    assert_eq!(mutated("only needle").unwrap(), "only changed");
    for model in ["missing", "needle needle"] {
        let refused = sentence(mutated(model));
        assert_eq!(refused.unwrap(), "stray: mutation target is not unique");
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
                    witness_model: prefixed("first.qnt"),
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
                    witness_model: prefixed("last.qnt"),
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
    let named = ["allowance-safety", "join-safety"];
    for chosen in [&[][..], &named] {
        let refusal = READS.load_chosen(&root.0, chosen).err().unwrap();
        assert!(refusal.to_string().contains("last.qnt"), "{chosen:?}");
        assert_eq!(CALLS.get(), 0, "{chosen:?}");
    }
    let failed_close = |chosen: &[&str]| {
        let mut closed = 0;
        let error = READS
            .load_closing(&root.0, chosen, |file| {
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
    failed_close(&[]);
    failed_close(&named);
    let expected = std::fs::read_to_string(&path).unwrap_err();
    assert_eq!(
        READS.cases(&root.0).unwrap_err().to_string(),
        format!("{}: {expected}", path.display())
    );
    assert_eq!(CALLS.get(), 0);
    std::fs::write(root.0.join("last.qnt"), "last").unwrap();
    failed_close(&[]);
    failed_close(&named);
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
                witness_model: prefixed("model.qnt"),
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
        witness_model: prefixed("model.qnt"),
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

fn lines(family: &str, model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let named = |name: &str| {
        let mut f = fields(family);
        f.name = name.into();
        Case::try_from(f)
    };
    model.unwrap_or_default().lines().map(named).collect()
}

const WITNESSED: Dispatch = Dispatch(&[
    ("allowance", &MADE),
    (
        "extent",
        &Family {
            module: &Module {
                witness_model: bare("extent.qnt"),
                cases: |model| lines("extent", model),
            },
            ..MADE
        },
    ),
    (
        "grace",
        &Family {
            module: &Module {
                witness_model: prefixed("grace.qnt"),
                cases: |model| lines("grace", model),
            },
            ..MADE
        },
    ),
    (
        "pool",
        &Family {
            module: &Module {
                witness_model: prefixed("pool.qnt"),
                cases: |model| lines("pool", model),
            },
            ..MADE
        },
    ),
]);

fn names<'l>(loaded: &'l LoadedCases<'_>) -> Vec<&'l str> {
    let name = |case: &'l Case| case.fields().name.as_str();
    loaded.cases().iter().map(name).collect()
}

#[test]
fn a_named_load_reads_the_witness_models_its_names_need_and_no_other() {
    let root = Scratch::new("dispatch-chosen");
    let write = |file: &str, text: &str| std::fs::write(root.0.join(file), text).unwrap();
    let remove = |file: &str| std::fs::remove_file(root.0.join(file)).unwrap();
    let load = |chosen: &[&str]| WITNESSED.load_chosen(&root.0, chosen);
    let absent = |file: &str| {
        let path = root.0.join(file);
        let error = std::fs::read(&path).unwrap_err();
        format!("{}: {error}", path.display())
    };
    let refused = |chosen: &[&str]| load(chosen).err().map(|refusal| refusal.to_string());

    // The directory holds no witness model, so a load that opens one is refused by its name.
    let free = load(&["allowance-safety"]).unwrap();
    assert_eq!(names(&free), ["allowance-safety"]);
    for family in ["extent", "grace", "pool"] {
        assert_eq!(free.model(family), None, "{family}");
    }
    assert_eq!(refused(&[]), Some(absent("pool.qnt")));

    write("grace.qnt", "grace-a\ngrace-b\n");
    for chosen in [&["grace-b"][..], &["allowance-safety", "grace-b"]] {
        let loaded = load(chosen).unwrap();
        assert_eq!(names(&loaded), ["grace-a", "grace-b", "allowance-safety"]);
        assert_eq!(loaded.model("grace"), Some("grace-a\ngrace-b\n"));
        assert_eq!(loaded.model("pool"), None);
    }

    // A request for `bare` selects `extent.qnt` because `extent`, last in module order, is the only module that declares bare names.
    assert_eq!(refused(&["bare"]), Some(absent("extent.qnt")));
    write("extent.qnt", "bare\nextent-a\n");
    // `pool.qnt` is absent, so a load that opens it is refused.
    for chosen in [&["bare"][..], &["nope"], &["allowance-safety", "nope"]] {
        let loaded = load(chosen).unwrap();
        let listed = ["bare", "extent-a", "allowance-safety"];
        assert_eq!(names(&loaded), listed, "{chosen:?}");
        assert_eq!(loaded.models.len(), 1, "{chosen:?}");
        assert_eq!(loaded.model("grace"), None, "{chosen:?}");
    }

    remove("grace.qnt");
    // The `extent-` prefix limits the witness-model read to `extent.qnt`, even when the file omits `extent-zz`.
    for chosen in [&["extent-zz"][..], &["allowance-safety", "extent-zz"]] {
        let loaded = load(chosen).unwrap();
        let listed = ["bare", "extent-a", "allowance-safety"];
        assert_eq!(names(&loaded), listed, "{chosen:?}");
        assert_eq!(
            loaded.model("extent"),
            Some("bare\nextent-a\n"),
            "{chosen:?}"
        );
    }
    let loaded = load(&["allowance-zz"]).unwrap();
    assert_eq!(names(&loaded), ["allowance-safety"]);
    assert_eq!(loaded.model("extent"), None);

    write("pool.qnt", "pool-a\n");
    write("grace.qnt", "grace-a\ngrace-b\n");
    let every = WITNESSED.load_cases(&root.0).unwrap();
    let whole = [
        "pool-a",
        "grace-a",
        "grace-b",
        "bare",
        "extent-a",
        "allowance-safety",
    ];
    assert_eq!(names(&every), whole);
    let loaded = load(&[]).unwrap();
    assert_eq!(loaded.cases(), every.cases());
    for family in ["extent", "grace", "pool"] {
        assert_eq!(loaded.model(family), every.model(family), "{family}");
    }
    // `grace-zz` and `bare` limit the witness-model reads to `grace.qnt` and `extent.qnt`, respectively.
    let loaded = load(&["grace-zz", "bare"]).unwrap();
    assert_eq!(names(&loaded), whole[1..]);
    assert_eq!(loaded.model("pool"), None);
}

const LENT: Dispatch = Dispatch(&[
    (
        "allowance",
        &Family {
            module: &Module {
                witness_model: None,
                cases: |_| {
                    let mut lent = fields("extent");
                    lent.name = "lent".into();
                    Ok(vec![forms::safety("allowance")?, Case::try_from(lent)?])
                },
            },
            ..MADE
        },
    ),
    (
        "extent",
        &Family {
            module: &Module {
                witness_model: prefixed("extent.qnt"),
                cases: |model| lines("extent", model),
            },
            argv: |_, _, _, _, model| Ok(vec![model.unwrap_or("absent").into()]),
            ..MADE
        },
    ),
    (
        "pool",
        &Family {
            module: &Module {
                witness_model: prefixed("pool.qnt"),
                cases: |model| lines("pool", model),
            },
            ..MADE
        },
    ),
]);

#[test]
fn a_named_load_reads_the_witness_model_of_a_chosen_case_s_owner_family() {
    let root = Scratch::new("dispatch-owner");
    std::fs::write(root.0.join("extent.qnt"), "extent-a\n").unwrap();
    let argv = |loaded: &LoadedCases<'_>| {
        let lent = |case: &&Case| case.fields().name == "lent";
        let lent = loaded
            .cases()
            .iter()
            .find(lent)
            .expect("the load lists lent");
        let argv = loaded.command(lent, OsStr::new("quint"), Path::new("."), None);
        argv.expect("the owner builds the command")
    };
    // The module of `allowance` generates `lent` for the family `extent`.
    let named = LENT.load_chosen(&root.0, &["lent"]).unwrap();
    assert_eq!(names(&named), ["extent-a", "allowance-safety", "lent"]);
    assert_eq!(named.model("extent"), Some("extent-a\n"));
    assert_eq!(argv(&named), ["extent-a\n"]);
    let free = LENT.load_chosen(&root.0, &["allowance-safety"]).unwrap();
    assert_eq!(names(&free), ["allowance-safety", "lent"]);
    assert_eq!(free.model("extent"), None);

    std::fs::write(root.0.join("pool.qnt"), "pool-a\n").unwrap();
    let every = LENT.load_cases(&root.0).unwrap();
    assert_eq!(named.model("extent"), every.model("extent"));
    assert_eq!(argv(&named), argv(&every));
}

#[test]
fn a_named_load_tests_a_name_s_prefix_over_the_registered_members_of_a_group() {
    static PAIR: Module = Module {
        witness_model: prefixed("pair.qnt"),
        cases: |model| lines("route", model),
    };
    const SHARED: Family = Family {
        module: &PAIR,
        ..MADE
    };
    const LENDER: Family = Family {
        module: &Module {
            witness_model: bare("extent.qnt"),
            cases: |model| lines("extent", model),
        },
        ..MADE
    };
    const ROUTE: Dispatch = Dispatch(&[("extent", &LENDER), ("route", &SHARED)]);
    const BOTH: Dispatch =
        Dispatch(&[("detect", &SHARED), ("extent", &LENDER), ("route", &SHARED)]);
    let root = Scratch::new("dispatch-partial-group");
    std::fs::write(root.0.join("pair.qnt"), "route-a\n").unwrap();
    std::fs::write(root.0.join("extent.qnt"), "detect-lent\n").unwrap();
    // `ROUTE` registers `route` of the group of `detect` and `route`, so `detect-lent` is a bare name there.
    let every = ROUTE.load_cases(&root.0).unwrap();
    assert_eq!(names(&every), ["route-a", "detect-lent"]);
    let named = ROUTE.load_chosen(&root.0, &["detect-lent"]).unwrap();
    assert_eq!(names(&named), ["detect-lent"]);
    assert_eq!(named.model("extent"), every.model("extent"));
    assert_eq!(named.model("route"), None);
    // `BOTH` registers both members, and each prefix selects the pair's one slot.
    for chosen in ["detect-zz", "route-zz"] {
        let loaded = BOTH.load_chosen(&root.0, &[chosen]).unwrap();
        assert_eq!(names(&loaded), ["route-a"], "{chosen}");
        assert_eq!(loaded.model("detect"), Some("route-a\n"), "{chosen}");
        assert_eq!(loaded.model("extent"), None, "{chosen}");
    }
}

#[test]
fn a_named_load_generates_the_modules_without_a_model_ahead_of_its_first_read() {
    const REFUSING: Dispatch = Dispatch(&[
        (
            "allowance",
            &Family {
                module: &Module {
                    witness_model: None,
                    cases: |_| Err(Refusal("allowance: refused".into())),
                },
                ..MADE
            },
        ),
        (
            "extent",
            &Family {
                module: &Module {
                    witness_model: prefixed("extent.qnt"),
                    cases: |model| lines("extent", model),
                },
                ..MADE
            },
        ),
    ]);
    let root = Scratch::new("dispatch-order");
    let load = |chosen: &[&str]| REFUSING.load_chosen(&root.0, chosen);
    let refused = |chosen: &[&str]| load(chosen).err().map(|refusal| refusal.to_string());
    let path = root.0.join("extent.qnt");
    let error = std::fs::read(&path).unwrap_err();
    assert_eq!(refused(&[]), Some(format!("{}: {error}", path.display())));
    assert_eq!(
        refused(&["extent-a"]).as_deref(),
        Some("allowance: refused")
    );
}

const LIMITED: Dispatch = Dispatch(&[(
    "extent",
    &Family {
        module: &Module {
            witness_model: prefixed("extent.qnt"),
            cases: |_| Ok(Vec::new()),
        },
        ..MADE
    },
)]);

fn past_bound(path: &Path) -> String {
    format!(
        "{}: the file holds more bytes than its bound",
        path.display()
    )
}

#[test]
fn a_witness_model_past_the_limit_is_refused_with_its_name() {
    use crate::quint_check::FIXTURE_LIMIT;
    let root = Scratch::new("dispatch-limit");
    let path = root.0.join("extent.qnt");
    let file = File::create_new(&path).unwrap();
    file.set_len(FIXTURE_LIMIT).unwrap();
    let loaded = LIMITED.load_cases(&root.0).unwrap();
    let length = loaded.model("extent").map(str::len);
    assert_eq!(length, usize::try_from(FIXTURE_LIMIT).ok());
    file.set_len(FIXTURE_LIMIT + 1).unwrap();
    let refusal = LIMITED.load_cases(&root.0).err();
    assert_eq!(refusal.map(|r| r.to_string()), Some(past_bound(&path)));
}

#[cfg(target_os = "linux")]
#[test]
fn a_witness_model_that_does_not_end_is_refused_once_its_read_passes_the_limit() {
    use crate::quint_check::FIXTURE_LIMIT;
    let root = Scratch::new("dispatch-endless");
    let path = root.0.join("extent.qnt");
    std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
    // The heap limit ends a read that passes twice the limit with `OutOfMemory`.
    let twice = usize::try_from(2 * FIXTURE_LIMIT).unwrap();
    let refusal = crate::heap::limited(twice, || {
        let loaded = LIMITED.load_cases(&root.0);
        loaded.err().map(|refusal| refusal.to_string())
    });
    assert_eq!(refusal, Some(past_bound(&path)));
}

#[cfg(target_pointer_width = "64")]
#[test]
fn a_load_checks_a_session_model_s_step_block_and_builds_no_list_of_its_words() {
    use crate::quint_check::FIXTURE_LIMIT;
    const SESSION: Dispatch = Dispatch(&[(
        "session",
        &Family {
            module: &Module {
                witness_model: prefixed("session.qnt"),
                cases: |_| Ok(Vec::new()),
            },
            ..MADE
        },
    )]);
    let root = Scratch::new("dispatch-step");
    let path = root.0.join("session.qnt");
    let words = 6_000_000;
    let text = format!("  action step = any {{\n{}  }}\n", "a\n".repeat(words));
    assert!(u64::try_from(text.len()).unwrap() < FIXTURE_LIMIT);
    // The heap limit refuses the buffer of a `Vec<String>` that holds the block's words.
    let twice = usize::try_from(2 * FIXTURE_LIMIT).unwrap();
    assert!(words * size_of::<String>() > twice);
    std::fs::write(&path, &text).unwrap();
    let (read, read_asked) = crate::heap::asked(|| read_model(&path).map(|text| text.len()));
    assert_eq!(read.ok(), Some(text.len()));
    let (loaded, load_asked) = crate::heap::limited(twice, || {
        crate::heap::asked(|| {
            let loaded = SESSION.load_cases(&root.0);
            let length = loaded.map(|loaded| loaded.model("session").map(str::len));
            length.map_err(|refusal| refusal.to_string())
        })
    });
    assert_eq!(loaded, Ok(Some(text.len())));
    let check_asked = load_asked.saturating_sub(read_asked);
    assert!(
        check_asked < text.len(),
        "the check asked for {check_asked} bytes"
    );

    std::fs::write(&path, "module session {\n}\n").unwrap();
    let refusal = SESSION.load_cases(&root.0).err();
    let refusal = refusal.map(|refusal| refusal.to_string());
    assert_eq!(refusal.as_deref(), Some("the model has no `step` action"));
}

fn committed() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn witness_families() -> Vec<&'static str> {
    let named = |(name, family): &(&'static str, &Family)| {
        family.module.witness_model.is_some().then_some(*name)
    };
    DISPATCH.0.iter().filter_map(named).collect()
}

fn read_families(loaded: &LoadedCases<'_>) -> Vec<&'static str> {
    let read = |family: &&str| loaded.model(family).is_some();
    witness_families().into_iter().filter(read).collect()
}

#[test]
fn each_committed_witness_module_declares_the_bare_names_it_lists() {
    let loaded = DISPATCH.load_cases(&committed()).unwrap();
    let registered = |name: &&str| DISPATCH.registered(name).is_some();
    let mut declared = Vec::new();
    for group in ORDER {
        let Some(name) = group.iter().copied().find(registered) else {
            continue;
        };
        let family = DISPATCH.registered(name).expect("the group's family");
        let Some(model) = family.module.witness_model else {
            continue;
        };
        let cases = module_cases(name, family, loaded.model(name)).unwrap();
        assert!(!cases.is_empty(), "{name}");
        let names = cases.iter().map(|case| case.fields().name.as_str());
        let prefixed = |case: &&str| {
            let starts = |family: &str| case.starts_with(&format!("{family}-"));
            family_names().filter(registered).any(starts)
        };
        let bare: Vec<&str> = names.filter(|case| !prefixed(case)).collect();
        assert_eq!(!bare.is_empty(), model.bare_names, "{name}: {bare:?}");
        if model.bare_names {
            declared.push(name);
        }
    }
    assert_eq!(declared, ["session"]);
}

#[test]
fn each_committed_case_name_that_a_family_s_prefix_starts_comes_from_that_family_s_module() {
    let loaded = DISPATCH.load_cases(&committed()).unwrap();
    let registered = |name: &&str| DISPATCH.registered(name).is_some();
    let mut generated = 0;
    for group in ORDER {
        let Some(name) = group.iter().copied().find(registered) else {
            continue;
        };
        let family = DISPATCH.registered(name).expect("the group's family");
        for case in module_cases(name, family, loaded.model(name)).unwrap() {
            let case = &case.fields().name;
            let starts = |family: &&str| case.starts_with(&format!("{family}-"));
            let prefixes = family_names().filter(registered).filter(starts);
            let other: Vec<&str> = prefixes.filter(|f| !group.contains(f)).collect();
            assert!(
                other.is_empty(),
                "{case} of the module of {name}: {other:?}"
            );
            generated += 1;
        }
    }
    assert!(generated >= loaded.cases().len());
}

#[test]
fn a_named_load_of_the_committed_models_reads_the_named_family_s_model_alone() {
    let every = DISPATCH.load_cases(&committed()).unwrap();
    let first = |family: &str| {
        let own = |case: &&Case| case.fields().family == family;
        let case = every
            .cases()
            .iter()
            .find(own)
            .expect("the family has a case");
        case.fields().name.clone()
    };
    let read = |chosen: &[String]| {
        let loaded = DISPATCH.load_chosen(&committed(), chosen).unwrap();
        read_families(&loaded)
    };
    assert_eq!(read(&[]), witness_families());
    assert_eq!(read(&[first("tenure"), first("standbys")]), [""; 0]);
    for family in witness_families() {
        assert_eq!(read(&[first(family)]), [family], "{family}");
        assert_eq!(read(&[first("tenure"), first(family)]), [family]);
    }
    assert_eq!(read(&[first("extent"), first("mint")]), ["extent", "mint"]);
}

#[test]
fn a_bare_name_that_the_committed_models_leave_unlisted_reads_the_session_model_alone() {
    let every = DISPATCH.load_cases(&committed()).unwrap();
    let tenure = |case: &&Case| case.fields().family == "tenure";
    let tenure = every.cases().iter().find(tenure);
    let tenure = &tenure.expect("tenure has a case").fields().name;
    let bare = ["nope", "saftey", "reach-witnessNope", "sesion-typecheck"];
    for name in bare {
        assert!(!names(&every).contains(&name), "{name}");
        for chosen in [&[name][..], &[tenure, name]] {
            let loaded = DISPATCH.load_chosen(&committed(), chosen).unwrap();
            assert_eq!(read_families(&loaded), ["session"], "{chosen:?}");
            assert_eq!(loaded.models.len(), 1, "{chosen:?}");
            assert!(!names(&loaded).contains(&name), "{chosen:?}");
        }
    }
}

/// A read leaves the thread's note only where it returns its refused reservation. Under the
/// thread's limit the buffer is refused the room for the file's second chunk. With a close
/// that succeeds the read returns the out-of-memory error and leaves the note, which one call
/// takes. Where the file's close fails, the same read returns the close's error and leaves no
/// note, so a listing reads that error as what it is; a reader that sets the note at the
/// reservation leaves it behind the failed close.
#[cfg(target_os = "linux")]
#[test]
fn a_read_that_finds_no_room_leaves_its_note_only_behind_a_good_close() {
    const CHUNK: usize = 1 << 16;
    let scratch = Scratch::new("dispatch-note-close");
    let path = scratch.0.join("model.qnt");
    std::fs::write(&path, " ".repeat(2 * CHUNK)).unwrap();
    let failing = |file: File| {
        crate::fixtures::close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    unreserved();
    let read = crate::heap::limited(CHUNK, || read_model_closing(&path, crate::fixtures::close));
    assert_eq!(read.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
    assert!(unreserved(), "the refused reservation leaves the note");
    assert!(!unreserved(), "taking the note clears it");
    let read = crate::heap::limited(CHUNK, || read_model_closing(&path, failing));
    assert_eq!(read.unwrap_err().raw_os_error(), Some(libc::EIO));
    assert!(!unreserved(), "a failed close leaves no note");
}

/// An empty temporal name leaves a case its invariant, in its own command as in the jar that the judge asks of it,
/// and a typecheck checks no property that it names.
#[test]
fn a_case_with_an_empty_temporal_name_checks_its_invariant() {
    for family in ["following", "rewrite", "tail"] {
        let mut fields = forms::safety(family).unwrap().fields().clone();
        fields.temporal = Some(String::new());
        let case = Case::try_from(fields).unwrap();
        assert_eq!(case.fields().temporal(), None, "{family}");
        let argv = DISPATCH.command(
            &case,
            OsStr::new("quint"),
            Path::new("d"),
            Some(40_000),
            None,
        );
        let argv = argv.unwrap();
        let checked = argv.windows(2).find(|pair| pair[0] == "--invariant");
        assert_eq!(checked.expect("an invariant")[1], "safety", "{family}");
        assert!(!argv.iter().any(|word| word == "--temporal"), "{argv:?}");
    }
    let mut fields = forms::typecheck("following").unwrap().fields().clone();
    fields.temporal = Some("progress".to_owned());
    let case = Case::try_from(fields).unwrap();
    assert_eq!(case.fields().temporal(), None);
}
