//! Cases of the five rows on a state of an owner that a report entry alone shows: `retirement-parked-fresh`,
//! `fresh-refused`, `owner-stalled`, `owner-ended-fault` and `metadata-unsupported`.
//!
//! Each row's control fires that row and no other report row, so the five states stay apart from each other and
//! from the states the earlier rows read. An entry whose recovery store reads `unknown` is outside that: it pages
//! `unknown-recovery-write` whatever else it reads, and the controls here hold no such store class. The clean twin
//! of the parked fresh acquisition is the entry `retirement-requested` reads, and the clean twin of the fresh
//! refusal is an entry no report row reads.

use serde_json::Value;

use super::controls::Step;
use super::{
    Deltas, Input, catalog, controls, evaluate, report_rows_fired, report_rows_firing, row,
    with_value,
};

/// The five rows, in catalog order.
const ROWS: [&str; 5] = [
    "retirement-parked-fresh",
    "fresh-refused",
    "owner-stalled",
    "owner-ended-fault",
    "metadata-unsupported",
];

/// The ids of the report rows of `catalog` that fire over `steps`, in catalog order.
fn firing(catalog: &Value, steps: &[Step]) -> Vec<String> {
    let fired = report_rows_fired(catalog, steps);
    fired.into_iter().map(|(id, _)| id).collect()
}

/// The sealed records of the clean twin of `id`, each with `field` set to `value`.
fn clean_with(catalog: &Value, id: &str, field: &str, value: Value) -> (Value, Vec<Input>) {
    let row = row(catalog, id);
    let clean = controls::history(&row, row["clean"].as_str().unwrap());
    let (inputs, refused) = controls::sealed(&clean);
    assert_eq!(refused, [], "{id}: every clean record is accepted");
    let inputs = with_value(&inputs, field, &value);
    (row, inputs)
}

/// Each of the five rows ships at ticket severity over the host report, and its control history fires that row
/// alone among the report rows. The state's entry held for one report more than the longest report window still
/// fires that row once and no other, so no row of a longer window reads the state. The clean twin of
/// `retirement-parked-fresh`, the parked entry of a tenure whose serving authority requested the flip, fires
/// `retirement-requested` alone, and the clean twin of `fresh-refused`, a fresh refusal behind its acknowledged
/// bump, fires no report row. Each of those two twins differs from its control in the fields the row's filter
/// reads and in fields it does not: with the filtered fields set as the control's, the twin fires the row, so the
/// other fields decide nothing.
#[test]
fn each_owner_state_control_fires_its_row_alone_and_the_parked_twin_fires_the_request_row() {
    let catalog = catalog();
    for id in ROWS {
        let row = row(&catalog, id);
        assert_eq!(
            (row["source"].as_str(), row["severity"].as_str()),
            (Some("report"), Some("ticket")),
            "{id}"
        );
        let control = controls::history(&row, row["control"].as_str().unwrap());
        assert_eq!(firing(&catalog, &control), [id], "{id}");
        let Some(Step::Report { entries, .. }) = control.last() else {
            panic!("{id}: the control ends on a report");
        };
        let (held, _) = report_rows_firing(entries[0]);
        assert_eq!(held, [(id.to_owned(), 1)], "{id} held past every window");
    }
    let parked = row(&catalog, "retirement-parked-fresh");
    let requested = controls::history(&parked, "retirement_parked_fresh.clean");
    assert_eq!(firing(&catalog, &requested), ["retirement-requested"]);
    let refused = row(&catalog, "fresh-refused");
    let bumped = controls::history(&refused, "fresh_refused.clean");
    assert_eq!(firing(&catalog, &bumped), Vec::<String>::new());
    let id = "retirement-parked-fresh";
    let (rule, inputs) = clean_with(&catalog, id, "entries.flip", false.into());
    let inputs = with_value(&inputs, "entries.recovery.next", &"flip".into());
    assert_eq!(
        evaluate(&rule, &inputs, Deltas::ResetAware).len(),
        1,
        "{id}"
    );
    let id = "fresh-refused";
    let (rule, inputs) = clean_with(&catalog, id, "entries.recovery.next", "stop".into());
    assert_eq!(
        evaluate(&rule, &inputs, Deltas::ResetAware).len(),
        1,
        "{id}"
    );
}
