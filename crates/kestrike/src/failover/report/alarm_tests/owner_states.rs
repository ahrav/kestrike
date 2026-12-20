//! Cases of the five rows on a state of an owner that a report entry alone shows: `retirement-parked-fresh`,
//! `fresh-refused`, `owner-stalled`, `owner-ended-fault` and `metadata-unsupported`.
//!
//! Each row's control fires that row and no other report row, so the five states stay apart from each other and
//! from the states the earlier rows read. An entry whose recovery store reads `unknown` is outside that: it pages
//! `unknown-recovery-write` whatever else it reads, and the controls here hold no such store class. The clean twin
//! of the parked fresh acquisition is the entry `retirement-requested` reads, and the clean twin of the fresh
//! refusal is an entry no report row reads. Every history the cases judge is sealed by the fixture writer and
//! accepted by the reader, an edited one included, so no case reads an entry the report contract refuses.

use serde_json::Value;

use super::controls::Step;
use super::{
    catalog, controls, fired, fired_on_entries, report_rows_fired, report_rows_firing, row,
};
use crate::failover::report::{Ended, Metadata, Phase, RecoveryNext, VolumeEntry};
use crate::failover::serving::State;

/// The five rows, in catalog order.
const ROWS: [&str; 5] = [
    "retirement-parked-fresh",
    "fresh-refused",
    "owner-stalled",
    "owner-ended-fault",
    "metadata-unsupported",
];

/// `steps` with `edit` applied to the one entry of each report.
fn edited(steps: &[Step], edit: impl Fn(&mut VolumeEntry)) -> Vec<Step> {
    let mut steps = steps.to_vec();
    for step in &mut steps {
        if let Step::Report { entries, .. } = step {
            edit(&mut entries[0]);
        }
    }
    steps
}

/// The control history of the shipped row `id`, and the row.
fn control(catalog: &Value, id: &str) -> (Value, Vec<Step>) {
    let row = row(catalog, id);
    let history = controls::history(&row, row["control"].as_str().unwrap());
    (row, history)
}

/// Each of the five rows ships at ticket severity over the host report, and its control history fires that row
/// once and no other report row. The state's entry held for one report more than the longest report window still
/// fires that row once and no other, so no row of a longer window reads the state. The clean twin of
/// `retirement-parked-fresh`, the parked entry of a tenure whose serving authority requested the flip, fires
/// `retirement-requested` once and nothing else, and the clean twin of `fresh-refused`, a fresh refusal behind its
/// acknowledged bump, fires no report row. Each of those two twins differs from its control in the fields the
/// row's filter reads and in fields it does not. With the filtered fields set as the control's, and the recovery
/// labels the writer admits beside them, the twin fires the row, so the other fields decide nothing: the parked
/// twin keeps its tenure, its serving state and its withdrawal cause, and the refused twin its check and its
/// store class.
#[test]
fn each_owner_state_control_fires_its_row_alone_and_the_parked_twin_fires_the_request_row() {
    let catalog = catalog();
    for id in ROWS {
        let (row, history) = control(&catalog, id);
        assert_eq!(
            (row["source"].as_str(), row["severity"].as_str()),
            (Some("report"), Some("ticket")),
            "{id}"
        );
        let once = [(id.to_owned(), 1)];
        assert_eq!(report_rows_fired(&catalog, &history), once, "{id}");
        let Some(Step::Report { entries, .. }) = history.last() else {
            panic!("{id}: the control ends on a report");
        };
        let (held, _) = report_rows_firing(entries[0]);
        assert_eq!(held, once, "{id} held past every window");
    }
    let parked = row(&catalog, "retirement-parked-fresh");
    let requested = controls::history(&parked, "retirement_parked_fresh.clean");
    assert_eq!(
        report_rows_fired(&catalog, &requested),
        [("retirement-requested".to_owned(), 1)]
    );
    let refused = row(&catalog, "fresh-refused");
    let bumped = controls::history(&refused, "fresh_refused.clean");
    assert_eq!(report_rows_fired(&catalog, &bumped), []);
    let as_control = edited(&requested, |entry| {
        entry.recovery = controls::retirement_parked_fresh().fault;
        entry.flip = false;
    });
    assert_eq!(fired(&parked, &as_control).len(), 1);
    let as_control = edited(&bumped, |entry| {
        entry.recovery.next = Some(RecoveryNext::Stop);
    });
    assert_eq!(fired(&refused, &as_control).len(), 1);
}

/// Each row reads its one label and its filter's phases, and stays silent beside them. With every filtered field
/// as the control's, `retirement-parked-fresh` stays silent on an exit label other than `retire`, a rerun's or a
/// fault's, and `fresh-refused` on an outcome that reads unavailable. `metadata-unsupported` fires on one report
/// of an `unsupported` entry in phase `recovering` and in phase `withdrawn`, and stays silent on that entry in
/// every other phase and with no phase.
#[test]
fn each_owner_state_row_stays_silent_on_another_label_and_outside_its_phases() {
    let catalog = catalog();
    let (parked, history) = control(&catalog, "retirement-parked-fresh");
    for label in [Ended::Rerun, Ended::Fault] {
        let other = edited(&history, |entry| entry.ended = Some(label));
        assert_eq!(fired(&parked, &other), [], "{label:?}");
    }
    let (refused, history) = control(&catalog, "fresh-refused");
    let unlabelled = edited(&history, |entry| entry.recovery.outcome = None);
    assert_eq!(fired(&refused, &unlabelled), []);
    let phases = [
        (Some(Phase::Recovering), Some(State::Recovering), 1),
        (Some(Phase::Withdrawn), Some(State::Withdrawn), 1),
        (Some(Phase::Serving), Some(State::Serving), 0),
        (Some(Phase::Held), Some(State::Recovering), 0),
        (Some(Phase::Parked), None, 0),
        (Some(Phase::Starting), None, 0),
        (Some(Phase::Standby), None, 0),
        (Some(Phase::Closing), Some(State::Closed), 0),
        (None, None, 0),
    ];
    for (phase, serving, fires) in phases {
        let entry = VolumeEntry {
            metadata: Some(Metadata::Unsupported),
            phase,
            serving,
            ..controls::owner()
        };
        assert_eq!(
            fired_on_entries("metadata-unsupported", &[entry]),
            fires,
            "{phase:?}"
        );
    }
}
