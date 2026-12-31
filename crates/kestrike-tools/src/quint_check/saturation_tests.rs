//! The tests compare saturation cases with the rows of `saturation_recorded.json` and hold the
//! argv's `--init` to the case's `INIT` setting.
//! The document holds the blob of `quint/saturation_check.py`,
//! `f6c173a796d29deff4d3e1008380219940abc32e`, which the tests compare with the frozen module's blob.

use super::super::keyops::tests::bound;
use super::super::recorded_tests::control;
use super::super::{CaseFields, DISPATCH};
use super::*;

const DOCUMENT: &str = include_str!("saturation_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 26);
}

fn probe(edit: impl FnOnce(&mut CaseFields)) -> Case {
    let mut f = CaseFields {
        family: FAMILY_NAME.into(),
        ..CaseFields::new("saturation-probe")
    };
    edit(&mut f);
    Case::try_from(f).unwrap()
}

fn with(init: Option<&str>, invariant: Option<&str>) -> Case {
    probe(|f| {
        if invariant.is_none() {
            f.command = Command::Simulate;
        }
        f.invariant = invariant.map(Into::into);
        if let Some(init) = init {
            f.settings.insert("INIT".into(), init.into());
        }
    })
}

fn both(case: &Case) -> [Result<Vec<OsString>, Refusal>; 2] {
    both_under(case, "quint")
}

fn both_under(case: &Case, quint: &str) -> [Result<Vec<OsString>, Refusal>; 2] {
    let (quint, directory) = (OsStr::new(quint), Path::new("/evidence"));
    [
        argv(case, quint, directory, Some(1), None),
        DISPATCH.command(case, quint, directory, Some(1), None),
    ]
}

#[test]
fn the_verify_argv_ends_with_the_init_setting_or_its_default_and_refuses_another_action() {
    for (init, wanted) in [
        (None, "init"),
        (Some("init"), "init"),
        (Some("initLog"), "initLog"),
        (Some("initSlots"), "initSlots"),
    ] {
        let case = with(init, Some("safety"));
        assert_eq!(case.fields().command, Command::Tlc);
        for got in both(&case) {
            let got = got.unwrap();
            assert_eq!(
                got[got.len() - 2..],
                [OsString::from("--init"), wanted.into()]
            );
            assert!(!got.contains(&OsString::from("--step")));
        }
    }
    for (init, invariant) in [(Some("initAll"), Some("safety")), (Some("Init"), None)] {
        let case = with(init, invariant);
        for got in both(&case) {
            let wanted = format!("saturation-probe: unknown initial action {}", init.unwrap());
            assert_eq!(got.unwrap_err().to_string(), wanted);
        }
    }
    assert_eq!(
        both(&with(None, None))[0].as_ref().unwrap_err().to_string(),
        "saturation-probe: the saturation command needs an invariant"
    );
}

#[test]
fn a_tlc_case_with_a_step_or_a_recipe_passes_no_step_and_is_refused_for_it() {
    let stepped = |invariant: Option<&str>| {
        probe(|f| {
            f.invariant = invariant.map(Into::into);
            f.temporal = invariant.is_none().then(|| "live".into());
            f.step = Some("next".into());
        })
    };
    let recipe = |invariant: Option<&str>| {
        probe(|f| {
            f.invariant = invariant.map(Into::into);
            f.temporal = invariant.is_none().then(|| "live".into());
            f.recipe = vec!["take".into()];
        })
    };
    let refusals = [
        (stepped(Some("safety")), "drops the case's step next"),
        (stepped(None), "drops the case's step next"),
        (recipe(Some("safety")), "drops the case's recipe"),
        (recipe(None), "drops the case's recipe"),
    ];
    for (case, reason) in &refusals {
        let [family, dispatch] = both(case);
        let wanted = format!("saturation-probe: the saturation command {reason}");
        assert_eq!(dispatch.unwrap_err().to_string(), wanted);
        if case.fields().invariant.is_some() {
            let argv = family.unwrap();
            assert!(!argv.contains(&OsString::from("--step")));
            assert_eq!(argv[argv.len() - 2..], ["--init", "init"]);
        } else {
            assert_eq!(family.unwrap_err().to_string(), wanted);
        }
    }
    for edit in [
        (|f: &mut CaseFields| f.step = Some("next".into())) as fn(&mut CaseFields),
        |f| f.recipe = vec!["take".into()],
    ] {
        let unknown = probe(|f| {
            f.temporal = Some("live".into());
            f.settings.insert("INIT".into(), "initAll".into());
            edit(f);
        });
        for got in both(&unknown) {
            assert_eq!(
                got.unwrap_err().to_string(),
                "saturation-probe: unknown initial action initAll"
            );
        }
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let texts = (FAMILY.inputs)(&refusals[2].0, &source).unwrap();
    assert_eq!(texts[1].0, "case.qnt");
    assert!(!texts[1].1.contains("action recipe"), "{}", texts[1].1);
}

#[test]
fn a_mutant_whose_part_the_table_lacks_refuses() {
    assert_eq!(
        inductive(
            &[("ring", "initRing", "RingInductive")],
            "saturation-mutant-m",
            "ring"
        ),
        Ok(("initRing", "RingInductive"))
    );
    assert_eq!(
        inductive(&[], "saturation-mutant-m", "slots")
            .unwrap_err()
            .to_string(),
        "saturation-mutant-m: slots names no inductive part"
    );
}

#[test]
fn a_case_with_no_invariant_beside_no_tlc_step_or_recipe_needs_one_and_one_with_an_invariant_gets_the_verify_argv()
 {
    let needs = "saturation-probe: the saturation command needs an invariant";
    let edits: [fn(&mut CaseFields); 4] = [
        |f| (f.command, f.step) = (Command::Simulate, Some("next".into())),
        |f| (f.command, f.recipe) = (Command::Simulate, vec!["take".into()]),
        |f| f.temporal = Some("live".into()),
        |f| (f.temporal, f.step) = (Some("live".into()), Some(String::new())),
    ];
    for edit in edits {
        let case = probe(edit);
        assert!(case.fields().invariant.is_none());
        for got in both(&case) {
            assert_eq!(got.unwrap_err().to_string(), needs);
        }
    }
    let case = probe(|f| (f.command, f.invariant) = (Command::Simulate, Some("safety".into())));
    for got in both(&case) {
        let argv = got.unwrap();
        assert_eq!(
            argv[argv.len() - 4..],
            ["--invariant", "safety", "--init", "init"]
        );
        assert!(!argv.contains(&OsString::from("--step")));
    }
}

#[test]
fn with_no_invariant_the_step_and_recipe_refusals_read_the_word_behind_the_argvs_first_step() {
    let temporal = |step: Option<&str>, recipe: bool| {
        probe(|f| {
            f.temporal = Some("live".into());
            f.step = step.map(Into::into);
            if recipe {
                f.recipe = vec!["take".into()];
            }
        })
    };
    let prefix = "saturation-probe: the saturation command";
    for (case, quint, reason) in [
        (
            temporal(Some("verify"), false),
            "--step",
            "needs an invariant",
        ),
        (
            temporal(Some("verify"), false),
            "quint",
            "drops the case's step verify",
        ),
        (
            temporal(Some("next"), false),
            "--step",
            "drops the case's step next",
        ),
        (temporal(None, true), "--step", "drops the case's recipe"),
    ] {
        for got in both_under(&case, quint) {
            assert_eq!(got.unwrap_err().to_string(), format!("{prefix} {reason}"));
        }
    }
}

/// The family's last case and its one replay.
fn replay() -> Case {
    let listed = cases(None).unwrap();
    let replays = |case: &&Case| case.fields().command == Command::Replay;
    assert_eq!(listed.iter().filter(replays).count(), 1);
    listed.last().unwrap().clone()
}

#[test]
fn the_replay_has_a_replay_s_fields_the_argv_of_its_test_and_the_family_s_case_text() {
    let replay = replay();
    let fields = CaseFields {
        command: Command::Replay,
        family: "saturation".into(),
        ..CaseFields::new("saturation-replay")
    };
    assert_eq!(replay.fields(), &fields);
    let argv = [
        "cargo",
        "test",
        "-p",
        "kestrike",
        "--test",
        "storage_unit",
        "--",
        "--ignored",
        "--exact",
        "storage::checkpoint::tests::saturation_replay::generated_saturation_traces_replay",
        "--nocapture",
    ];
    for got in both(&replay) {
        assert_eq!(got.unwrap(), argv);
    }
    let (member, stated) = DISPATCH.stated(&replay).unwrap();
    assert_eq!(member, "trace_bounds");
    assert_eq!(
        crate::json::line_sorted(&crate::json::Value::Object(stated)),
        r#"{"log": {"BOUND": 52}, "settledByWrite": {"BOUND": 5}, "slots": {"BOUND": 30}, "stopped": {"BOUND": 17}}"#
    );
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let texts = DISPATCH.inputs(&replay, &source).unwrap();
    let case =
        "module saturationCase {\n  import saturation(BOUND = 8).* from \"./saturation\"\n}\n";
    assert_eq!(texts[1], ("case.qnt".into(), case.into()));
}

#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    bound(
        &replay(),
        ("settledByWrite", FAMILY_NAME, "saturation.qnt"),
        &["saturation.qnt", "case.qnt"],
    );
}
