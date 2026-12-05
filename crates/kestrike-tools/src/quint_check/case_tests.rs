//! These tests use the 33 recorded `case` rows as the expected outcomes for `Case::new`: each row specifies
//! either the resulting fields or the refusal sentence.

use super::recorded_tests::{made, refusal, refusals, row};
use super::session_tests::unassigned_as_is;
use super::{Case, Command, Expected, Fields};

fn stray(fields: Fields) -> Result<Case, String> {
    Case::new(Fields {
        name: "stray".to_owned(),
        ..fields
    })
    .map_err(|error| error.to_string())
}

fn refused_with(fields: Fields, opening: &str) {
    let found = stray(fields.clone());
    assert!(
        found
            .as_ref()
            .is_err_and(|sentence| sentence.starts_with(opening)),
        "{fields:?}: {found:?}"
    );
}

#[test]
fn each_case_row_gives_the_recorded_fields_or_sentence() {
    let rows = refusals("case");
    assert_eq!(rows.len(), 33);
    for (label, input, outcome) in rows {
        let found = Case::new(made(input)).map_err(|error| error.to_string());
        match refusal(outcome) {
            Some(sentence) => assert_eq!(found, Err(unassigned_as_is(sentence)), "{label}"),
            None => assert_eq!(
                found.map(|case| case.fields().clone()),
                Ok(row(outcome)),
                "{label}"
            ),
        }
    }
}

#[test]
fn a_step_beside_a_recipe_or_on_a_session_case_refuses() {
    let beside = Fields {
        family: "suffix".to_owned(),
        recipe: vec!["seal".to_owned()],
        step: Some("step".to_owned()),
        ..Fields::default()
    };
    let session = Fields {
        step: Some("step".to_owned()),
        ..Fields::default()
    };
    for fields in [beside, session] {
        refused_with(fields, "stray: a step applies only");
    }
    assert!(
        stray(Fields {
            family: "suffix".to_owned(),
            step: Some("step".to_owned()),
            invariant: Some("safety".to_owned()),
            ..Fields::default()
        })
        .is_ok()
    );
}

#[test]
fn a_case_that_declares_an_invariant_and_a_temporal_property_refuses() {
    refused_with(
        Fields {
            invariant: Some("safety".to_owned()),
            temporal: Some("progress".to_owned()),
            ..Fields::default()
        },
        "stray: a case checks one property",
    );
}

#[test]
fn a_tlc_case_without_one_named_property_refuses() {
    let property = |invariant: Option<&str>, temporal: Option<&str>| Fields {
        invariant: invariant.map(str::to_owned),
        temporal: temporal.map(str::to_owned),
        ..Fields::default()
    };
    for fields in [
        property(None, None),
        property(Some("safety,agreement"), None),
        property(None, Some("progress, liveness")),
        property(Some("true"), None),
    ] {
        refused_with(fields, "stray: a tlc case names one property");
    }
    let simulate = Fields {
        command: Command::Simulate,
        ..property(Some("safety"), None)
    };
    for fields in [
        Fields {
            command: Command::Typecheck,
            ..Fields::default()
        },
        Fields {
            command: Command::Replay,
            ..Fields::default()
        },
        simulate,
        property(Some("runSafety"), None),
        property(None, Some("progress")),
    ] {
        assert!(stray(fields.clone()).is_ok(), "{fields:?}");
    }
}

#[test]
fn a_recipe_on_a_session_case_refuses() {
    refused_with(
        Fields {
            invariant: Some("safety".to_owned()),
            expected: Expected::Violation,
            recipe: vec!["init".to_owned()],
            ..Fields::default()
        },
        "stray: a recipe applies only to a family case",
    );
}

#[test]
fn a_depth_on_a_violation_or_a_trace_length_on_a_passing_check_refuses() {
    let tlc = Fields {
        invariant: Some("safety".to_owned()),
        ..Fields::default()
    };
    for (fields, opening) in [
        (
            Fields {
                depth: Some(4),
                expected: Expected::Violation,
                ..tlc.clone()
            },
            "stray: a depth applies",
        ),
        (
            Fields {
                after: Some(3),
                ..tlc.clone()
            },
            "stray: a trace length applies",
        ),
        (
            Fields {
                trace: Some(5),
                ..tlc.clone()
            },
            "stray: a trace length applies",
        ),
    ] {
        refused_with(fields, opening);
    }
}

#[test]
fn settings_that_name_one_constant_twice_refuse() {
    let twice = Fields {
        invariant: Some("safety".to_owned()),
        settings: vec![
            ("FAULTS".to_owned(), "3".to_owned()),
            ("FAULTS".to_owned(), "2".to_owned()),
        ],
        ..Fields::default()
    };
    assert_eq!(
        stray(twice.clone()).err().as_deref(),
        Some("stray: the settings name 'FAULTS' twice")
    );
    let once = Fields {
        settings: twice.settings[..1].to_vec(),
        ..twice
    };
    assert!(stray(once).is_ok());
}
