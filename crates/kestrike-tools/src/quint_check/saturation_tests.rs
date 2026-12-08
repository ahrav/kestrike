//! The tests compare saturation cases with the rows of `saturation_recorded.json` and hold the
//! argv's `--init` to the case's `INIT` setting.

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
    let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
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
        match family {
            Ok(argv) => assert!(!argv.contains(&OsString::from("--step"))),
            Err(refusal) => assert_eq!(refusal.to_string(), wanted),
        }
    }
    let unknown = probe(|f| {
        f.temporal = Some("live".into());
        f.step = Some("next".into());
        f.settings.insert("INIT".into(), "initAll".into());
    });
    assert_eq!(
        both(&unknown)[1].as_ref().unwrap_err().to_string(),
        "saturation-probe: unknown initial action initAll"
    );
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let texts = (FAMILY.inputs)(&refusals[2].0, &source).unwrap();
    assert_eq!(texts[1].0, "case.qnt");
    assert!(!texts[1].1.contains("action recipe"), "{}", texts[1].1);
}

#[test]
fn a_mutant_whose_part_the_table_lacks_refuses() {
    assert_eq!(
        inductive(&INDUCTIVE, "saturation-mutant-m", "slots"),
        Ok(("initSlots", "SlotInductive"))
    );
    assert_eq!(
        inductive(&INDUCTIVE, "saturation-mutant-m", "ring")
            .unwrap_err()
            .to_string(),
        "saturation-mutant-m: ring names no inductive part"
    );
}
