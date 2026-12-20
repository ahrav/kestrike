//! Cases of the `flat` condition: the validator's rules for a row under it.
//!
//! A `flat` row reads a counter of its pinned contract and fires when the counter shows no rise across the row's
//! window of consecutive records of one reset identity. The cases plant the condition on a shipped counter row,
//! so they hold whatever rows the catalog ships under it.

use serde_json::{Value, json};

use super::{Refusal, catalog, controls, row_at, validate};

/// The shipped row the cases plant `flat` on: a report counter the contract resets at the tenure.
const PLANTED: &str = "read-defect";

/// The shipped catalog with [`PLANTED`] turned into a `flat` row: a window of six reports under an assumed basis,
/// and a `where` filter on the owner role, which `delta` refuses and `flat` takes.
fn planted() -> Value {
    let mut catalog = catalog();
    let at = row_at(&catalog, PLANTED);
    let row = &mut catalog["rows"][at];
    row["condition"] = json!({"op": "flat"});
    row["window"] = json!({"reports": 6});
    row["basis"] = json!({"window.reports": "assumed"});
    row["where"] = json!([{"field": "entries.role", "in": ["owner"]}]);
    catalog
}

/// The validator's rules for `flat`. A row under it over a counter validates with a `where` filter, under either
/// missing policy, and with a derived window of one report. The validator refuses it on a signal with no reset
/// identity, on a window in microseconds, on a window above one report labelled `derived`, with a number in its
/// condition, and with a guard on a completeness flag; and a level condition on the counter stays refused.
#[test]
fn the_validator_holds_a_flat_row_to_a_counter_and_a_window_in_reports() {
    let names = controls::names();
    let edited = |edit: &dyn Fn(&mut Value)| {
        let mut catalog = planted();
        let at = row_at(&catalog, PLANTED);
        edit(&mut catalog["rows"][at]);
        validate(&catalog, &names)
    };
    assert_eq!(edited(&|_| {}), [], "a flat row over a counter");
    assert_eq!(
        edited(&|row| row["missing"] = "breach".into()),
        [],
        "flat takes either missing policy"
    );
    let one = |row: &mut Value| {
        row["window"] = json!({"reports": 1});
        row["basis"] = json!({"window.reports": "derived"});
    };
    assert_eq!(edited(&one), [], "a window of one report is derived");
    type Plant<'a> = (&'a str, &'a dyn Fn(&mut Value));
    let cases: &[Plant<'_>] = &[
        (
            "flat on entries.recovery.age_us, which is no counter",
            &|row| row["signal"] = "entries.recovery.age_us".into(),
        ),
        ("a run condition counts reports", &|row| {
            row["window"] = json!({"us": 60_000_000});
            row["basis"] = json!({"window.us": "assumed"});
        }),
        (
            "window.reports is derived and is no window of one report, count of one or fraction above zero",
            &|row| row["basis"] = json!({"window.reports": "derived"}),
        ),
        ("condition keys {\"at_least\", \"op\"}", &|row| {
            row["condition"]["at_least"] = 1.into()
        }),
        (
            "entries.read_defects is a counter, which only delta and flat read",
            &|row| row["condition"] = json!({"op": "positive"}),
        ),
    ];
    for (reason, edit) in cases {
        let refusals = edited(edit);
        let expected = Refusal {
            row: PLANTED.to_owned(),
            reason: (*reason).to_owned(),
        };
        assert!(refusals.contains(&expected), "{reason}: {refusals:?}");
    }
    // The report contract holds no completeness flag, so the guard is planted on a status counter.
    let mut guarded = catalog();
    let at = row_at(&guarded, "report-forged");
    let row = &mut guarded["rows"][at];
    row["condition"] = json!({"op": "flat"});
    row["basis"] = json!({"window.reports": "derived"});
    row["guard"] = json!([{"field": "zones.flags.store", "in": [false]}]);
    let expected = Refusal {
        row: "report-forged".to_owned(),
        reason: "flat takes no completeness guard".to_owned(),
    };
    assert_eq!(validate(&guarded, &names), [expected]);
}
