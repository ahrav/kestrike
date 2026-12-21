//! Cases of the `flat` condition: the validator's rules for a row under it, and the reference evaluator's arm.
//!
//! A `flat` row reads a counter of the report contract and fires when the counter shows no rise across the row's
//! window of consecutive records of one reset identity. The first reading of a run is its baseline, so a window
//! of six reports spans six report periods. The validator's cases plant the condition on a shipped counter row,
//! and the evaluator's cases read the shipped row under it, `owner-stalled`.

use serde_json::{Value, json};

use super::controls::Step;
use super::{
    Deltas, Refusal, accepted, at, catalog, controls, evaluate, firing_times, report, row_at,
    validate,
};
use crate::failover::report::{Phase, RecordedRole, Recovery, VolumeEntry};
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
/// that reports nothing reads as lost, and it is longer than the default fresh window, so one quiet fresh window
/// raises nothing. The pin holds the defaults alone: a zone's configuration can state other counts.
const _: () = assert!(WINDOW as u32 == SILENT_PERIODS && WINDOW as u32 > FRESH_PERIODS);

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

/// The owner entry of host 1 in phase `serving` at the tenure of `generation` and `epoch`, with `served`
/// completed reads.
fn entry_at(served: Option<u64>, generation: u64, epoch: u32) -> VolumeEntry {
    VolumeEntry {
        tenure: Some((
            ShardGeneration::new(generation).unwrap(),
            ActivatedEpoch::new(epoch).unwrap(),
        )),
        phase: Some(Phase::Serving),
        served,
        ..controls::owner()
    }
}

/// The owner entry of host 1 in phase `serving` at generation 1 and epoch `epoch`, with `served` completed reads.
fn entry(served: Option<u64>, epoch: u32) -> VolumeEntry {
    entry_at(served, 1, epoch)
}

/// One report of host 1 for each count of `served`, each holding the serving owner entry at epoch 2.
fn reports(served: &[u64]) -> Vec<Step> {
    (served.iter())
        .map(|count| report(entry(Some(*count), 2)))
        .collect()
}

/// A count that stays flat fires at its window and not one report before. The first report is the series'
/// baseline, so the row fires on the sixth report after it that shows no rise, six report periods behind the
/// baseline where the host seals one report a period. It fires once: the reports behind the window raise
/// nothing more. The window's first six records, the baseline and five reports with no rise, raise nothing; an
/// arm that counted the baseline among the window's records would fire on the last of them, as the same history
/// does under a window of five.
#[test]
fn a_flat_count_fires_at_its_window_and_not_one_report_before() {
    let row = stalled();
    let steps = reports(&[7; WINDOW + 3]);
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(on, [times[WINDOW]], "the sixth report behind the baseline");
    let (on, _) = firing_times(&row, &steps[..WINDOW]);
    assert_eq!(on, Vec::<u64>::new(), "one report before the window");
    let mut five = row.clone();
    five["window"]["reports"] = 5.into();
    let (on, times) = firing_times(&five, &steps[..WINDOW]);
    assert_eq!(on, [times[5]], "a window of five fires one report earlier");
}

/// A rise inside the window ends the run: five reports with no rise, a rise, then five more raise nothing, since
/// the rising report is the baseline of the next run, and the sixth report behind it fires. A row that fired
/// stays latched while its run lasts: the reports that follow its firing raise nothing. A record that ends the
/// run clears the latch, a rise here, and six reports behind the next baseline fire a second time; a record
/// outside the filter, an unavailable reading under `quiet` and a report of another tenure end a run the same
/// way, as the cases below show, so a row can fire again with no rise between its firings.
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

/// A reading below the tenure's highest is no rise and lowers no baseline. Within one tenure the count never falls
/// inside a boot, so the lower reading is a report of an earlier boot of the host: a baseline at 7, the earlier
/// boot's report at 5 and five reports at 7 fire on the last of them, the sixth record behind the baseline. An
/// arm that took the lower reading for its baseline would read the next 7 as a rise and stay silent, and so would
/// an arm that ended the run on any change of the count. The fixture seals each report one step behind the last,
/// so the earlier boot's report is late by its writer's boot alone and not by its seal time; the arm reads the
/// count and the tenure, and no seal time. The tenure keeps its highest reading across its runs: behind a report
/// with no count, which ends the run, the earlier boot's 5 is the next run's baseline and the return to 7 is no
/// rise, so the sixth report at 7 fires. An arm that kept the highest for one run alone would take that return
/// for a rise and fire one report later. A report of another tenure ends the run and drops no tenure's highest:
/// behind one, the earlier boot's 5 is the first tenure's baseline again and the return to 7 is no rise, so the
/// sixth report at 7 fires, where an arm that dropped the highest with the run would take the return for a rise
/// and stay silent on these reports.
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
    let mut steps = vec![boot(2), report(entry(Some(7), 2))];
    steps.extend([report(entry(None, 2)), boot(1)]);
    steps.extend([report(entry(Some(5), 2)), boot(2)]);
    steps.extend(reports(&[7; WINDOW]));
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(times.len(), WINDOW + 3);
    assert_eq!(on, [times[WINDOW + 2]], "the highest outlasts the run");
    let mut steps = vec![boot(2), report(entry(Some(7), 2))];
    steps.extend([report(entry(Some(7), 4)), boot(1)]);
    steps.extend([report(entry(Some(5), 2)), boot(2)]);
    steps.extend(reports(&[7; WINDOW]));
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(times.len(), WINDOW + 3);
    assert_eq!(
        on,
        [times[WINDOW + 2]],
        "the highest outlasts another tenure's report"
    );
}

/// A change of tenure starts a new series: the first report of the new tenure is its baseline, whatever its count
/// reads beside the old tenure's, so five flat reports of one tenure and the first six of the next raise nothing,
/// and the sixth report behind the new baseline fires. A tenure that differs in its generation alone is another
/// tenure. Each tenure keeps a highest reading of its own: a new tenure whose count rises on every report, below
/// the old tenure's highest all the while, raises nothing, where an arm that kept one highest for the entry would
/// read each of those reports as one with no rise and fire on the sixth behind the new tenure's first. The control
/// is the reset-blind evaluator, which counts the new tenure's first reading against the old tenure's and fires on
/// it. A run holds one tenure: behind one report of another tenure, a report of the earlier tenure is a baseline
/// again, whatever that tenure read before. Under `breach` a report of another tenure ends the run though its
/// count is unavailable: five flat reports and one such report raise nothing, the sixth unavailable report of the
/// new tenure fires, and unavailable reports that alternate between two tenures fill no window.
#[test]
fn a_change_of_tenure_starts_a_new_series() {
    let row = stalled();
    let across = |next: (u64, u32), first: Option<u64>, count: usize| -> Vec<Step> {
        let mut steps = reports(&[7; WINDOW]);
        steps.extend((0..count).map(|_| report(entry_at(first, next.0, next.1))));
        steps
    };
    for first in [0, 7, 9] {
        let (on, times) = firing_times(&row, &across((1, 4), Some(first), WINDOW + 1));
        assert_eq!(on, [times[2 * WINDOW]], "a new tenure at {first}");
    }
    let (on, times) = firing_times(&row, &across((2, 2), Some(7), WINDOW + 1));
    assert_eq!(on, [times[2 * WINDOW]], "a new generation at one epoch");
    let mut rising = reports(&[7; WINDOW]);
    rising.extend((0..=WINDOW as u64).map(|count| report(entry(Some(count), 4))));
    let (on, _) = firing_times(&row, &rising);
    assert_eq!(
        on,
        Vec::<u64>::new(),
        "a new tenure that rises below the old tenure's highest"
    );
    let mut back = across((1, 4), Some(7), 1);
    back.extend(reports(&[7; WINDOW + 1]));
    let (on, times) = firing_times(&row, &back);
    assert_eq!(on, [times[2 * WINDOW + 1]], "back at the earlier tenure");
    let inputs = accepted("reset-blind", &across((1, 4), Some(0), WINDOW + 1));
    let blind = evaluate(&row, &inputs, Deltas::ResetBlind);
    assert_eq!(
        blind.iter().map(|f| f.at_us).collect::<Vec<_>>(),
        [at(&inputs[WINDOW])],
        "the reset-blind evaluator fires on the new tenure's first report"
    );
    let mut breach = row.clone();
    breach["missing"] = "breach".into();
    let (on, times) = firing_times(&breach, &across((1, 4), None, WINDOW));
    assert_eq!(
        on,
        [times[2 * WINDOW - 1]],
        "breach: six unavailable reports of the new tenure"
    );
    let (on, _) = firing_times(&breach, &across((1, 4), None, 1));
    assert_eq!(on, Vec::<u64>::new(), "breach: the old tenure's run ends");
    let turns: Vec<Step> = (0..2 * WINDOW)
        .map(|turn| report(entry(None, [2, 4][turn % 2])))
        .collect();
    let (on, _) = firing_times(&breach, &turns);
    assert_eq!(on, Vec::<u64>::new(), "breach: no tenure fills the window");
}

/// A count the report contract resets at the writer's boot forms its series within that boot: `flat` planted on
/// the count of recovery attempts, over an entry with no activated tenure, reads the first report of a new boot
/// as a baseline, so five flat reports of one boot and the first six of the next raise nothing and the sixth
/// behind the new baseline fires. The control is the reset-blind evaluator, which fires on the new boot's first
/// report. Under `breach` a report of the new boot that omits the entry names that boot and ends the old boot's
/// run: the report raises nothing, and the sixth such report fires.
#[test]
fn a_boot_counter_s_run_holds_one_writer_boot() {
    let mut catalog = planted();
    let planted_at = row_at(&catalog, PLANTED);
    catalog["rows"][planted_at]["signal"] = "entries.recovery.attempts".into();
    assert_eq!(validate(&catalog, &controls::names()), []);
    let row = catalog["rows"][planted_at].clone();
    let refused = VolumeEntry {
        tenure: None,
        serving: None,
        recovery: Recovery {
            attempts: Some(3),
            ..controls::fresh_refused().fault
        },
        ..controls::owner()
    };
    let boot = |boot| Step::Boot { host: 1, boot };
    let mut steps: Vec<Step> = (0..WINDOW).map(|_| report(refused)).collect();
    steps.push(boot(2));
    steps.extend((0..=WINDOW).map(|_| report(refused)));
    let (on, times) = firing_times(&row, &steps);
    assert_eq!(on, [times[2 * WINDOW]], "a new boot is a new series");
    let inputs = accepted("reset-blind", &steps);
    let blind = evaluate(&row, &inputs, Deltas::ResetBlind);
    assert_eq!(
        blind.iter().map(|f| f.at_us).collect::<Vec<_>>(),
        [at(&inputs[WINDOW])],
        "the reset-blind evaluator fires on the new boot's first report"
    );
    let mut breach = row.clone();
    breach["missing"] = "breach".into();
    let omitted = || Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: Vec::new(),
    };
    let mut steps: Vec<Step> = (0..WINDOW).map(|_| report(refused)).collect();
    steps.push(boot(2));
    steps.extend((0..WINDOW).map(|_| omitted()));
    let (on, times) = firing_times(&breach, &steps);
    assert_eq!(on, [times[2 * WINDOW - 1]], "breach: the new boot's sixth");
}

/// A record outside the row's `where` filter ends the run: five flat reports, one report whose entry reads
/// another phase or another role at the same count, then a baseline and five flat reports raise nothing, and the
/// report behind them fires. A run the filtered record only paused would fire on the first report behind it. The
/// record clears a fired row's latch as well: a row that fired fires a second time on the sixth report behind the
/// next baseline, with no rise between the two firings.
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
        let mut twice = reports(&[7; WINDOW + 1]);
        twice.push(report(outside));
        twice.extend(reports(&[7; WINDOW + 1]));
        let (on, times) = firing_times(&row, &twice);
        assert_eq!(
            on,
            [times[WINDOW], times[2 * WINDOW + 2]],
            "{:?}: a second firing with no rise",
            outside.phase
        );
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

/// When a `flat` run opens on a baseline reading, its firing carries a `Span` identifying the baseline and firing
/// records by host, boot and sequence. Both records share a host and boot. A rising record supplies the baseline
/// for the next `flat` run. When a run consists entirely of unavailable records under `breach`, the firing's
/// `span` is `None`.
#[test]
fn a_flat_firing_names_its_baseline_record_and_the_record_it_fired_on() {
    let row = stalled();
    let spans = |row: &Value, steps: &[Step]| -> Vec<Option<(u64, u64)>> {
        let inputs = accepted("owner-stalled", steps);
        (evaluate(row, &inputs, Deltas::ResetAware).iter())
            .map(|fired| {
                let span = fired.span.as_ref()?;
                let writer = |record: &super::Reference| (record.host.clone(), record.boot.clone());
                assert_eq!(writer(&span.baseline), writer(&span.firing));
                Some((span.baseline.sequence, span.firing.sequence))
            })
            .collect()
    };
    let window = WINDOW as u64;
    let flat = reports(&[7; WINDOW + 3]);
    assert_eq!(spans(&row, &flat), [Some((1, window + 1))]);
    let mut served = vec![7; 3];
    served.extend([8; WINDOW + 1]);
    assert_eq!(spans(&row, &reports(&served)), [Some((4, window + 4))]);
    let mut again = vec![7; WINDOW + 3];
    again.extend([9; WINDOW + 1]);
    let both = [Some((1, window + 1)), Some((window + 4, 2 * window + 4))];
    assert_eq!(spans(&row, &reports(&again)), both);
    let mut breach = row.clone();
    breach["missing"] = "breach".into();
    let nulls: Vec<Step> = (0..WINDOW).map(|_| report(entry(None, 2))).collect();
    assert_eq!(spans(&breach, &nulls), [None]);
}
