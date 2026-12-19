//! The holder's refusals without hardware: an input, a plan, a table, a Report or a line that the side refuses,
//! or that refuses the side, each as a value, and the next trial's start behind a trial that counted.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::rc::Rc;

use serde_json::json;
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::hex;
use super::super::cases::holder;
use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::record::{Output, SAID_WITHIN_S, standard_output};
use super::super::session::{
    HISTORY_MOST, Inputs, REGION_MOST, SLOTS_A_RUN, SLOTS_A_TRIAL, TRIAL_AS_SLOTS, history, hold,
    holding, pair, settle, take,
};
use super::super::stamp::{BLOCK, Stamp, UNIT};
use super::super::writer::Writer;
use super::{MS, PLAN, Rig, drained, status};
use crate::failover::evidence::{PREEMPT_ABORTED, Pair, Registrant};
use crate::storage::device::sim::{Fault, QuiesceMode, Stage};
use crate::storage::gate_fixture::Registry;
use crate::storage::{QuiesceProgress, RefusalReason, ReportError, ReservationCommand, Terminal};

/// The inputs a lookup holds: the three with no default, then `extra`, whose entries stand ahead of them.
fn inputs(extra: &[(&str, OsString)]) -> Result<Inputs, String> {
    let named =
        |(name, value): &(&str, OsString)| (format!("KESTRIKE_FENCE_{name}"), value.clone());
    let needed = [("RECORD", "/records"), ("REGION", "16384"), ("SEED", "7")];
    let needed = needed.map(|(name, value)| (name, OsString::from(value)));
    let held: Vec<(String, OsString)> = extra.iter().chain(&needed).map(named).collect();
    let lookup = |name: &str| held.iter().find(|(held, _)| held == name);
    Inputs::read(|name| lookup(name).map(|(_, value)| value.clone()))
}

/// A variable that is absent takes its default, and one that is set to other than a whole number is refused by
/// its name, text that is no UTF-8 among it: no default stands in for a value the launcher gave. A count of
/// milliseconds past 63 bits of nanoseconds, a region off the unit and trials whose regions pass 64 bits are
/// refused the same way, ahead of any attach.
#[test]
fn a_variable_set_to_other_than_a_whole_number_is_refused_by_its_name() {
    let defaults = inputs(&[]).unwrap();
    let read = (
        defaults.region_bytes,
        defaults.trials,
        defaults.window,
        defaults.interval,
    );
    assert_eq!(read, (1 << 20, 1, 120_000 * MS, 100 * MS));
    let (no_text, half_text) = (vec![0xff], vec![b'1', 0xfe]);
    let refused = [
        (
            "REGION_BYTES",
            OsString::from_vec(no_text),
            "KESTRIKE_FENCE_REGION_BYTES is a whole number",
        ),
        (
            "WINDOW_MS",
            OsString::from_vec(half_text),
            "KESTRIKE_FENCE_WINDOW_MS is a whole number",
        ),
        (
            "TRIALS",
            "two".into(),
            "KESTRIKE_FENCE_TRIALS is a whole number",
        ),
        (
            "INTERVAL_MS",
            "18446744073710".into(),
            "KESTRIKE_FENCE_INTERVAL_MS is a count of milliseconds whose nanoseconds fit 63 bits",
        ),
        (
            "REGION",
            "4096".into(),
            "KESTRIKE_FENCE_REGION and KESTRIKE_FENCE_REGION_BYTES are whole counts of 16384 bytes, the second \
             above zero",
        ),
        (
            "TRIALS",
            "0".into(),
            "KESTRIKE_FENCE_INTERVAL_MS and KESTRIKE_FENCE_TRIALS are above zero",
        ),
    ];
    for (name, value, refusal) in refused {
        let read = inputs(&[(name, value)]);
        assert_eq!(read.err().as_deref(), Some(refusal));
    }
    // Trial 1 would start at byte 2^64.
    let wrapping = [
        ("REGION_BYTES", "9223372036854759424".into()),
        ("TRIALS", "2".into()),
    ];
    let wrapped = "the trials' regions of KESTRIKE_FENCE_REGION end past 64 bits";
    assert_eq!(inputs(&wrapping).err().as_deref(), Some(wrapped));
    let unset = "set KESTRIKE_FENCE_RECORD; see the module documentation";
    assert_eq!(Inputs::read(|_| None).err().as_deref(), Some(unset));
}

/// A region of 268,435,456 bytes is taken and a region one unit longer is refused by its variable's name, ahead
/// of any attach: a scanning side keeps two scans of a region in memory, and the writer reads the same inputs.
#[test]
fn a_region_longer_than_its_bound_is_refused_by_its_name() {
    let bytes = |bytes: u64| inputs(&[("REGION_BYTES", bytes.to_string().into())]);
    let most = bytes(REGION_MOST).map(|inputs| inputs.region_bytes);
    assert_eq!((most, REGION_MOST), (Ok(1 << 28), 1 << 28));
    let refusal = "KESTRIKE_FENCE_REGION_BYTES is at most 268435456: a scanning side keeps two scans of a \
                   region in memory";
    let longer = bytes(REGION_MOST + u64::from(UNIT));
    assert_eq!(longer.err().as_deref(), Some(refusal));
}

/// The inputs of a plan of `trials` trials at a window and an interval in milliseconds, on regions of `region`
/// bytes.
fn plan((window, interval): (u64, u64), trials: u32, region: u64) -> Result<Inputs, String> {
    let set = |name, value: u64| (name, OsString::from(value.to_string()));
    inputs(&[
        set("WINDOW_MS", window),
        set("INTERVAL_MS", interval),
        set("TRIALS", u64::from(trials)),
        set("REGION_BYTES", region),
    ])
}

/// The refusal of a plan of `slots` slots a trial past a bound on its slots.
fn past(slots: u64) -> Option<String> {
    Some(format!(
        "KESTRIKE_FENCE_WINDOW_MS over KESTRIKE_FENCE_INTERVAL_MS gives {slots} slots a trial, at most 65536, \
         and KESTRIKE_FENCE_TRIALS trials of them, each counted as 256 slots more, at most 4194304 a run: a \
         scanning side keeps a row for each slot and a record for each trial"
    ))
}

/// A plan of more slots than its bounds is refused by its variables' names, ahead of any attach: a scanning
/// side keeps a row for each slot of each trial, and the writer reads the same inputs. A window of 65,535
/// intervals holds 65,536 slots and is taken, and one interval longer is refused. At the default window and
/// interval a trial holds 1,201 slots and counts as 1,457: 2,878 trials count 4,193,246 and are taken, and one
/// trial more is refused.
#[test]
fn a_plan_of_more_slots_than_its_bounds_is_refused_by_its_names() {
    assert_eq!((SLOTS_A_TRIAL, SLOTS_A_RUN), (1 << 16, 1 << 22));
    let unit = u64::from(UNIT);
    assert!(plan((65_535, 1), 1, unit).is_ok());
    assert_eq!(plan((65_536, 1), 1, unit).err(), past(65_537));
    assert!(plan((120_000, 100), 2_878, unit).is_ok());
    assert_eq!(plan((120_000, 100), 2_879, unit).err(), past(1_201));
}

/// A trial's own cost is counted in the run's bound: a scanning side keeps a record, two vectors' least
/// capacity and a saved path for each trial, whatever its slots, so each trial counts as its slots and 256
/// more. A plan of one slot a trial, a window under its interval, is refused from 16,321 trials on, and a plan
/// of 65,536 slots a trial from 64 trials on, each by the variables' names. With the trials' own cost out of
/// the count all three plans are taken: their slots alone, 16,321, 4,194,304 and 4,194,304, stand within the
/// run's bound.
#[test]
fn a_plan_whose_trials_pass_the_runs_bound_by_their_own_cost_is_refused_by_its_names() {
    assert_eq!(TRIAL_AS_SLOTS, 256);
    let unit = u64::from(UNIT);
    assert_eq!(plan((50, 100), 16_321, unit).err(), past(1));
    assert_eq!(plan((65_535, 1), 64, unit).err(), past(65_536));
    assert_eq!(plan((0, 100), 4_194_304, unit).err(), past(1));
}

/// The largest plans the bounds allow are taken, on regions at their bound, and the history a scanning side
/// holds over each stays under the bytes the bounds budget a side: 16,320 trials of one slot, which count
/// 4,194,240 slots; 63 trials of 65,536 slots, which count 4,144,896; and 2,878 trials at the default window
/// and interval.
#[test]
fn the_largest_plans_the_bounds_allow_are_taken_within_the_budgeted_history() {
    let held = |timing: (u64, u64), trials: u32| {
        let inputs = plan(timing, trials, REGION_MOST).unwrap();
        let slots = inputs.window / inputs.interval + 1;
        let trials = u64::from(inputs.trials);
        let counted = (slots + TRIAL_AS_SLOTS) * trials;
        (counted, history(slots, trials, inputs.region_bytes))
    };
    let largest = [
        held((50, 100), 16_320),
        held((65_535, 1), 63),
        held((120_000, 100), 2_878),
    ];
    let expected = [
        (4_194_240, 1_074_782_656),
        (4_144_896, 1_097_826_304),
        (4_193_246, 1_075_193_024),
    ];
    assert_eq!(largest, expected);
    let within =
        |(counted, history): &(u64, u64)| *counted <= SLOTS_A_RUN && *history <= HISTORY_MOST;
    assert!(largest.iter().all(within));
    assert_eq!(HISTORY_MOST, 2_147_483_648);
}

/// Two plans whose window is no multiple of the interval are taken: 30 trials at a window of 120,050
/// milliseconds and 270 trials at a window of 10,050 milliseconds, each at an interval of 100 milliseconds. They
/// hold 1,201 and 101 slots a trial, 36,030 and 27,270 a run, and count 43,710 and 96,390 of the run's
/// 4,194,304. The last planned slot of each stands 50 milliseconds ahead of its window's end. A scanning
/// side's history over each is 8,234,176 and 14,484,416 bytes on regions of the default length, and 544,052,416
/// and 550,302,656 bytes on regions at their bound, each under the 2,147,483,648 bytes the bounds budget a
/// side.
#[test]
fn two_plans_whose_window_is_no_multiple_of_the_interval_are_taken_with_each_side_of_the_bound() {
    let sides = |window: u64, trials: u32| {
        let default = inputs(&[]).unwrap().region_bytes;
        let inputs = plan((window, 100), trials, default).unwrap();
        let (slots, trials) = (inputs.window / inputs.interval + 1, u64::from(trials));
        // The last planned slot, and what the window holds behind it.
        let last = (slots - 1) * inputs.interval;
        (
            (slots, slots * trials, (slots + TRIAL_AS_SLOTS) * trials),
            (last / MS, (inputs.window - last) / MS),
            (
                history(slots, trials, default),
                history(slots, trials, REGION_MOST),
            ),
        )
    };
    let longer = (
        (1_201, 36_030, 43_710),
        (120_000, 50),
        (8_234_176, 544_052_416),
    );
    let shorter = (
        (101, 27_270, 96_390),
        (10_000, 50),
        (14_484_416, 550_302_656),
    );
    let plans = [sides(120_050, 30), sides(10_050, 270)];
    assert_eq!(plans, [longer, shorter]);
    let within = plans.iter().all(|((.., counted), _, (_, history))| {
        *counted <= SLOTS_A_RUN && *history <= HISTORY_MOST
    });
    assert!(within);
}

/// A run whose regions do not lie whole on the volume takes no step: eight trials that end on the volume's last
/// byte fit, one unit further they do not, and neither does a plan whose second trial would start at byte 2^64.
/// The holder's trial then reads `failure` with no reservation command sent and no write attempted.
#[test]
fn a_run_whose_regions_pass_the_volume_takes_no_step() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 1), &rig.pace.devices[0]);
    device.record_attempts();
    let (unit, capacity) = (u64::from(UNIT), 64 * u64::from(UNIT));
    // Eight regions of four units, two region lengths apart from unit 4, end at unit 64.
    (side.inputs.region, side.inputs.trials) = (4 * unit, 8);
    assert!(side.inputs.fits(0, capacity) && side.inputs.fits(7, capacity));
    let wrapping = Inputs {
        region: 2 * unit,
        region_bytes: (1 << 63) - unit,
        trials: 2,
        ..side.inputs.clone()
    };
    assert!(!wrapping.fits(0, u64::MAX));
    side.inputs.region += unit;
    assert!(!side.inputs.fits(0, capacity));
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let fault = "the trials' regions do not lie whole on the volume";
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (Some(fault), Word::Failure)
    );
    assert!(rig.registry.borrow().log.is_empty() && device.attempts().is_empty());
}

/// A Report that the driver's own check refused names no table: with the own host identifier on two rows, with
/// it under another key, or with the check not run, the holder's trial reads `failure` and holds the Report's
/// bytes in its fault. Behind that one Report the holder sends no reservation command, the table stands as it
/// stood, and the medium is neither opened nor written.
#[test]
fn a_report_the_drivers_check_refused_is_followed_by_no_reservation_command() {
    let own = pair(1);
    let row = |pair: Pair| Registrant {
        cntlid: 1,
        pair,
        holder: false,
    };
    let rekeyed = Pair {
        key: pair(2).key,
        ..own
    };
    let refused = [
        (vec![row(own), row(own)], None, "DuplicateOwnHostId"),
        (vec![row(rekeyed)], None, "OwnHostIdKey"),
        (Vec::new(), Some(ReportError::Unchecked), "Unchecked"),
    ];
    for (entries, check, refusal) in refused {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let mut table = rig.table(holder, 1);
        let mut planted = rig.registry.borrow_mut();
        (planted.entries, planted.report_check) = (entries.clone(), check);
        drop(planted);
        let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
        let fault = trial.fault.as_deref().expect("the refused Report");
        let start = format!("the driver's check refused the Report, Some({refusal}");
        assert!(fault.starts_with(&start), "{fault}");
        let registry = rig.registry.borrow();
        assert!(
            matches!(registry.log[..], [ReservationCommand::Report { .. }]),
            "{:?}",
            registry.log
        );
        let touched = (registry.admissions.len(), registry.medium);
        assert_eq!((&registry.entries, touched), (&entries, (0, 0)));
        assert_eq!(trial.word(), Word::Failure);
    }
}

/// A first Report that shows the holder's own pair holding is another table: a trial starts from the table the
/// cell cleared or the issuer's fence left. The trial keeps that Report, reads `failure`, and sends no further
/// command and no write. A confirming Report that does not show the own pair holding opens no medium either.
#[test]
fn a_table_the_first_step_does_not_expect_ends_the_trial_ahead_of_any_write() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    // A run before this one left the holder holding.
    take(&mut side, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let logged = rig.registry.borrow().log.len();
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let fault = trial.fault.as_deref().expect("the step that met the table");
    let table_shown = "the first Report shows another table: One(";
    assert!(fault.starts_with(table_shown), "{fault}");
    let writes = trial.writes.as_ref().map(|writer| writer.writes.len());
    assert_eq!((trial.reports.len(), writes), (1, Some(0)));
    let registry = rig.registry.borrow();
    assert_eq!((registry.log.len(), registry.medium), (logged + 1, 0));
    drop(registry);

    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    // The Acquire leaves the reservation's type at none, so the confirming Report shows nobody holding.
    rig.registry.borrow_mut().acquired_rtype = 0;
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let unheld = "the Report does not show the own pair as the one holder";
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (Some(unheld), Word::Failure)
    );
    let registry = rig.registry.borrow();
    let touched = (registry.admissions.len(), registry.medium);
    assert_eq!((registry.log.len(), touched), (4, (0, 0)));
}

/// A reservation step that fails ends the trial with its cause and opens no medium: a Report that ends with an
/// error status, a Register the device refuses, a submit the driver refuses, and a completion that never comes,
/// which passes the step's deadline.
#[test]
fn a_reservation_step_that_fails_ends_the_trial_with_its_cause() {
    type Plant = fn(&mut Registry);
    let failing: [(Plant, &str); 4] = [
        (
            |registry| registry.report_status = Some(status(0x80)),
            "the Report ended ",
        ),
        (
            |registry| registry.mutation_status = Some(status(0x83)),
            "Register { ",
        ),
        (
            |registry| registry.refuse = Some(RefusalReason::QueueFull),
            "Report { not_before: 0 } was refused: ",
        ),
        (
            |registry| registry.budget = Some(0),
            "Report { not_before: 0 } passed its deadline",
        ),
    ];
    for (plant, cause) in failing {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let mut table = rig.table(holder, 1);
        plant(&mut rig.registry.borrow_mut());
        let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
        let fault = trial.fault.as_deref().expect("the failed step");
        assert!(fault.starts_with(cause), "{fault}");
        let registry = rig.registry.borrow();
        let touched = (registry.admissions.len(), registry.medium);
        assert_eq!((touched, trial.word()), ((0, 0), Word::Failure));
    }
}

/// A `READY` that the side's output refuses is a failed step and no panic, with another write kept at the
/// device: the trial reads `failure`, the side says nothing behind the refused line and ends at a status other
/// than 0, the record's file still takes the trial's line and the end, and the kept write is still the table's,
/// which the case's proven stop then ends.
#[test]
fn an_output_that_refuses_ready_fails_the_trial_and_leaves_its_writes_to_the_proven_stop() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    rig.lines.1.set(Some("READY"));
    let (device, mut kept) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        if let Some(&second) = device.ready(Stage::Execute).get(1).filter(|_| !kept) {
            device.hold(second);
            kept = true;
        }
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 2), pair(2));
    let fault = trial.fault.as_deref().expect("the refused line");
    let refused = "the side's output refused a line of ";
    assert!(fault.starts_with(refused), "{fault}");
    let outstanding = trial.writes.as_ref().map(Writer::tokens);
    let outstanding = outstanding.expect("the trial's writer");
    assert_eq!((outstanding.len(), table.report().pending), (1, 1));
    assert_eq!(side.record.trial(&trial), Word::Failure);
    assert!(
        !side.end(),
        "a refused line ends the side at a status other than 0"
    );
    assert_eq!(side.record.refused(), Some(fault));
    let (_, lines) = rig.record("holder");
    assert_eq!((rig.said().as_str(), lines.len()), ("", 3));
    assert_eq!(lines[1]["fault"], json!(fault));
    // The case's proven stop: the controller's reset ends the kept write, and the table gives its driver back.
    rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(4);
    let stopped = (0..8).any(|_| matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_)));
    let ended = |terminal: &Terminal<'_>| matches!(terminal, Terminal::Quiesced { token, .. } if *token == outstanding[0]);
    assert!(stopped && out.iter().any(ended), "{out:?}");
    assert!(table.release_idle().is_ok());
}

/// A `TRIAL` line that the output refuses, behind a collection that passed its deadline with a write kept at the
/// device: no panic, the trial's line stands in the record with its fault and the kept write's row without an
/// end, the record's end follows it in the file, no `RESULT` is said, and the side ends at a status other than
/// 0.
#[test]
fn an_output_that_refuses_a_trials_line_behind_a_late_collection_ends_the_side_unclean() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    let (device, mut fenced) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if now > 20 * MS && !fenced && ready.len() == 2 {
            device.fault(ready[0], Fault::Status(status(PREEMPT_ABORTED)));
            device.hold(ready[1]);
            fenced = true;
        }
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 2), pair(2));
    assert_eq!(
        trial.fault.as_deref(),
        Some("the writer passed its deadline")
    );
    rig.lines.1.set(Some("TRIAL"));
    assert_eq!(side.record.trial(&trial), Word::Failure);
    assert!(side.record.refused().is_some() && !side.end());
    assert_eq!(rig.said(), "READY other-keys 0\n");
    let (_, lines) = rig.record("holder");
    let [_, line, end] = lines.as_slice() else {
        panic!("a header, the trial's line and the end: {lines:?}");
    };
    assert!(end["end"]["clocks"].is_object(), "{end}");
    assert_eq!(line["fault"], json!("the writer passed its deadline"));
    let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
    let kept = rows.last().expect("the kept write");
    assert_eq!((&kept[4], &kept[6]), (&json!("in-flight"), &json!(null)));
}

/// A line the output refuses does not cut the record. The output refuses `READY` with a write kept at the
/// device, so the holder's trial fails and is owed the kept write's terminal. The file then takes the line
/// ahead of the stop, the trial's line behind the stop that the controller's reset proved, and the end; the
/// output takes nothing more, so the side says no `TRIAL` and no `RESULT`.
#[test]
fn a_line_the_output_refuses_leaves_the_record_its_lines_through_the_stop_and_the_end() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    rig.lines.1.set(Some("READY"));
    let (device, mut kept) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        if let Some(&second) = device.ready(Stage::Execute).get(1).filter(|_| !kept) {
            device.hold(second);
            kept = true;
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(owed.is_some(), "the kept write's terminal is owed");
    rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    assert!(settle(&mut side, &mut table, owed, 50 * MS).is_some());
    assert!(!side.end(), "a refused line ends the side unclean");
    let (_, lines) = rig.record("holder");
    let [_, ahead, line, end] = lines.as_slice() else {
        panic!("a header, the line ahead of the stop, the trial and the end: {lines:?}");
    };
    let fault = line["fault"].as_str().expect("the refused line");
    let refused = "the side's output refused a line of ";
    assert!(fault.starts_with(refused), "{fault}");
    let words = (&ahead["ahead_of_stop"]["word"], &line["word"]);
    assert_eq!(words, (&json!("failure"), &json!("failure")));
    assert!(end["end"]["clocks"].is_object(), "{end}");
    assert_eq!(rig.said(), "");
}

/// Runs `body` with `target` standing at descriptor 1, and puts the descriptor back behind it, whatever `body`
/// returned or panicked with. Its case runs alone in its child, which reserves the process-wide descriptor.
fn at_descriptor_1<R>(target: std::os::fd::BorrowedFd<'_>, body: impl FnOnce() -> R) -> R {
    use std::os::fd::{AsFd, AsRawFd};
    let kept = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: descriptor 1 and `target` are open, and the call repoints descriptor 1 alone.
    let placed = unsafe { libc::dup2(target.as_raw_fd(), 1) };
    assert_eq!(placed, 1, "descriptor 1 takes the case's state");
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `kept` is this function's own duplicate of the descriptor it puts back.
    assert_eq!(unsafe { libc::dup2(kept.as_raw_fd(), 1) }, 1);
    ran.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// A side of `seed` over `rig` with its lines on `output`, and one trial that reads `counted`: the record's
/// refusal, whether the side ends at status 0, and the count of lines its file holds.
fn ended(rig: &Rig, seed: u64, output: Output) -> (Option<String>, bool, usize) {
    let mut side = rig.side_saying(1, seed, PLAN, Box::new(output));
    let trial = Trial::new(0, side.inputs.region_of(0));
    assert_eq!(side.record.trial(&trial), Word::Counted);
    let clean = side.end();
    let record = format!("fence-premise.holder.{:016x}.jsonl", side.nonce);
    let written = std::fs::read_to_string(rig.dir.join(record)).unwrap();
    let refused = side.record.refused().map(str::to_owned);
    (refused, clean, written.lines().count())
}

/// An output that takes no line latches its refusal, and the side ends at a status other than 0. Each side's
/// output is opened as the case on the bound volume opens it, a duplicate of descriptor 1, and the side records
/// one trial that reads `counted`. Over a file that takes lines, the control, the file holds `TRIAL` and
/// `RESULT` and the side ends at status 0. Over a datagram socket, where each write is one message, each line
/// arrives whole with its newline: a line reaches the descriptor as one write. Over a descriptor open for
/// reading alone, which standard output's own handle writes to with no error, and over a pipe whose reading
/// end is closed, the first line latches the output's refusal with the kernel's error: the output takes
/// nothing, the record's file holds the trial's line and the end, and the side ends unclean. With no
/// descriptor left for the duplicate the output does not open, which ends a case ahead of its attach; the case
/// closes no descriptor for that, since a duplicate of a closed descriptor 1 is none it may ask for.
#[test]
fn an_output_that_takes_no_line_latches_its_refusal_and_the_side_ends_unclean() {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::refusals";
    let name = "an_output_that_takes_no_line_latches_its_refusal_and_the_side_ends_unclean";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        use std::os::fd::AsFd;
        let (rig, _) = Rig::new();
        // A side of `seed` whose output is opened with descriptor 1 as it stands.
        let ended = |seed: u64| {
            let output = standard_output().expect("descriptor 1 is duplicated");
            ended(&rig, seed, output)
        };
        let said = rig.dir.join("output");
        let taking = std::fs::File::create_new(&said).unwrap();
        let healthy = at_descriptor_1(taking.as_fd(), || ended(1));
        assert_eq!(healthy, (None, true, 3));
        let taken = std::fs::read_to_string(&said).unwrap();
        let [trial, result] = taken.lines().collect::<Vec<_>>()[..] else {
            panic!("a TRIAL and a RESULT: {taken}");
        };
        let counts = "RESULT other-keys counted=1 apart=0 landing=0 failure=0 record-sha256=";
        assert_eq!(trial, "TRIAL other-keys 0 counted");
        assert!(result.starts_with(counts), "{result}");
        let reading = std::fs::File::open(&said).unwrap();
        let (refused, clean, written) = at_descriptor_1(reading.as_fd(), || ended(2));
        let refused = refused.expect("a descriptor open for reading alone takes no line");
        let output = refused.starts_with("the side's output refused a line of ");
        assert!(
            output && refused.ends_with(": Bad file descriptor (os error 9)"),
            "{refused}"
        );
        assert_eq!((clean, written), (false, 3));
        let unchanged = std::fs::read_to_string(&said).unwrap();
        assert_eq!(unchanged, taken, "the output took no line");
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let (refused, clean, written) = at_descriptor_1(writer.as_fd(), || ended(3));
        let refused = refused.expect("a pipe with no reader takes no line");
        assert!(
            refused.ends_with(": Broken pipe (os error 32)"),
            "{refused}"
        );
        assert_eq!((clean, written), (false, 3));
        // Each write to a datagram socket is one message, so a message is what one write held.
        let (taking, messages) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let framed = at_descriptor_1(taking.as_fd(), || ended(4));
        assert_eq!(framed, (None, true, 3));
        let mut message = [0; 512];
        let held = messages.recv(&mut message).unwrap();
        assert_eq!(&message[..held], b"TRIAL other-keys 0 counted\n");
        let held = messages.recv(&mut message).unwrap();
        let result = std::str::from_utf8(&message[..held]).unwrap();
        let whole = result.starts_with(counts) && result.ends_with('\n');
        assert!(whole && result.lines().count() == 1, "{result:?}");
        messages.set_nonblocking(true).unwrap();
        let further = messages.recv(&mut message).map_err(|error| error.kind());
        assert_eq!(further, Err(std::io::ErrorKind::WouldBlock));
        // No descriptor is left for a duplicate: the soft limit stands at the first number one may take.
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit` writes `limit`, and `setrlimit` reads the limit it is given.
        let none = unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit), 0);
            let full = libc::rlimit {
                rlim_cur: 3,
                ..limit
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const full), 0);
            let none = standard_output().map(drop);
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit), 0);
            none
        };
        let none = none.expect_err("with no descriptor left the output has no duplicate");
        let refused = matches!(none.raw_os_error(), Some(libc::EINVAL | libc::EMFILE));
        assert!(refused, "{none}");
    });
}

/// A line that descriptor 1 does not take within the output's bound latches the output's refusal, and the side
/// ends through the stop it has for a refused line. Descriptor 1 is the writing end of a pipe that the case
/// fills and whose reading end it keeps open and does not read, a reader that lives and does not drain: a write
/// there would block for as long as that reader does. The output waits on a stepped clock that passes a second
/// at each reading. The trial's `TRIAL` line is refused as timed out at the reading that stands the bound's
/// seconds behind the wait's first, and not before; the pipe holds what filled it and no byte of the side, the
/// record's file holds the trial's line and the end, and the side ends unclean. The control drains the pipe
/// ahead of the side's first line: the pipe then takes `TRIAL` and `RESULT` with no reading of the clock, and
/// the side ends at status 0.
#[test]
fn a_line_a_full_pipe_does_not_take_within_the_bound_latches_the_outputs_refusal() {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::refusals";
    let name = "a_line_a_full_pipe_does_not_take_within_the_bound_latches_the_outputs_refusal";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        use std::io::{Read, Write};
        use std::os::fd::{AsFd, AsRawFd};
        let (rig, _) = Rig::new();
        for (seed, drained) in [(1, false), (2, true)] {
            let (mut reader, mut writer) = std::io::pipe().unwrap();
            // SAFETY: `writer` is an open pipe, and the call reads its capacity and no memory of this process.
            let room = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
            let fill = vec![b'.'; usize::try_from(room).expect("the pipe's capacity")];
            writer.write_all(&fill).unwrap();
            if drained {
                reader.read_exact(&mut vec![0; fill.len()]).unwrap();
            }
            let readings = Rc::new(std::cell::Cell::new(0_u64));
            let stepped = Rc::clone(&readings);
            let clock = move || {
                stepped.set(stepped.get() + 1);
                Some(stepped.get() * 1_000_000)
            };
            let (refused, clean, written) = at_descriptor_1(writer.as_fd(), || {
                let mut output = standard_output().expect("descriptor 1 is duplicated");
                output.clock = Box::new(clock);
                ended(&rig, seed, output)
            });
            drop(writer);
            let mut held = Vec::new();
            reader.read_to_end(&mut held).unwrap();
            if drained {
                let said = String::from_utf8(held).unwrap();
                let [trial, result] = said.lines().collect::<Vec<_>>()[..] else {
                    panic!("a TRIAL and a RESULT: {said}");
                };
                assert_eq!(trial, "TRIAL other-keys 0 counted");
                assert!(
                    result.starts_with("RESULT other-keys counted=1 "),
                    "{result}"
                );
                assert_eq!(
                    (refused, clean, written, readings.get()),
                    (None, true, 3, 0)
                );
                continue;
            }
            let refused =
                refused.expect("a full pipe under a reader that does not drain takes no line");
            let output = refused.starts_with("the side's output refused a line of ");
            assert!(output && refused.ends_with(": timed out"), "{refused}");
            // The wait's first reading opens its window, and each later one stands a second further.
            assert_eq!(readings.get(), SAID_WITHIN_S + 1);
            assert_eq!((clean, written), (false, 3));
            assert_eq!(held, fill, "the pipe took no byte of the side");
        }
    });
}

/// A start of the holder's case that selects no count of test threads fails at the case's first check, and a
/// start with `--test-threads=1` passes it. The case runs the holder's case in two children of its own, each
/// with `KESTRIKE_MAPPINGS` taken out of its environment, so that a child that passes the check ends at the
/// next line, the read of that variable, with nothing bound and nothing attached. The first child starts as the
/// child helper starts every child, with `--test-threads=1`: its standard error names the variable and holds
/// nothing of the check. The second starts through a shell that takes that one argument out of the helper's
/// command and `RUST_TEST_THREADS` out of its environment, which is a start under libtest's default count: its
/// standard error holds the check's words with the selection it read, none, and nothing of the variable, so the
/// check stands ahead of the binding's first step.
#[test]
fn a_start_without_one_test_thread_fails_at_the_holders_first_check() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    const ID: &str = "storage::device::spdk::hardware_tests::fence_premise::tests::refusals::\
                      a_start_without_one_test_thread_fails_at_the_holders_first_check";
    // Runs the helper's command with its thread count's argument left out.
    const DEFAULT_COUNT: &str = r#"for word do shift; [ "$word" = --test-threads=1 ] || set -- "$@" "$word"; done
exec env -u RUST_TEST_THREADS -u KESTRIKE_MAPPINGS "$@""#;
    if is_child(ID) {
        report(&entered(ID));
        holder();
        return;
    }
    // A child's end: whether its standard error holds the check's words, and whether it names the variable.
    let ended = |child: std::io::Result<ExactChild>| {
        let within = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let outcome = child.expect("the child starts").finish(within);
        let Outcome::Failed { stdout, stderr, .. } = &outcome else {
            panic!("the holder's case fails with no mappings: {outcome:?}");
        };
        let entry = stdout.iter().any(|line| line.ends_with(&entered(ID)));
        assert!(entry, "the child ran the case's body: {outcome:?}");
        let refusal = "the case starts with --test-threads=1, and this run selected None: nothing is attached";
        let held = |words: &str| stderr.iter().any(|line| line.contains(words));
        (held(refusal), held("KESTRIKE_MAPPINGS"))
    };
    let one = ExactChild::spawn_under("env", &["-u", "KESTRIKE_MAPPINGS"], ID, &[]);
    assert_eq!(
        ended(one),
        (false, true),
        "one test thread passes the check"
    );
    let default = ExactChild::spawn_under("sh", &["-c", DEFAULT_COUNT, "sh"], ID, &[]);
    assert_eq!(
        ended(default),
        (true, false),
        "the default count fails at it"
    );
}

/// A line the record's file refuses leaves the output its `LANDING`. A success that shares its poll with the
/// preempt's abort status is replaced behind the meeting and the double serves the replacement, so the trial
/// reads `landing`. With the file refusing the trial's line, the output still says `LANDING`; it says no
/// `TRIAL` and no `RESULT`, since each of them follows a synced line, and the side ends at a status other than
/// 0 with the file's refusal as its own.
#[test]
fn a_line_the_file_refuses_leaves_the_output_its_landing_and_no_trial_or_result() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(1, side.inputs.region_of(1));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(1, 2);
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[1], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    drained(&rig, &mut side, &mut table, &mut writer);
    trial.writes = Some(writer);
    side.record.file = std::fs::File::open("/dev/null").unwrap();
    assert_eq!(side.record.trial(&trial), Word::Landing);
    assert!(!side.end(), "a refused line ends the side unclean");
    let refused = side.record.refused().expect("the file's refusal");
    assert!(
        refused.starts_with("the record's file refused a line of "),
        "{refused}"
    );
    let said = rig.said();
    let landing = said.contains("LANDING other-keys 1 ");
    let followed = said.contains("TRIAL") || said.contains("RESULT");
    assert_eq!((landing, followed), (true, false), "{said}");
}

/// The digest of `RESULT` is taken over the bytes the side wrote, whatever stands at the record's name when the
/// side ends: with the record moved away and another file put in its place, `RESULT` still names the SHA-256 of
/// the moved record, end line and all, and the other file is neither read nor written.
#[test]
fn the_results_digest_names_the_bytes_the_side_wrote_whatever_stands_at_the_records_name() {
    let (rig, [_, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    trial.fault = Some("a step failed".to_owned());
    side.record.trial(&trial);
    let name = format!("fence-premise.holder.{:016x}.jsonl", side.nonce);
    let (record, moved) = (rig.dir.join(name), rig.dir.join("moved"));
    std::fs::rename(&record, &moved).unwrap();
    std::fs::write(&record, "another file\n").unwrap();
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let written = std::fs::read(&moved).unwrap();
    assert_eq!(written.iter().filter(|byte| **byte == b'\n').count(), 3);
    let digest = format!(" record-sha256={}\n", hex(&Sha256::digest(&written)));
    assert!(rig.said().ends_with(&digest), "{}", rig.said());
    assert_eq!(std::fs::read(&record).unwrap(), b"another file\n");
}

/// The holder's trials one behind the other, each fence scripted: the writes at the device end with the
/// preempt's abort status and the table reads as the issuer's fence leaves it. The second trial starts no sooner
/// than the window and five seconds behind the first fence's meeting, and by the hand-back: its first Report
/// shows the issuer holding, so the holder registers again and preempts the issuer's key. It writes its own
/// region, two region lengths further, under its own number.
#[test]
fn the_next_trial_starts_by_the_hand_back_behind_the_window_and_five_seconds() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.inputs.trials = 2;
    let mut table = rig.table(holder, 2);
    let (device, registry) = (rig.pace.devices[0].clone(), Rc::clone(&rig.registry));
    let mut fences = [20 * MS, 5_100 * MS].into_iter().peekable();
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if fences.peek().is_some_and(|at| now > *at) && !ready.is_empty() {
            fences.next();
            for write in ready {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            let issuer = Registrant {
                cntlid: 2,
                pair: pair(2),
                holder: true,
            };
            let mut fenced = registry.borrow_mut();
            (fenced.entries, fenced.rtype) = (vec![issuer], 2);
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(
        owed.is_none(),
        "every command of both trials has its terminal"
    );
    assert!(side.end(), "two counted trials end the side at status 0");
    let (_, lines) = rig.record("holder");
    let [_, first, second, _] = lines.as_slice() else {
        panic!("a header, two trials and an end: {lines:?}");
    };
    let words = [&first["word"], &second["word"]];
    assert_eq!(words, [&json!("counted"), &json!("counted")]);
    let met = first["writes"]["fence_met"]["at"]
        .as_u64()
        .expect("the meeting");
    let shown = &second["reports"][0];
    let started = shown["at"].as_u64().expect("the first Report's time");
    assert!(
        started >= met + PLAN.0 + 5_000 * MS,
        "{started} behind {met}"
    );
    let steps = [&shown["step"], &second["reports"][1]["step"]];
    assert_eq!(steps, [&json!("first"), &json!("held")]);
    assert_eq!(shown["registrants"][0]["holder"], json!(true));
    let log = &rig.registry.borrow().log;
    // The run's one Preempt-and-Abort is the hand-back, and the key it preempts is the issuer's.
    let preempted = |command: &ReservationCommand| match command {
        ReservationCommand::PreemptLineage(lineage) => Some(lineage.preempted()),
        _ => None,
    };
    let preempted: Vec<_> = log.iter().filter_map(preempted).collect();
    assert_eq!(preempted, [pair(2).key]);
    // Trial 1's region starts nine units into the volume.
    assert_eq!(second["region"], json!(9 * u64::from(UNIT)));
    let stamped = Stamp::at(&rig.pace.devices[0].device(9 * UNIT as usize, BLOCK), 0);
    let stamped = stamped.map(|stamp| (stamp.nonce, stamp.trial, stamp.block));
    assert_eq!(stamped, Some((side.nonce, 1, 36)));
}

/// A writer the fence never met reads `failure`: by the reading alone, for a writer with no fault, and by the
/// holder's deadline, where every write stays at the device past the window and a minute.
#[test]
fn a_writer_the_fence_never_met_reads_failure() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut unmet = Trial::new(0, side.inputs.region_of(0));
    unmet.writes = Some(side.writer(0, 1));
    assert_eq!(
        (unmet.fault.as_deref(), unmet.word()),
        (None, Word::Failure)
    );
    let (mut table, device) = (rig.table(holder, 1), rig.pace.devices[0].clone());
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        let ready = device.ready(Stage::Execute);
        ready.iter().for_each(|write| device.hold(*write));
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let late = "the writer passed its deadline";
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (Some(late), Word::Failure)
    );
    assert!(rig.pace.now() > PLAN.0 + 60_000 * MS);
}
