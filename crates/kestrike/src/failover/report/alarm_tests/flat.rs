//! Cases of the `flat` condition: the validator's rules for a row under it, and the reference evaluator's arm.
//!
//! A `flat` row reads a counter of the report contract and fires when the counter shows no rise across the row's
//! window of consecutive records of one reset identity. The first record of an identity is the run's baseline, so
//! a window of six reports spans six report periods. The validator's cases plant the condition on a shipped
//! counter row, and the evaluator's cases read the shipped row under it, `owner-stalled`.

use serde_json::{Value, json};

use super::controls::Step;
use super::{
    Deltas, Refusal, at, catalog, controls, evaluate, firing_times, report, row_at, validate,
};
use crate::failover::report::{Phase, RecordedRole, VolumeEntry};
use crate::failover::zone_loop::config::{FRESH_PERIODS, SILENT_PERIODS};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

/// The shipped row the validator's cases plant `flat` on: a report counter the contract resets at the tenure.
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

/// The validator's rules for `flat`. A row under it over a report counter validates with a `where` filter, under
/// either missing policy, and with a derived window of one report. The validator refuses it on a signal with no
/// reset identity, on a window in microseconds, on a window above one report labelled `derived`, with a number in
/// its condition, and on a counter of the status contract, whose count restarts from zero where it falls; and a
/// level condition on the counter stays refused.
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
    // A shipped `delta` row over a status counter, turned into a `flat` row of the same window.
    let mut status = catalog();
    let at = row_at(&status, "report-forged");
    let row = &mut status["rows"][at];
    assert_eq!(row["source"], "status");
    row["condition"] = json!({"op": "flat"});
    row["basis"] = json!({"window.reports": "derived"});
    let expected = Refusal {
        row: "report-forged".to_owned(),
        reason: "flat reads a counter of the report contract".to_owned(),
    };
    assert_eq!(validate(&status, &names), [expected]);
}

/// The window the evaluator's cases run under, in reports.
const WINDOW: usize = 6;
/// The terms the shipped window rests on: it is the zone loop's default count of silent periods, at which a host
/// that reports nothing reads as lost, and it is longer than the fresh window, so one quiet fresh window raises
/// nothing.
const _: () = assert!(WINDOW as u32 == SILENT_PERIODS && WINDOW as u32 > FRESH_PERIODS);
/// The time between two records the fixture seals, 10 s: the report period of the reconciler's fixture
/// configuration.
const PERIOD_US: u64 = 10_000_000;

/// The row the evaluator's cases read, the shipped `owner-stalled`: `flat` on the count of a tenure's completed
/// reads, over [`WINDOW`] reports of an owner entry in phase `serving`. Its window is an assumed number, so the row
/// ships at ticket severity, and it reads an unavailable count as quiet.
fn stalled() -> Value {
    let row = super::row(&catalog(), "owner-stalled");
    assert_eq!(row["condition"], json!({"op": "flat"}));
    assert_eq!(row["signal"], "entries.served");
    assert_eq!(row["window"], json!({"reports": WINDOW}));
    assert_eq!(row["basis"], json!({"window.reports": "assumed"}));
    assert_eq!(
        (row["severity"].as_str(), row["missing"].as_str()),
        (Some("ticket"), Some("quiet"))
    );
    row
}

/// The owner entry of host 1 in phase `serving` at epoch `epoch`, with `served` completed reads.
fn entry(served: Option<u64>, epoch: u32) -> VolumeEntry {
    VolumeEntry {
        tenure: Some((
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(epoch).unwrap(),
        )),
        phase: Some(Phase::Serving),
        served,
        ..controls::owner()
    }
}

/// One report of host 1 for each count of `served`, each holding the serving owner entry at epoch 2.
fn reports(served: &[u64]) -> Vec<Step> {
    (served.iter())
        .map(|count| report(entry(Some(*count), 2)))
        .collect()
}

/// A count that stays flat fires at its window and not one report before. The first report is the series'
/// baseline, so the row fires on the sixth report after it that shows no rise, six report periods behind the
/// baseline, which is 60 s at the fixture's period of 10 s. It fires once: the reports behind the window raise
/// nothing more. The window's first six records, the baseline and five reports with no rise, raise nothing; an
/// arm that counted the baseline among the window's records would fire on the last of them, as the same history
/// does under a window of five.
#[test]
fn a_flat_count_fires_at_its_window_and_not_one_report_before() {
    let row = stalled();
    let steps = reports(&[7; WINDOW + 3]);
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(on, [times[WINDOW]], "the sixth report behind the baseline");
    assert_eq!(
        on[0] - times[0],
        6 * PERIOD_US,
        "the firing stands six report periods behind the baseline, 60 s at the fixture's period"
    );
    let (on, _) = firing_times(&row, &steps[..WINDOW]);
    assert_eq!(on, Vec::<u64>::new(), "one report before the window");
    let mut five = row.clone();
    five["window"]["reports"] = 5.into();
    let (on, times) = firing_times(&five, &steps[..WINDOW]);
    assert_eq!(on, [times[5]], "a window of five fires one report earlier");
}

/// A rise inside the window ends the run: five reports with no rise, a rise, then five more raise nothing, since
/// the rising report is the baseline of the next run, and the sixth report behind it fires. A row that fired fires
/// again only behind a rise: the reports that follow its firing raise nothing, and six reports behind the next
/// rise fire a second time.
#[test]
fn a_rise_inside_the_window_ends_the_run() {
    let row = stalled();
    let mut served = vec![7; WINDOW];
    served.extend([8; WINDOW + 1]);
    let (on, times) = firing_times(&row, &reports(&served));
    assert_eq!(times.len(), 2 * WINDOW + 1);
    assert_eq!(on, [times[2 * WINDOW]], "six reports behind the rise");
    let (on, _) = firing_times(&row, &reports(&served[..2 * WINDOW]));
    assert_eq!(
        on,
        Vec::<u64>::new(),
        "five reports on each side of the rise"
    );
    let mut again = vec![7; WINDOW + 3];
    again.extend([9; WINDOW + 1]);
    let (on, times) = firing_times(&row, &reports(&again));
    assert_eq!(on, [times[WINDOW], times[2 * WINDOW + 3]]);
}

/// A reading below the run's highest is no rise and lowers no baseline. Within one tenure the count never falls
/// inside a boot, so the lower reading is a late report of an earlier boot: a baseline at 7, the late report at 5
/// and five reports at 7 fire on the last of them, the sixth record behind the baseline. An arm that took the
/// late report for its baseline would read the next 7 as a rise and stay silent, and so would an arm that ended
/// the run on any change of the count.
#[test]
fn a_reading_below_the_run_s_highest_is_no_rise_and_lowers_no_baseline() {
    let row = stalled();
    let boot = |boot| Step::Boot { host: 1, boot };
    let mut steps = vec![boot(2), report(entry(Some(7), 2)), boot(1)];
    steps.extend([report(entry(Some(5), 2)), boot(2)]);
    steps.extend(reports(&[7; WINDOW - 1]));
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(times.len(), WINDOW + 1);
    assert_eq!(on, [times[WINDOW]]);
}

/// A change of tenure starts a new series: the first report of the new tenure is its baseline, whatever its count
/// reads beside the old tenure's, so five flat reports of one tenure and the first six of the next raise nothing,
/// and the sixth report behind the new baseline fires. The control is the reset-blind evaluator, which counts the
/// new tenure's first reading against the old tenure's and fires on it. A run holds one tenure: behind one report
/// of another tenure, a report of the earlier tenure is a baseline again, whatever that tenure read before.
#[test]
fn a_change_of_tenure_starts_a_new_series() {
    let row = stalled();
    for first in [0, 7, 9] {
        let old = (0..WINDOW).map(|_| report(entry(Some(7), 2)));
        let new = (0..=WINDOW).map(|_| report(entry(Some(first), 4)));
        let steps: Vec<Step> = old.chain(new).collect();
        let (on, times) = firing_times(&row, &steps);
        assert_eq!(on, [times[2 * WINDOW]], "a new tenure at {first}");
    }
    let mut back = reports(&[7; WINDOW]);
    back.push(report(entry(Some(7), 4)));
    back.extend(reports(&[7; WINDOW + 1]));
    let (on, times) = firing_times(&row, &back);
    assert_eq!(on, [times[2 * WINDOW + 1]], "back at the earlier tenure");
    let old = (0..WINDOW).map(|_| report(entry(Some(7), 2)));
    let new = (0..=WINDOW).map(|_| report(entry(Some(0), 4)));
    let steps: Vec<Step> = old.chain(new).collect();
    let (inputs, _) = controls::sealed(&steps);
    let blind = evaluate(&row, &inputs, Deltas::ResetBlind);
    assert_eq!(
        blind.iter().map(|f| f.at_us).collect::<Vec<_>>(),
        [at(&inputs[WINDOW])],
        "the reset-blind evaluator fires on the new tenure's first report"
    );
}

/// A record outside the row's `where` filter ends the run: five flat reports, one report whose entry reads
/// another phase or another role at the same count, then a baseline and five flat reports raise nothing, and the
/// report behind them fires. A run the filtered record only paused would fire on the first report behind it.
#[test]
fn a_record_outside_the_filter_ends_the_run() {
    let row = stalled();
    let withdrawn = VolumeEntry {
        phase: Some(Phase::Withdrawn),
        ..entry(Some(7), 2)
    };
    let standby = VolumeEntry {
        role: Some(RecordedRole::Standby),
        ..entry(Some(7), 2)
    };
    for outside in [withdrawn, standby] {
        let mut steps = reports(&[7; WINDOW]);
        steps.push(report(outside));
        steps.extend(reports(&[7; WINDOW + 1]));
        let (on, times) = firing_times(&row, &steps);
        assert_eq!(times.len(), 2 * WINDOW + 2);
        assert_eq!(on, [times[2 * WINDOW + 1]], "{:?}", outside.phase);
    }
}

/// An unavailable counter follows `missing`. Under `quiet` a report whose count reads null, whose entry holds no
/// tenure, or that omits the entry ends the run, so the next reading is a baseline and the sixth report behind it
/// fires. Under `breach` the same report counts as one with no rise and fills the window, and six reports whose
/// count reads null fire with no baseline at all, where the quiet row stays silent. Under `breach` a series' first
/// reading, with only unavailable reports before it, is a baseline: it ends their run, so five unavailable reports
/// and two readings raise nothing, and a row that fired on six unavailable reports fires again on the sixth
/// report behind that baseline.
#[test]
fn an_unavailable_count_follows_the_missing_policy() {
    let quiet = stalled();
    assert_eq!(quiet["missing"], "quiet");
    let mut breach = quiet.clone();
    breach["missing"] = "breach".into();
    let untenured = VolumeEntry {
        tenure: None,
        ..entry(Some(7), 2)
    };
    let omitted = Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: Vec::new(),
    };
    let unavailable = [
        ("a null count", report(entry(None, 2))),
        ("no tenure", report(untenured)),
        ("an omitted entry", omitted),
    ];
    for (name, gap) in unavailable {
        let mut steps = reports(&[7; WINDOW]);
        steps.push(gap);
        steps.extend(reports(&[7; WINDOW + 1]));
        let (on, times) = firing_times(&quiet, &steps);
        assert_eq!(on, [times[2 * WINDOW + 1]], "quiet: {name} ends the run");
        let (on, times) = firing_times(&breach, &steps);
        assert_eq!(on, [times[WINDOW]], "breach: {name} counts as no rise");
    }
    let nulls: Vec<Step> = (0..WINDOW).map(|_| report(entry(None, 2))).collect();
    let (on, _) = firing_times(&quiet, &nulls);
    assert_eq!(on, Vec::<u64>::new(), "quiet: no reading, no run");
    let (on, times) = firing_times(&breach, &nulls);
    assert_eq!(on, [times[WINDOW - 1]], "breach: six unavailable reports");
    let mut behind = nulls[..WINDOW - 1].to_vec();
    behind.extend(reports(&[7; 2]));
    let (on, _) = firing_times(&breach, &behind);
    assert_eq!(
        on,
        Vec::<u64>::new(),
        "breach: a first reading is a baseline"
    );
    let mut again = nulls;
    again.extend(reports(&[7; WINDOW + 1]));
    let (on, times) = firing_times(&breach, &again);
    assert_eq!(on, [times[WINDOW - 1], times[2 * WINDOW]]);
}
