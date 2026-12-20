//! Cases of the five rows on a state of an owner that a report entry alone shows: `retirement-parked-fresh`,
//! `fresh-refused`, `owner-stalled`, `owner-ended-fault` and `metadata-unsupported`.
//!
//! Each row's control fires that row and no other report row, so the five states stay apart from each other and
//! from the states the earlier rows read. The clean twin of the parked fresh acquisition is the entry
//! `retirement-requested` reads, and the clean twin of the fresh refusal is an entry no report row reads.

use serde_json::Value;

use super::{catalog, controls, fired, row};

/// The five rows, in catalog order.
const ROWS: [&str; 5] = [
    "retirement-parked-fresh",
    "fresh-refused",
    "owner-stalled",
    "owner-ended-fault",
    "metadata-unsupported",
];

/// The report rows of `catalog` that fire over `steps`, by id, in catalog order.
fn firing(catalog: &Value, steps: &[controls::Step]) -> Vec<String> {
    let rows = catalog["rows"].as_array().unwrap();
    (rows.iter())
        .filter(|row| row["source"] == "report" && !fired(row, steps).is_empty())
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Each of the five rows ships at ticket severity over the host report, and its control history fires that row
/// alone among the report rows. The clean twin of `retirement-parked-fresh`, the parked entry of a tenure whose
/// serving authority requested the flip, fires `retirement-requested` alone, and the clean twin of `fresh-refused`,
/// a fresh refusal behind its acknowledged bump, fires no report row.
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
    }
    let parked = row(&catalog, "retirement-parked-fresh");
    let requested = controls::history(&parked, "retirement_parked_fresh.clean");
    assert_eq!(firing(&catalog, &requested), ["retirement-requested"]);
    let refused = row(&catalog, "fresh-refused");
    let bumped = controls::history(&refused, "fresh_refused.clean");
    assert_eq!(firing(&catalog, &bumped), Vec::<String>::new());
}
