//! The tests compare saturation cases with the rows of `saturation_recorded.json` and hold the
//! argv's `--init` to the case's `INIT` setting.

use super::super::recorded_tests::control_changing;
use super::super::{CaseFields, DISPATCH};
use super::*;

const DOCUMENT: &str = include_str!("saturation_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control_changing(
        DOCUMENT,
        FAMILY_NAME,
        26,
        (r#""--init", "init""#, r#""--init", "initX""#),
    );
}

fn with(init: Option<&str>, invariant: Option<&str>) -> Case {
    let mut f = CaseFields {
        family: FAMILY_NAME.into(),
        ..CaseFields::new("saturation-probe")
    };
    f.command = Command::Simulate;
    f.invariant = invariant.map(Into::into);
    if let Some(init) = init {
        f.settings.insert("INIT".into(), init.into());
    }
    Case::try_from(f).unwrap()
}

#[test]
fn the_verify_argv_ends_with_the_init_setting_or_its_default_and_refuses_another_action() {
    let quint = OsStr::new("quint");
    let directory = Path::new("/evidence");
    for (init, wanted) in [
        (None, "init"),
        (Some("init"), "init"),
        (Some("initLog"), "initLog"),
        (Some("initSlots"), "initSlots"),
    ] {
        let case = with(init, Some("safety"));
        for got in [
            argv(&case, quint, directory, Some(1), None),
            DISPATCH.command(&case, quint, directory, Some(1), None),
        ] {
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
        for got in [
            argv(&case, quint, directory, Some(1), None),
            DISPATCH.command(&case, quint, directory, Some(1), None),
        ] {
            let wanted = format!("saturation-probe: unknown initial action {}", init.unwrap());
            assert_eq!(got.unwrap_err().to_string(), wanted);
        }
    }
    assert_eq!(
        argv(&with(None, None), quint, directory, Some(1), None)
            .unwrap_err()
            .to_string(),
        "saturation-probe: the saturation command needs an invariant"
    );
}
