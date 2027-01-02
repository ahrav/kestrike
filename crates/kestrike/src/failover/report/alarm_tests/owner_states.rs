//! Cases of six rows on a state of an owner that a report entry alone shows: `retirement-parked-fresh`,
//! `fresh-refused`, `owner-stalled`, `owner-ended-fault`, `metadata-unsupported` and `device-refused`.
//!
//! Each row's control fires that row and no other report row, so the six states stay apart from each other and
//! from the states the earlier rows read. An entry whose recovery store reads `unknown` is outside that: it pages
//! `unknown-recovery-write` whatever else it reads, and the controls here hold no such store class. The clean twin
//! of the parked fresh acquisition is the entry `retirement-requested` reads, and the clean twin of the fresh
//! refusal is an entry no report row reads. Every history those cases judge is sealed by the fixture writer and
//! accepted by the reader, an edited one included, so none of them reads an entry the report contract refuses.
//!
//! Two tables written here hold what the rows ship with: each row's procedure, route class, window and basis
//! ([`ROWS`]), and the labels and the filter values each row fires on ([`READS`]). Their cases read no expected
//! value from the catalog, so a row whose signal, filter, missing policy, window, procedure or route changes fails
//! here by the value that changed. The case of [`READS`] sets one field of each accepted view to every value the
//! field can read, and judges the row's label and filter alone: not every such view is one a writer seals.
//!
//! Two rows outside those six and both tables have cases here. The case of `capture-side-list` holds that the row fires
//! once for a run of matching reports of one host, shard and volume, across tenures. The case of
//! `withdrawn-regression` holds that the row fires once for each withdrawn tenure, and the class the row ships with,
//! which the validator leaves to either value. Two cases beside it hold the same under each watermark label, on the row
//! that pages the withdrawal there, and every other report row's count with it.

use serde_json::{Value, json};

use super::controls::Step;
use super::{
    Deltas, Kind, PINNED, accepted, catalog, controls, evaluate, fired, fired_on_entries,
    firing_times, report, report_rows_fired, report_rows_firing, row, with_value,
};
use crate::failover::report::{
    Captures, Ended, Metadata, Phase, RecoveryNext, VolumeEntry, WATERMARKS, Watermark, Withdrawal,
};
use crate::failover::serving::State;
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

/// The six rows, in catalog order, each with the procedure it opens, the route class its ticket takes, its window
/// in reports and the basis of that number. The ownership route guide lists the first row among the rows that
/// name their procedures directly, and the recovery route guide the next four; `device-refused` names that guide
/// itself. The windows of `fresh-refused` and of `owner-stalled` are working values, so they carry the basis
/// `assumed`, under which the catalog caps a row at ticket severity; a window of one report follows from the row's
/// form.
const ROWS: [(&str, &str, &str, usize, &str); 6] = [
    (
        "retirement-parked-fresh",
        "RB-retirement",
        "ownership",
        1,
        "derived",
    ),
    ("fresh-refused", "RB-blocker", "recovery", 3, "assumed"),
    ("owner-stalled", "RB-blocker", "recovery", 6, "assumed"),
    ("owner-ended-fault", "RB-blocker", "recovery", 1, "derived"),
    (
        "metadata-unsupported",
        "RB-blocker",
        "recovery",
        1,
        "derived",
    ),
    (
        "device-refused",
        "RB-route-recovery",
        "recovery",
        1,
        "derived",
    ),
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

#[test]
fn each_owner_state_control_fires_its_row_alone_and_the_parked_twin_fires_the_request_row() {
    let catalog = catalog();
    for (id, runbook, route, ..) in ROWS {
        let (row, history) = control(&catalog, id);
        assert_eq!(
            (row["source"].as_str(), row["severity"].as_str()),
            (Some("report"), Some("ticket")),
            "{id}"
        );
        assert_eq!(
            (row["runbook"].as_str(), row["route"].as_str()),
            (Some(runbook), Some(route)),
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
        (entry.flip, entry.withdrawal) = (false, Some(Withdrawal::Conflict));
    });
    assert_eq!(
        fired(&parked, &as_control).len(),
        1,
        "the parked twin fires the row under the control's recovery part and a clear flip bit"
    );
    let as_control = edited(&bumped, |entry| {
        entry.recovery.next = Some(RecoveryNext::Stop);
    });
    assert_eq!(
        fired(&refused, &as_control).len(),
        1,
        "the refused twin fires the row under the control's next step"
    );
    let once = |id: &str| vec![(id.to_owned(), 1)];
    for id in [
        "hold-no-holder",
        "hold-no-holder-serving",
        "retirement-requested",
        "retirement-by-format",
    ] {
        let (row, history) = control(&catalog, id);
        assert_eq!(row["severity"], "page", "{id}");
        assert_eq!(report_rows_fired(&catalog, &history), once(id), "{id}");
    }
    let (_, parked) = control(&catalog, "retirement-by-format");
    let flipped = edited(&parked, |entry| {
        (entry.serving, entry.flip) = (Some(State::Withdrawn), true);
        entry.withdrawal = Some(Withdrawal::ForceDetach);
    });
    assert_eq!(
        report_rows_fired(&catalog, &flipped),
        once("retirement-requested"),
        "a parked request that carries the flip flag beside the foreign format"
    );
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

/// A report field and the values a row names for it.
type Named = (&'static str, &'static [&'static str]);

/// What each row fires on: the labels of its signal, for the five rows that read a label, and for each field of
/// its `where` filter the values the filter admits. `owner-stalled` reads a count and names no label.
const READS: [(&str, &[&str], &[Named]); 6] = [
    (
        "retirement-parked-fresh",
        &["retire"],
        &[
            ("entries.role", &["owner"]),
            ("entries.recovery.kind", &["fresh"]),
            ("entries.recovery.next", &["flip"]),
            ("entries.flip", &["false"]),
        ],
    ),
    (
        "fresh-refused",
        &["refused"],
        &[
            ("entries.recovery.kind", &["fresh"]),
            ("entries.recovery.next", &["stop"]),
        ],
    ),
    (
        "owner-stalled",
        &[],
        &[
            ("entries.role", &["owner"]),
            ("entries.phase", &["serving"]),
        ],
    ),
    (
        "owner-ended-fault",
        &["fault"],
        &[("entries.role", &["owner"])],
    ),
    (
        "metadata-unsupported",
        &["unsupported"],
        &[("entries.phase", &["recovering", "withdrawn"])],
    ),
    (
        "device-refused",
        &["other-device", "blank-device"],
        &[
            ("entries.phase", &["parked"]),
            ("entries.ended", &["refused"]),
        ],
    ),
];

/// Every value the report field `field` can read: each label of its table, or the two values of a flag, and null.
fn domain(field: &str) -> Vec<Value> {
    let report = &PINNED["report"];
    let mut values: Vec<Value> = match report.table(field) {
        Some(labels) => labels.iter().map(|label| label.as_str().into()).collect(),
        None => {
            assert_eq!(report.kind(field), Some(Kind::Flag), "{field}");
            vec![false.into(), true.into()]
        }
    };
    values.push(Value::Null);
    values
}

/// Each row fires on the values [`READS`] gives it and on no other. Over the row's control with one field set in
/// every record, to each label of the field's table, each value of a flag, and null, the row fires once where the
/// value is one its signal or its filter names, and never otherwise. A signal or a filter that takes one label
/// more fires on that label, one that loses a label stays silent on it, a row that loses a filter fires on every
/// value of its field, and a label row that reads a missing value as a breach fires on null: each of the four
/// reads a null label as quiet.
#[test]
fn each_owner_state_row_fires_on_the_values_it_ships_with_and_on_no_other() {
    let catalog = catalog();
    for (id, labels, admits) in READS {
        let (row, history) = control(&catalog, id);
        let inputs = accepted(id, &history);
        let signal = row["signal"].as_str().unwrap();
        let read = (!labels.is_empty()).then_some((signal, labels));
        for (field, named) in read.into_iter().chain(admits.iter().copied()) {
            for value in domain(field) {
                let text = (value.as_str()).map_or_else(|| value.to_string(), str::to_owned);
                let fires = usize::from(named.contains(&text.as_str()));
                let set = with_value(&inputs, field, &value);
                assert_eq!(
                    evaluate(&row, &set, Deltas::ResetAware).len(),
                    fires,
                    "{id} with {field} = {value}"
                );
            }
        }
    }
}

/// Each row fires at the window [`ROWS`] gives it and not one report before, over the first reports of its
/// control: as many as that window, and one more for `owner-stalled`, whose run opens on a baseline report that
/// is none of its six. The control is built from the row's own window, so a row judged over its whole control
/// fires once whatever its window reads; cut at the window written here, a row whose window is one report longer
/// raises nothing, and one whose window is one report shorter fires a report early. Each row names the basis
/// written here for its window.
#[test]
fn each_owner_state_row_fires_at_the_window_it_ships_with_and_names_its_basis() {
    let catalog = catalog();
    for (id, _, _, window, basis) in ROWS {
        let (row, history) = control(&catalog, id);
        let records = window + usize::from(row["condition"]["op"] == "flat");
        let first = |count: usize| &history[..count.min(history.len())];
        assert_eq!(fired(&row, first(records)).len(), 1, "{id}: at its window");
        if records > 1 {
            let before = fired(&row, first(records - 1));
            assert_eq!(before, [], "{id}: one report before its window");
        }
        assert_eq!(row["basis"], json!({"window.reports": basis}), "{id}");
    }
}

/// `owner-ended-fault` reads no tenure: its series is the writer host, the shard and the volume, its condition
/// `in` holds on one report, and it reads a missing value as quiet. So it fires once on a run of consecutive
/// reports whose entry reads the label: three reports of one successor fire on the first alone. A report that
/// omits the entry, an entry with no label and an entry with another label each end the run, and the label fires
/// again on the report behind. A second successor's label on the next report continues the run and fires
/// nothing. The firings expected here are written from that rule. A row that keyed its series by the tenure
/// would fire twice on the two successors, and one that held its latch across an omitted entry would fire once
/// where the case expects two.
#[test]
fn the_fault_row_fires_once_a_run_of_labelled_reports_across_tenures() {
    let fault = row(&catalog(), "owner-ended-fault");
    assert_eq!(fault["missing"], "quiet");
    let successor = |epoch: u32, ended: Option<Ended>| {
        report(VolumeEntry {
            ended,
            phase: Some(Phase::Serving),
            tenure: Some((
                ShardGeneration::new(1).unwrap(),
                ActivatedEpoch::new(epoch).unwrap(),
            )),
            ..controls::owner()
        })
    };
    let labelled = |epoch: u32| successor(epoch, Some(Ended::Fault));
    let held = vec![labelled(2); 3];
    let (on, at) = firing_times(&fault, &held);
    assert_eq!(on, [at[0]], "one run of one tenure");
    let mut omitted = held;
    let Step::Report { entries, .. } = &mut omitted[1] else {
        panic!("a report");
    };
    entries.clear();
    let (on, at) = firing_times(&fault, &omitted);
    assert_eq!(on, [at[0], at[2]], "an omitted entry ends the run");
    let unlabelled = [labelled(2), successor(2, None), labelled(2)];
    let (on, at) = firing_times(&fault, &unlabelled);
    assert_eq!(on, [at[0], at[2]], "an entry with no label ends the run");
    let behind = [labelled(2), labelled(4)];
    let (on, at) = firing_times(&fault, &behind);
    assert_eq!(on, [at[0]], "a second tenure continues the run");
    let apart = [labelled(2), successor(4, Some(Ended::Rerun)), labelled(6)];
    let (on, at) = firing_times(&fault, &apart);
    assert_eq!(on, [at[0], at[2]], "another label ends the run");
}

/// `withdrawn-regression` fires once for each tenure withdrawn for a store regression. A second tenure withdrawn in the
/// report behind the first fires of its own, with or without a serving tenure's entry or a report with no entry between
/// the two. A further report of a withdrawal that fired adds nothing, directly behind the first one, behind the next
/// tenure's withdrawal or behind a report with no entry. A row that fired once for a run would leave the second owner's
/// withdrawal with no page and page the first one again behind the gap, and a row that kept the last tenure alone would
/// page the first withdrawal twice. The row ships as a protocol event: the label it reads is a cause the serving
/// machine records, and it holds no threshold of an operator.
#[test]
fn the_regression_row_fires_for_each_withdrawn_tenure_of_a_run() {
    let regression = row(&catalog(), "withdrawn-regression");
    assert_eq!(regression["class"], "protocol-event");
    let tenure = |epoch: u32, serving, withdrawal| {
        report(VolumeEntry {
            serving: Some(serving),
            withdrawal,
            tenure: Some((
                ShardGeneration::new(1).unwrap(),
                ActivatedEpoch::new(epoch).unwrap(),
            )),
            ..controls::owner()
        })
    };
    let twin = controls::withdrawn_regression();
    let withdrawn = |epoch: u32| tenure(epoch, State::Withdrawn, twin.fault);
    let (on, at) = firing_times(&regression, &[withdrawn(2), withdrawn(2)]);
    assert_eq!(on, [at[0]], "one withdrawn tenure in two reports");
    let (on, at) = firing_times(&regression, &[withdrawn(2), withdrawn(4)]);
    assert_eq!(on, at, "a second withdrawn tenure fires of its own");
    let apart = [withdrawn(2), tenure(4, State::Serving, None), withdrawn(6)];
    let (on, at) = firing_times(&regression, &apart);
    assert_eq!(on, [at[0], at[2]], "a serving tenure between the two");
    let late = [withdrawn(2), withdrawn(4), withdrawn(2)];
    let (on, at) = firing_times(&regression, &late);
    assert_eq!(on, [at[0], at[1]], "a late report of the first withdrawal");
    let omitted = || Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: Vec::new(),
    };
    let parted = [withdrawn(2), omitted(), withdrawn(2)];
    let (on, at) = firing_times(&regression, &parted);
    assert_eq!(on, [at[0]], "one withdrawal that a report leaves out");
    let later = [withdrawn(2), omitted(), withdrawn(4)];
    let (on, at) = firing_times(&regression, &later);
    assert_eq!(on, [at[0], at[2]], "a later tenure's behind that report");
}

/// The entry of the tenure at the activated epoch `epoch` under `watermark`: withdrawn for `withdrawal`, or serving
/// where that is `None`.
fn of_tenure(epoch: u32, withdrawal: Option<Withdrawal>, watermark: Watermark) -> VolumeEntry {
    VolumeEntry {
        serving: Some(match withdrawal {
            Some(_) => State::Withdrawn,
            None => State::Serving,
        }),
        withdrawal,
        watermark,
        tenure: Some((
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(epoch).unwrap(),
        )),
        ..controls::owner()
    }
}

/// The row that pages a withdrawal for a store regression under `watermark`, and how often a run of serving entries
/// under that label fires it.
fn pages(watermark: Watermark) -> (&'static str, usize) {
    match watermark {
        Watermark::Unavailable | Watermark::Clear => ("withdrawn-regression", 0),
        Watermark::Regression | Watermark::Log | Watermark::Checkpoint => ("store-regression", 1),
        Watermark::Namespace => ("store-instance-change", 1),
    }
}

/// Each report row that fires over `stretches`, with its count of firings, in the order of the ids. A stretch is a run
/// of reports longer than every report window, each of which holds the stretch's one entry, or none.
fn fired_over(catalog: &Value, stretches: &[Option<VolumeEntry>]) -> Vec<(String, usize)> {
    let longest = (catalog["rows"].as_array().unwrap().iter())
        .filter(|row| row["source"] == "report")
        .filter_map(|row| row["window"]["reports"].as_u64())
        .max()
        .unwrap();
    let steps: Vec<Step> = (stretches.iter())
        .flat_map(|&entry| {
            (0..=longest).map(move |_| Step::Report {
                host: 1,
                state: Box::new(controls::host_state()),
                entries: entry.into_iter().collect(),
            })
        })
        .collect();
    let mut fired = report_rows_fired(catalog, &steps);
    fired.sort_unstable();
    fired
}

/// Under each watermark label two tenures withdrawn for a store regression, one behind the other and each in a run of
/// reports longer than every report window, fire the row that pages the withdrawal there twice and no other report row.
/// With a deferred registrant's label on each entry `registrant-foreign` fires as well, once for the run of both
/// tenures. Two serving tenures under the same label stay one run of the client's alarm: the row of the label fires
/// once, and a clear or unread watermark fires nothing. A tenure withdrawn behind such a serving entry fires for its
/// withdrawal, whether or not the serving entry was the same tenure's. With one report for each of the two withdrawn
/// tenures each report fires the row at its own instant.
#[test]
fn each_of_two_withdrawn_tenures_pages_under_each_watermark_and_no_other_count_moves() {
    let catalog = catalog();
    let (deferred, _) = controls::registrant_deferred();
    let rows = |watermark, registrants, tenures: &[(u32, Option<Withdrawal>)]| {
        let stretches: Vec<Option<VolumeEntry>> = (tenures.iter())
            .map(|&(epoch, withdrawal)| {
                Some(VolumeEntry {
                    registrants,
                    ..of_tenure(epoch, withdrawal, watermark)
                })
            })
            .collect();
        fired_over(&catalog, &stretches)
    };
    let plain = controls::owner().registrants;
    let regressed = Some(Withdrawal::Regression);
    for &watermark in WATERMARKS {
        let (pages, alarm) = pages(watermark);
        let withdrawals = [(2, regressed), (4, regressed)];
        let foreign = ("registrant-foreign", 1);
        let cases = [
            (plain, withdrawals, vec![(pages, 2)]),
            (deferred, withdrawals, vec![foreign, (pages, 2)]),
            (plain, [(2, None), (4, None)], vec![(pages, 1); alarm]),
            (plain, [(2, None), (2, regressed)], vec![(pages, alarm + 1)]),
            (plain, [(2, None), (4, regressed)], vec![(pages, alarm + 1)]),
        ];
        for (registrants, tenures, expected) in cases {
            let fired = rows(watermark, registrants, &tenures);
            let fired: Vec<(&str, usize)> = (fired.iter())
                .map(|(id, count)| (id.as_str(), *count))
                .collect();
            assert_eq!(
                fired, expected,
                "{watermark:?}, {registrants:?}, {tenures:?}"
            );
        }
        let adjacent = [2, 4].map(|epoch| report(of_tenure(epoch, regressed, watermark)));
        let (on, at) = firing_times(&row(&catalog, pages), &adjacent);
        assert_eq!(on, at, "{watermark:?}: one report each, at its own instant");
    }
}

/// Under each watermark label one withdrawal for a store regression fires the row that pages it there once, however
/// its reports are parted: by reports with no entry, by another tenure's serving entry, or by a later tenure's own
/// withdrawal, which fires of its own. An entry that serves under a label of the client's alarm fires at each start of
/// its run, also where the run opened on a withdrawal that had fired. No other report row fires.
#[test]
fn a_parted_withdrawal_pages_once_under_each_watermark_and_a_serving_entry_at_each_return() {
    let catalog = catalog();
    let mut refused = Vec::new();
    for &watermark in WATERMARKS {
        let (pages, alarm) = pages(watermark);
        let withdrawn = |epoch| Some(of_tenure(epoch, Some(Withdrawal::Regression), watermark));
        let serving = |epoch| Some(of_tenure(epoch, None, watermark));
        let clear = Some(of_tenure(4, None, Watermark::Clear));
        let cases = [
            ("omitted", vec![withdrawn(2), None, withdrawn(2)], 1),
            ("another value", vec![withdrawn(2), clear, withdrawn(2)], 1),
            ("a later one", vec![withdrawn(2), None, withdrawn(4)], 2),
            (
                "the first one late",
                vec![withdrawn(2), withdrawn(4), withdrawn(2)],
                2,
            ),
            (
                "a later one behind the returned one",
                vec![withdrawn(2), None, withdrawn(2), withdrawn(4)],
                2,
            ),
            (
                "the first one behind a later one",
                vec![withdrawn(2), None, withdrawn(4), None, withdrawn(2)],
                2,
            ),
            ("serving", vec![serving(2), None, serving(2)], 2 * alarm),
            (
                "serving, then withdrawn",
                vec![serving(2), None, withdrawn(2), None, withdrawn(2)],
                alarm + 1,
            ),
            (
                "serving behind the returned one",
                vec![withdrawn(2), None, withdrawn(2), serving(4)],
                1 + alarm,
            ),
        ];
        for (name, stretches, count) in cases {
            let fired = fired_over(&catalog, &stretches);
            let expected = match count {
                0 => Vec::new(),
                count => vec![(pages.to_owned(), count)],
            };
            if fired != expected {
                refused.push(format!("{watermark:?}, {name}: {fired:?} for {expected:?}"));
            }
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// A run that opens on a withdrawal the row has fired on fires at its next entry of the series. Under a label of the
/// client's alarm one withdrawal, a report with no entry, the same withdrawal again and a later tenure's serving entry
/// fire the row at the first report and at the last. A row whose returned withdrawal spent the start of its run would
/// call nobody for the next owner's alarm, and one that fired on it again would page one withdrawal twice.
#[test]
fn a_run_that_opens_on_a_fired_withdrawal_pages_at_the_serving_entry_behind_it() {
    let catalog = catalog();
    for (watermark, id) in [
        (Watermark::Log, "store-regression"),
        (Watermark::Namespace, "store-instance-change"),
    ] {
        let withdrawn = || report(of_tenure(2, Some(Withdrawal::Regression), watermark));
        let omitted = Step::Report {
            host: 1,
            state: Box::new(controls::host_state()),
            entries: Vec::new(),
        };
        let serving = report(of_tenure(4, None, watermark));
        let steps = [withdrawn(), omitted, withdrawn(), serving];
        let (on, at) = firing_times(&row(&catalog, id), &steps);
        assert_eq!(on, [at[0], at[3]], "{id}");
    }
}

#[test]
fn the_side_list_row_fires_once_a_run_of_flagged_reports_across_tenures() {
    let side = row(&catalog(), "capture-side-list");
    assert_eq!(side["missing"], "quiet");
    let twin = controls::capture_side_list();
    let tenure = |epoch: u32, captures| {
        report(VolumeEntry {
            captures,
            tenure: Some((
                ShardGeneration::new(1).unwrap(),
                ActivatedEpoch::new(epoch).unwrap(),
            )),
            ..controls::owner()
        })
    };
    let flagged = |epoch: u32| tenure(epoch, twin.fault);
    let held = vec![flagged(2); 3];
    let (on, at) = firing_times(&side, &held);
    assert_eq!(on, [at[0]], "one run of one tenure");
    let mut omitted = held;
    let Step::Report { entries, .. } = &mut omitted[1] else {
        panic!("a report");
    };
    entries.clear();
    let (on, at) = firing_times(&side, &omitted);
    assert_eq!(on, [at[0], at[2]], "an omitted entry ends the run");
    let again = Captures {
        abandoned: Some(2),
        ..twin.fault
    };
    let cleared = [flagged(2), tenure(4, twin.clean), tenure(4, again)];
    let (on, at) = firing_times(&side, &cleared);
    assert_eq!(on, [at[0], at[2]], "a clear flag ends the run");
    let behind = [flagged(2), flagged(4)];
    let (on, at) = firing_times(&side, &behind);
    assert_eq!(on, [at[0]], "a successor's flag continues the run");
}
