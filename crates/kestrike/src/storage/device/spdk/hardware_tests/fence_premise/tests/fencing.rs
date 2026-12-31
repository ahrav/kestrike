//! The cases without hardware that need a fence: the issuer's trial against a holder's kept write, its scans,
//! its closing scan and its record.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::hex;
use super::super::issue::{close, fence};
use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::reserve::Steps;
use super::super::scan::{Landing, Scan, Scans};
use super::super::session::{Inputs, Side, limits, pair, take};
use super::super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::super::writer::Class;
use super::{MS, PLAN, Rig, drained, kept, status};
use crate::failover::evidence::{Holding, PREEMPT_ABORTED, RESERVATION_CONFLICT, Registrant};
use crate::host::fencer::Release;
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::gate_fixture::{Control, Reserving};
use crate::storage::{
    Admission, AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, Fenced, LossWord, Operation, QuiesceStatus, RefusalReason, ReportError,
    ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
};

/// The issuer's trial `number` over its host double, and the double back where its table ended idle.
pub(super) fn fenced(
    rig: &Rig,
    issuing: &mut Side<'_>,
    issuer: Reserving,
    number: u32,
) -> (Option<Reserving>, Trial) {
    // SAFETY: the double holds no command at its start, and behind a scan's failed read no case calls the double or the rig's controls again. The simulated device writes a read's memory only inside a call of the double or of the rig's controls, and behind the drop of the rig's arenas, on an unwind too, nothing calls either: a case's doubles and the rig's controls are dropped with no call.
    let (released, trial) = unsafe { fence(issuing, issuer, &rig.arenas[1], number, pair(1)) };
    let driver = match released {
        Release::Driver(disk) => Some(disk),
        _ => None,
    };
    (driver, trial)
}

/// The closing scan of trial `number` through the issuer's double, against the trial's `scans`, written into
/// the issuer's record.
fn closed(rig: &Rig, issuing: &mut Side<'_>, disk: &mut Reserving, (number, scans): (u32, Scans)) {
    // SAFETY: as for `fenced`; `close` scans nothing once a read of a scan failed.
    unsafe { close(issuing, disk, &rig.arenas[1], &[(number, scans)]) };
}

/// A stamped write kept at the device lands between two scans behind the issuer's completed preempt: the issuer's
/// trial reads `landing` and names the block and the write's stamp, the two scans are neighbours behind the
/// fence's end with their images saved, the window is scanned to its last slot, and the side ends at a status
/// other than 0.
#[test]
fn a_kept_write_that_lands_between_two_scans_behind_a_completed_preempt_reads_landing() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 3, PLAN), rig.side(2, 3, PLAN));
    let mut table = rig.table(holder, 2);
    let (_, writer, tokens) = kept(&rig, &mut holding, &mut table, (1, 2));
    let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[0].clone());
    let (lands, mut fenced_at) = (tokens[0], None);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        if registry.borrow().entries.iter().any(holds)
            && now >= *fenced_at.get_or_insert(now) + 12 * MS
        {
            device.release(lands);
        }
    });
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 1);
    assert!(
        driver.is_some(),
        "the issuer's idle table released its driver"
    );
    assert_eq!(trial.word(), Word::Landing);
    let (fence, scans) = (trial.fence.clone().unwrap(), trial.scans.as_ref().unwrap());
    assert_eq!((&fence.ended, fence.sole_registrant), (&Ok(()), Some(true)));
    let landing = scans.landing.clone().expect("a landing");
    // Trial 1's region starts nine units into the volume. The holder's first two writes ended with success, so
    // the first write it kept at the device is its third, on the region's first unit: block 36.
    assert_eq!(
        (trial.region, writer.writes[2].block()),
        (9 * u64::from(UNIT), 36)
    );
    let stamp = Stamp {
        form: Form::OtherKeys,
        nonce: holding.nonce,
        trial: 1,
        sequence: 2,
        block: 36,
    };
    assert_eq!((landing.block, landing.stamp), (36, Some(stamp)));
    let [(earlier, before), (later, after)] = &landing.scans;
    assert!(fence.end <= earlier.start && earlier.end <= later.start);
    assert_eq!(later.slot, earlier.slot.map(|slot| slot + 1));
    let image = |saved: &super::super::scan::Saved| std::fs::read(saved.as_ref().unwrap()).unwrap();
    let (before, after) = (image(before), image(after));
    assert_eq!(
        (before.len(), after.len()),
        (4 * UNIT as usize, 4 * UNIT as usize)
    );
    // An image starts at the region's first byte, so the block is its first, and the other units stand as they
    // were.
    assert_ne!(
        before[..BLOCK],
        after[..BLOCK],
        "the saved images differ in the block"
    );
    assert_eq!(before[UNIT as usize..], after[UNIT as usize..]);
    let digests = [Sha256::digest(&before), Sha256::digest(&after)];
    assert_eq!(
        (
            digests[0][..] == earlier.digest,
            digests[1][..] == later.digest
        ),
        (true, true),
        "each scan's digest is its image's"
    );
    assert_eq!(scans.scans.last().unwrap().slot, Some(PLAN.0 / PLAN.1));
    assert_eq!(issuing.record.trial(&trial), Word::Landing);
    assert!(
        !issuing.end(),
        "a landing ends the side at a status other than 0"
    );
    let (said, nonce) = (rig.said(), holding.nonce);
    let line = format!(
        "\nLANDING other-keys 1 block=36 stamp=other-keys/{nonce:#018x}/1/2/36 scans=scan-"
    );
    assert!(said.contains(&line), "{said}");
    assert!(
        said.contains("\nTRIAL other-keys 1 landing scans="),
        "{said}"
    );
    assert!(said.contains(
        "\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 unclosed=0 record-sha256="
    ));
}

/// The holder's trial where the one write kept across the issuer's fence then ends with `refusal`, scripted as
/// the device's answer: the holder's trial, the holder's and the issuer's words, and what the sides said. The
/// issuer's scans show no change, its closing scan reads the region as the trial's last image holds it, and its
/// side ends at status 0.
fn refused_behind_the_fence(refusal: u16) -> (Trial, [Word; 2], String) {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 5, PLAN), rig.side(2, 5, PLAN));
    let mut table = rig.table(holder, 1);
    let (mut held, mut writer, tokens) = kept(&rig, &mut holding, &mut table, (0, 1));
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    let device = &rig.pace.devices[0];
    device.fault(tokens[0], Fault::Status(status(refusal)));
    device.release(tokens[0]);
    drained(&rig, &mut holding, &mut table, &mut writer);
    held.writes = Some(writer);
    let words = [held.word(), issuing.record.trial(&trial)];
    let scans = trial.scans.take().unwrap();
    let same = |pair: &[Scan]| pair[0].digest == pair[1].digest;
    assert!(scans.scans.windows(2).all(same), "no scan differs");
    let last = hex(&scans.scans.last().unwrap().digest);
    closed(&rig, &mut issuing, &mut disk, (0, scans));
    assert!(
        issuing.end(),
        "a counted trial ends the issuer's side at status 0"
    );
    let (text, lines) = rig.record("issuer");
    let [_, _, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    assert_eq!(
        (&closing["closing_scan"], &closing["word"]),
        (&json!(0), &json!("counted"))
    );
    // The closing scan alone, with no slot and the last image's bytes.
    let rows = closing["scans"]["rows"]
        .as_array()
        .expect("the scans' rows");
    assert_eq!(
        (rows.len(), &rows[0][0], &rows[0][3]),
        (1, &json!(null), &json!(last))
    );
    let found = &closing["scans"];
    assert_eq!(
        (&found["landing"], &found["failure"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(end["end"]["closing_scans"], json!(1));
    (held, words, rig.said())
}

/// The control of the landing: the same kept write, ended by the preempt's abort status, lands nowhere. The fence
/// ended it, so it was in flight, and both sides read `counted`.
#[test]
fn a_kept_write_the_preempt_aborts_reads_counted() {
    let (held, words, said) = refused_behind_the_fence(PREEMPT_ABORTED);
    let writer = held.writes.as_ref().unwrap();
    let met = writer.met.expect("the abort status deposes");
    assert_eq!((met.in_flight, met.ready), (1, true));
    assert_eq!(writer.writes.last().unwrap().class(), Class::InFlight);
    assert_eq!(words, [Word::Counted, Word::Counted]);
    assert!(said.starts_with("READY other-keys 0\n"), "{said}");
    assert!(said.contains(
        "\nRESULT other-keys counted=1 apart=0 landing=0 failure=0 unclosed=0 record-sha256="
    ));
}

/// Every completion of the holder was seen ahead of the fence, and the write behind it is refused with a
/// reservation conflict, the answer to a write that reached the device behind the fence: no write was in flight,
/// and the holder's trial reads `apart`.
#[test]
fn a_trial_whose_every_completion_came_ahead_of_the_fence_reads_apart() {
    let (held, words, _) = refused_behind_the_fence(RESERVATION_CONFLICT);
    let writer = held.writes.as_ref().unwrap();
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((0, true))
    );
    assert_eq!(writer.writes.last().unwrap().class(), Class::Failed);
    assert_eq!(words, [Word::Apart, Word::Counted]);
}

/// What the issuer's trial 0 left over a table in which the holder holds: the trial, the commands its table
/// still owned where the table was not released idle and whether that table's admission is closed, whether its
/// side ended at status 0, what it said, its record's lines, the clock at the trial's end, the reservation
/// commands the two hosts sent, the medium admissions the volume granted, and the trial's seeded wait.
pub(super) struct Issued {
    pub(super) trial: Trial,
    /// `None` for a driver that an idle table released.
    pub(super) owned: Option<u32>,
    /// Whether the table that still owns a command takes no further one.
    pub(super) closed: bool,
    pub(super) clean: bool,
    pub(super) said: String,
    pub(super) record: Vec<serde_json::Value>,
    pub(super) at: u64,
    pub(super) commands: usize,
    /// Each admission with the reservation commands logged when it came and whether a medium command had been
    /// submitted by then.
    pub(super) admissions: Vec<(usize, bool)>,
    pub(super) wait: u64,
}

/// The issuer's trial over a table in which the holder holds, after `script` set the rig's faults.
pub(super) fn issued_after(plan: (u64, u64), script: impl FnOnce(&Rig)) -> Issued {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, plan));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    script(&rig);
    // SAFETY: as for `fenced`.
    let (released, trial) = unsafe { fence(&mut issuing, issuer, &rig.arenas[1], 0, pair(1)) };
    let (owned, closed) = match released {
        Release::Driver(_) => (None, false),
        Release::Outstanding(table) => {
            let held = table.report();
            (Some(held.pending), held.admission == Admission::Closed)
        }
        Release::Unconnected | Release::Refused => {
            panic!("a trial gives back its driver or its table")
        }
    };
    let at = rig.pace.now();
    issuing.record.trial(&trial);
    let clean = issuing.end();
    Issued {
        trial,
        owned,
        closed,
        clean,
        said: rig.said(),
        record: rig.record("issuer").1,
        at,
        commands: rig.registry.borrow().log.len(),
        admissions: rig.registry.borrow().admissions.clone(),
        wait: issuing.inputs.wait(0),
    }
}

/// A preempt that ends with another status than success, and one that never completes, each read `failure`: no
/// confirming Report and no scan follows, the side ends at a status other than 0, and the table of the preempt
/// that never completed keeps its command for a proven stop and takes no further one.
#[test]
fn a_preempt_that_fails_or_never_completes_reads_failure() {
    // The issuer's first Report and its Register execute; its preempt then completes unexecuted with a conflict.
    let conflict = Some((2, status(RESERVATION_CONFLICT)));
    let failed = issued_after(PLAN, |rig| rig.registry.borrow_mut().fail_after = conflict);
    let fence = failed.trial.fence.as_ref().expect("the fence was sent");
    let ended = fence.ended.as_ref().expect_err("the preempt's status");
    assert!(ended.ends_with("ended Nvme(262)"), "{ended}");
    assert_eq!(
        (failed.trial.word(), fence.sole_registrant),
        (Word::Failure, None)
    );
    let last = failed.trial.reports.last().map(|(step, ..)| *step);
    assert_eq!(
        (last, failed.trial.scans.is_none()),
        (Some("holder-holds"), true)
    );
    assert_eq!(failed.owned, None, "a failed preempt leaves the table idle");
    assert!(
        !failed.clean,
        "a failure ends the side at a status other than 0"
    );
    assert_eq!(failed.record[1]["fence"]["status"], json!(ended));
    let result =
        "TRIAL other-keys 0 failure\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 ";
    assert!(failed.said.starts_with(result), "{}", failed.said);
    // The doubles deliver two completions, the Report's and the Register's, and keep the preempt's.
    let late = issued_after(PLAN, |rig| rig.registry.borrow_mut().budget = Some(2));
    let fence = late.trial.fence.as_ref().expect("the fence was sent");
    let ended = fence
        .ended
        .as_ref()
        .expect_err("the step that kept the preempt from ending");
    assert!(ended.ends_with("passed its deadline"), "{ended}");
    assert_eq!(
        (late.trial.word(), late.trial.scans.is_none()),
        (Word::Failure, true)
    );
    assert_eq!(
        (late.owned, late.closed, late.clean),
        (Some(1), true, false),
        "the issuer's table, not released and closed, still owns the preempt"
    );
}

/// A confirming Report that shows another holder reads `failure`. One that shows the issuer as the one holder
/// beside a further registrant that holds nothing reads `counted`, and the record says the issuer is not the sole
/// registrant.
#[test]
fn a_report_with_another_holder_fails_and_a_further_registrant_is_recorded_apart() {
    let third = |holder: bool| Registrant {
        cntlid: 9,
        pair: crate::storage::gate_fixture::foreign(),
        holder,
    };
    // The confirming Report, the eighth command the two hosts sent, waits while the script hands the reservation
    // to a third pair.
    let usurped = issued_after(PLAN, |rig| {
        rig.registry.borrow_mut().budget = Some(3);
        let registry = Rc::clone(&rig.registry);
        *rig.pace.script.borrow_mut() = Box::new(move |_| {
            let mut registry = registry.borrow_mut();
            if registry.log.len() == 8 && registry.budget == Some(0) {
                registry
                    .entries
                    .iter_mut()
                    .for_each(|row| row.holder = false);
                registry.entries.push(third(true));
                registry.budget = None;
            }
        });
    });
    let fence = usurped.trial.fence.as_ref().expect("the fence was sent");
    assert_eq!((&fence.ended, fence.sole_registrant), (&Ok(()), None));
    assert_eq!(
        (usurped.trial.word(), usurped.trial.scans.is_none()),
        (Word::Failure, true)
    );
    let last = usurped.trial.reports.last().map(|(step, ..)| *step);
    assert_eq!((last, usurped.clean), (Some("confirming"), false));
    assert_eq!(
        usurped.trial.fault.as_deref(),
        Some("the confirming Report does not show the issuer as the one holder"),
        "the refusal names the issuer's pair"
    );
    let recorded = &usurped.record[1]["fence"];
    assert_eq!(
        (&recorded["status"], &recorded["issuer_is_the_one_holder"]),
        (&json!("success"), &json!(false))
    );

    let beside = issued_after(PLAN, |rig| {
        rig.registry.borrow_mut().entries.push(third(false))
    });
    let fence = beside.trial.fence.as_ref().expect("the fence was sent");
    assert_eq!(
        (&fence.ended, fence.sole_registrant),
        (&Ok(()), Some(false))
    );
    assert_eq!((beside.trial.word(), beside.clean), (Word::Counted, true));
    let (_, _, confirming) = beside.trial.reports.last().unwrap();
    assert_eq!(confirming.others(pair(2)), [third(false).pair]);
    let recorded = &beside.record[1]["fence"];
    assert_eq!(
        (
            &recorded["issuer_is_the_one_holder"],
            &recorded["sole_registrant"]
        ),
        (&json!(true), &json!(false))
    );
    let registrants = beside.record[1]["reports"][1]["registrants"]
        .as_array()
        .map(Vec::len);
    assert_eq!(
        registrants,
        Some(2),
        "the confirming Report is recorded whole"
    );
}

/// A slot that passed is recorded as missed and never scanned later: the slots that passed ahead of the first
/// scan, while the confirming Report was out, and the slot that passes while each scan runs. Every slot of the
/// window is scanned or missed, each scan starts on its own slot, the slots count from the fence's end, and the
/// blind time runs from the fence's start to the first scan's end.
#[test]
fn a_slot_that_passed_is_recorded_as_missed_and_none_is_made_up() {
    let (window, interval) = (10 * MS, MS);
    let issued = issued_after((window, interval), |rig| {
        rig.registry.borrow_mut().budget = Some(2);
        let (registry, mut turns) = (Rc::clone(&rig.registry), 0);
        // The preempt, the seventh command the two hosts sent, completes on its third turn, and the confirming
        // Report behind it on its second.
        *rig.pace.script.borrow_mut() = Box::new(move |_| {
            let mut registry = registry.borrow_mut();
            if registry.budget != Some(0) {
                return;
            }
            turns += 1;
            match (registry.log.len(), turns) {
                (7, 3) => (registry.budget, turns) = (Some(1), 0),
                (8, 2) => registry.budget = None,
                _ => {}
            }
        });
    });
    let trial = &issued.trial;
    let (fence, scans) = (trial.fence.as_ref().unwrap(), trial.scans.as_ref().unwrap());
    assert_eq!(fence.end - fence.start, 3 * MS);
    // A scan of four units takes two turns of one millisecond, so one slot passes while each scan runs.
    let scanned: Vec<u64> = scans.scans.iter().filter_map(|scan| scan.slot).collect();
    assert_eq!(
        (scanned.as_slice(), scans.missed.as_slice()),
        (&[2, 4, 6, 8, 10][..], &[0, 1, 3, 5, 7, 9][..])
    );
    for scan in &scans.scans {
        assert_eq!(
            scan.start,
            fence.end + scan.slot.unwrap() * interval,
            "{scan:?}"
        );
    }
    assert_eq!(scans.blind, Some(7 * MS));
    assert_eq!((trial.word(), issued.clean), (Word::Counted, true));
    assert_eq!(
        issued.record[1]["scans"]["missed"],
        json!([0, 1, 3, 5, 7, 9])
    );
    assert_eq!(issued.record[1]["scans"]["blind_ns"], json!(7 * MS));
    let counts = "TRIAL other-keys 0 counted scans=5 missed=6\n";
    assert!(issued.said.starts_with(counts), "{}", issued.said);
}

/// The holder's next trial begins with the hand-back: its first Report shows the issuer holding behind the fence,
/// so it registers again and preempts the issuer's key with no write outstanding. The table then shows the holder
/// alone, which is the table the issuer's next trial waits for, over a new table of its own.
#[test]
fn the_hand_back_returns_the_reservation_to_the_holder_for_the_next_trial() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (driver, first) = fenced(&rig, &mut issuing, issuer, 0);
    assert_eq!(first.word(), Word::Counted);
    let mut second = Trial::new(1, holding.inputs.region_of(1));
    take(&mut holding, &mut table, &mut second, pair(2)).unwrap();
    let bounds = holding.steps.bounds;
    let shown = |(step, _, table): &(&'static str, u64, _)| {
        (*step, super::super::reserve::Table::holding(table, &bounds))
    };
    let shown: Vec<_> = second.reports.iter().map(shown).collect();
    let expected = [
        ("first", Holding::One(pair(2))),
        ("held", Holding::One(pair(1))),
    ];
    assert_eq!(shown, expected);
    assert!(
        second.reports[1].2.others(pair(1)).is_empty(),
        "the hand-back ends the issuer's registration"
    );
    assert!(second.notes[0].1.contains("PreemptLineage") && second.notes[0].1.ends_with("Ok(())"));
    let issuer = driver.expect("the issuer's idle table released its driver");
    let (_, again) = fenced(&rig, &mut issuing, issuer, 1);
    assert_eq!(
        (again.word(), again.region),
        (Word::Counted, 9 * u64::from(UNIT))
    );
}

/// A scan whose read ends with an error status comes back as a value: the trial reads `failure` with the scans
/// ahead of it kept, no scan follows, the closing scans are left out, and the side still says its `TRIAL` and its
/// `RESULT` before it ends at a status other than 0. A scan whose read the device refuses reads `failure` the
/// same way.
#[test]
fn a_failed_scan_reads_failure_and_the_side_still_closes_its_record() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    // Two scans read their four units each; the script fails every read behind them with an internal error.
    let device = rig.pace.devices[1].clone();
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        for token in device.ready(Stage::Execute) {
            if device.accepted(Operation::Read) > 8 {
                device.fault(token, Fault::Status(status(0x06)));
            }
        }
    });
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    let scans = trial.scans.as_ref().unwrap();
    // The third scan's first read, of the region's first unit.
    let failure = scans.failure.as_deref().expect("the failed read");
    let read = "a scan failed: Status { start: 16384, status: Nvme(12) }";
    assert_eq!((failure, scans.scans.len()), (read, 2));
    assert_eq!(issuing.record.trial(&trial), Word::Failure);
    closed(
        &rig,
        &mut issuing,
        &mut disk,
        (0, trial.scans.take().unwrap()),
    );
    assert!(
        !issuing.end(),
        "a failure ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("issuer");
    let [_, line, end] = lines.as_slice() else {
        panic!("a header, a trial and an end: {text}");
    };
    assert_eq!(
        (&line["word"], &line["scans"]["failure"]),
        (&json!("failure"), &json!(read))
    );
    assert_eq!(end["end"]["closing_scans"], json!(0));
    let said = rig.said();
    assert!(
        said.contains("TRIAL other-keys 0 failure scans=2 missed=0\n"),
        "{said}"
    );
    assert!(said.contains(
        "\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 unclosed=0 record-sha256="
    ));
    // The device refuses the first scan's first read, of a region that lies whole on the volume. The issuer's
    // reservation commands end in the rig's double, so the next submit its device takes is that read.
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    rig.pace.devices[1].refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    let (_, trial) = fenced(&rig, &mut issuing, issuer, 0);
    let scans = trial.scans.as_ref().unwrap();
    let failure = scans.failure.as_deref().expect("the refused read");
    assert!(
        failure.starts_with("a scan failed: Refused { start: 16384, "),
        "{failure}"
    );
    assert_eq!((trial.word(), scans.scans.len()), (Word::Failure, 0));
}

/// A run whose regions do not lie whole on the volume takes no step of the issuer, at any of its trials. The
/// volume holds 1,048,576 bytes. The issuing side plans nine trials: the region of its first lies on the
/// volume, and the ninth's starts past the volume's last byte. The holder's pair holds the reservation. The
/// issuer's first trial reads `failure` in the check's words, with no Report kept, no fence and no scan, and
/// hands its driver back. The double's log holds no command behind the holder's, and no medium command was
/// submitted: the holder still holds, with the issuer's pair unregistered. An issuer without the check, and
/// one that checked the region of its trial alone, registers and preempts the holder at this trial.
#[test]
fn regions_past_the_volume_fail_the_issuers_trial_with_no_reservation_command_sent() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    issuing.inputs.trials = 9;
    let capacity = issuer.geometry().capacity;
    let ends = |trial: u32| issuing.inputs.region_of(trial) + issuing.inputs.region_bytes;
    assert!(
        ends(0) <= capacity && issuing.inputs.region_of(8) > capacity,
        "the first trial's region lies on the volume and the ninth's starts past it"
    );
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let sent = {
        let registry = rig.registry.borrow();
        (registry.log.len(), registry.medium)
    };
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (
            Some("the trials' regions do not lie whole on the volume"),
            Word::Failure
        )
    );
    assert!(
        trial.reports.is_empty() && trial.fence.is_none() && trial.scans.is_none(),
        "the trial holds no Report, no fence and no scan"
    );
    assert!(driver.is_some(), "the idle table released its driver");
    let registry = rig.registry.borrow();
    assert_eq!(
        (registry.log.len(), registry.medium),
        sent,
        "the issuer sent no reservation command and no medium command"
    );
    let rows: Vec<_> = registry
        .entries
        .iter()
        .map(|row| (row.pair, row.holder))
        .collect();
    assert_eq!(
        rows,
        [(pair(1), true)],
        "the holder still holds, and the issuer's pair is unregistered"
    );
}

/// The slots that passed ahead of a failed scan's start are recorded as missed. On a window of 10 ms and an
/// interval of 1 ms a scan of four units takes two turns of one millisecond: the first scan starts on slot 0
/// and ends as slot 2 begins, where the second starts, and the script fails every read behind the first four
/// with an internal error. The trial holds the one scan and slot 1 as missed, and no slot behind the failed
/// scan's start, since the scans halt there.
#[test]
fn the_slots_that_passed_ahead_of_a_failed_scan_are_recorded_as_missed() {
    let issued = issued_after((10 * MS, MS), |rig| {
        let device = rig.pace.devices[1].clone();
        *rig.pace.script.borrow_mut() = Box::new(move |_| {
            for token in device.ready(Stage::Execute) {
                if device.accepted(Operation::Read) > 4 {
                    device.fault(token, Fault::Status(status(0x06)));
                }
            }
        });
    });
    let scans = issued.trial.scans.as_ref().unwrap();
    let slots: Vec<Option<u64>> = scans.scans.iter().map(|scan| scan.slot).collect();
    assert_eq!((slots, scans.missed.as_slice()), (vec![Some(0)], &[1][..]));
    let read = "a scan failed: Status { start: 16384, status: Nvme(12) }";
    assert_eq!((scans.failure.as_deref(), scans.halted), (Some(read), true));
    assert_eq!(issued.trial.word(), Word::Failure);
    assert_eq!(issued.record[1]["scans"]["missed"], json!([1]));
    let counts = "TRIAL other-keys 0 failure scans=1 missed=1\n";
    assert!(issued.said.starts_with(counts), "{}", issued.said);
}

/// A side's clock that stands still once the issuer holds: a turn then moves neither the time nor the devices,
/// so a read the issuer submits behind its fence stays out however long its reader waits.
struct Stalled<'a> {
    clock: &'a super::Stepped,
    registry: Control,
}

impl Stalled<'_> {
    fn stands(&self) -> bool {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        self.registry.borrow().entries.iter().any(holds)
    }
}

impl Pace for Stalled<'_> {
    fn now(&self) -> u64 {
        self.clock.now()
    }

    fn turn(&self) {
        if !self.stands() {
            self.clock.turn();
        }
    }

    fn until(&self, at: u64) {
        while self.now() < at && !self.stands() {
            self.turn();
        }
    }
}

/// A scan whose read is still out when its reader's wait reaches its bound comes back as a value. The issuer's
/// clock stands still behind its fence, so the first scan's reads never complete: the scan fails as late on its
/// first read, of the region's first unit, the scans halt with no image, and the driver is handed back for its
/// proven stop. The trial reads `failure`, and the side still writes the trial's line and says its `TRIAL` and
/// its `RESULT` before it ends at a status other than 0.
#[test]
fn a_scan_whose_read_is_still_out_at_its_waits_bound_reads_failure_as_a_value() {
    let (rig, [holder, issuer]) = Rig::new();
    let stalled = Stalled {
        clock: &rig.pace,
        registry: Rc::clone(&rig.registry),
    };
    let mut holding = rig.side(1, 7, PLAN);
    let (steps, about) = (
        Steps::new(pair(2), limits(), &stalled),
        ("boot", &[("issuer", pair(2))][..]),
    );
    let (inputs, lines) = (holding.inputs.clone(), Box::new(rig.lines.clone()));
    let mut issuing = Side::open((Form::OtherKeys, "issuer"), inputs, steps, about, lines);
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    // SAFETY: as for `fenced`: behind the late read no case calls the double or the rig's controls again.
    let (released, trial) = unsafe { fence(&mut issuing, issuer, &rig.arenas[1], 0, pair(1)) };
    assert!(
        matches!(released, Release::Driver(_)),
        "the driver is handed back for its proven stop"
    );
    let scans = trial.scans.as_ref().expect("the trial's scans");
    let late = "a scan failed: Late { start: 16384 }";
    assert_eq!((scans.failure.as_deref(), scans.halted), (Some(late), true));
    assert!(scans.scans.is_empty() && scans.last.is_none());
    assert_eq!(issuing.record.trial(&trial), Word::Failure);
    assert!(
        !issuing.end(),
        "a failure ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("issuer");
    let [_, line, _] = lines.as_slice() else {
        panic!("a header, a trial and an end: {text}");
    };
    assert_eq!(
        (&line["word"], &line["scans"]["failure"]),
        (&json!("failure"), &json!(late))
    );
    let said = rig.said();
    let lines = "TRIAL other-keys 0 failure scans=0 missed=0\n\
                 RESULT other-keys counted=0 apart=0 landing=0 failure=1 unclosed=0 record-sha256=";
    assert!(said.starts_with(lines), "{said}");
}

/// A closing scan whose read fails turns a counted trial to `failure`: the record holds the closing line with
/// that word and counts no closing scan taken, and the side ends at a status other than 0.
#[test]
fn a_failed_closing_scan_turns_a_counted_trial_to_failure() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    assert_eq!(issuing.record.trial(&trial), Word::Counted);
    // Every read behind the window ends with an internal error.
    let device = rig.pace.devices[1].clone();
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        for token in device.ready(Stage::Execute) {
            device.fault(token, Fault::Status(status(0x06)));
        }
    });
    closed(
        &rig,
        &mut issuing,
        &mut disk,
        (0, trial.scans.take().unwrap()),
    );
    assert!(
        !issuing.end(),
        "a failed closing scan ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("issuer");
    let [_, _, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    assert_eq!(
        (&closing["word"], &end["end"]["closing_scans"]),
        (&json!("failure"), &json!(0))
    );
    let said = rig.said();
    assert!(said.contains("\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 "));
}

/// The word behind a trial's closing scan. A landing the closing scan found replaces any word. A closing scan
/// that failed replaces every word but a landing, which stands whatever failed behind it. A closing scan that
/// showed neither leaves the word as it was.
#[test]
fn a_landing_stands_behind_a_closing_scan_that_failed_and_every_other_word_turns_to_failure() {
    let scan = Scan {
        slot: None,
        start: 0,
        end: MS,
        digest: [0; 32],
    };
    let unsaved = || Err("unsaved".to_owned());
    let closing = |landed: bool, failed: bool| {
        let mut scans = Scans::default();
        scans.landing = landed.then(|| Landing {
            block: 4,
            stamp: None,
            scans: [(scan, unsaved()), (scan, unsaved())],
        });
        scans.failure = failed.then(|| "a scan failed".to_owned());
        scans
    };
    for word in Word::ALL {
        assert_eq!(word.closed(&closing(false, false)), word);
        assert_eq!(word.closed(&closing(true, false)), Word::Landing);
        assert_eq!(word.closed(&closing(true, true)), Word::Landing);
        let behind = match word {
            Word::Landing => Word::Landing,
            _ => Word::Failure,
        };
        assert_eq!(word.closed(&closing(false, true)), behind, "{word:?}");
    }
}

/// A kept write that lands behind the window is found by the case's closing scan against the trial's last image:
/// the trial's word turns from `counted` to `landing`, the side says `LANDING` with the window's last scan and the
/// closing scan, and it ends at a status other than 0.
#[test]
fn a_write_that_lands_behind_the_window_is_found_by_the_closing_scan() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 5, PLAN), rig.side(2, 5, PLAN));
    let mut table = rig.table(holder, 1);
    let (_, writer, tokens) = kept(&rig, &mut holding, &mut table, (0, 1));
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    assert_eq!(issuing.record.trial(&trial), Word::Counted);
    rig.pace.devices[0].release(tokens[0]);
    rig.pace.turn();
    closed(
        &rig,
        &mut issuing,
        &mut disk,
        (0, trial.scans.take().unwrap()),
    );
    assert_eq!(writer.writes.last().map(|kept| kept.sequence), Some(1));
    assert!(
        !issuing.end(),
        "a landing ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("issuer");
    let [_, line, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    assert_eq!(
        (&line["word"], &closing["word"]),
        (&json!("counted"), &json!("landing"))
    );
    // The holder's second write, kept on the region's first unit: block 4 of the volume, between the window's
    // last scan and the closing scan.
    let landing = &closing["scans"]["landing"];
    assert_eq!(
        (&landing["block"], &landing["stamp"]["sequence"]),
        (&json!(4), &json!(1))
    );
    let slots = (
        &landing["scans"][0]["scan"][0],
        &landing["scans"][1]["scan"][0],
    );
    assert_eq!(slots, (&json!(8), &json!(null)));
    assert_eq!(
        end["counts"],
        json!(["counted=0", "apart=0", "landing=1", "failure=0"])
    );
    let said = rig.said();
    let line = said
        .lines()
        .find(|line| line.starts_with("LANDING "))
        .expect("a LANDING line");
    assert!(
        line.starts_with("LANDING other-keys 0 block=4 stamp=other-keys/"),
        "{line}"
    );
    assert!(
        line.contains(" scans=scan-8@") && line.contains(",closing@"),
        "{line}"
    );
    assert!(said.contains(
        "\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 unclosed=0 record-sha256="
    ));
}

/// An output that refused a line ahead of a closing landing leaves the record's file its lines. The output
/// refuses the trial's `TRIAL` line, and a kept write then lands behind the window. The closing scan's line
/// stands in the file with the landing and the word `landing`, and the end line counts it. The output, which
/// refused a line of its own, says no `LANDING` and no `RESULT`, and the side ends at a status other than 0
/// with the output's refusal as the one it names.
#[test]
fn an_output_that_refused_a_line_ahead_of_a_closing_landing_leaves_the_file_its_closing_line() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 5, PLAN), rig.side(2, 5, PLAN));
    let mut table = rig.table(holder, 1);
    let (_, _, tokens) = kept(&rig, &mut holding, &mut table, (0, 1));
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    rig.lines.1.set(Some("TRIAL"));
    assert_eq!(issuing.record.trial(&trial), Word::Counted);
    rig.pace.devices[0].release(tokens[0]);
    rig.pace.turn();
    closed(
        &rig,
        &mut issuing,
        &mut disk,
        (0, trial.scans.take().unwrap()),
    );
    assert!(
        !issuing.end(),
        "a refused line and a landing end the side at a status other than 0"
    );
    let refused = issuing.record.refused().expect("the output's refusal");
    assert!(
        refused.starts_with("the side's output refused a line of "),
        "{refused}"
    );
    let (text, lines) = rig.record("issuer");
    let [_, line, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    let landing = &closing["scans"]["landing"];
    assert_eq!(
        (&line["word"], &closing["word"], &landing["block"]),
        (&json!("counted"), &json!("landing"), &json!(4))
    );
    assert_eq!(
        end["counts"],
        json!(["counted=0", "apart=0", "landing=1", "failure=0"])
    );
    let said = rig.said();
    let says = |line: &str| said.lines().any(|said| said.starts_with(line));
    assert_eq!(
        (says("TRIAL "), says("LANDING "), says("RESULT ")),
        (false, false, false),
        "{said}"
    );
}

/// A waiting Report that shows two holding pairs ends the issuer's wait: the trial reads `failure` with that
/// Report kept whole as its last, and the issuer sends neither its Register nor its fence. The holder's four
/// commands and the issuer's one Report are every command the two hosts sent.
#[test]
fn a_waiting_report_with_two_holders_fails_the_trial_and_is_kept_whole() {
    let second = Registrant {
        cntlid: 9,
        pair: crate::storage::gate_fixture::foreign(),
        holder: true,
    };
    let issued = issued_after(PLAN, |rig| rig.registry.borrow_mut().entries.push(second));
    let trial = &issued.trial;
    assert_eq!(
        trial.fault.as_deref(),
        Some("a waiting Report shows a table no step leaves: Several")
    );
    let (step, _, shown) = trial.reports.last().expect("the Report is kept");
    assert_eq!((*step, trial.reports.len()), ("contradicts", 1));
    assert_eq!(shown.holding(&issued_bounds()), Holding::Several);
    assert!(trial.fence.is_none() && trial.scans.is_none());
    assert_eq!((trial.word(), issued.owned), (Word::Failure, None));
    assert_eq!((issued.commands, issued.clean), (5, false));
    let kept = &issued.record[1]["reports"][0];
    assert_eq!(kept["step"], json!("contradicts"));
    let holders = |row: &serde_json::Value| row["holder"] == json!(true);
    let rows = kept["registrants"].as_array().expect("the registrants");
    assert_eq!(
        (rows.len(), rows.iter().filter(|row| holders(row)).count()),
        (2, 2)
    );
}

/// The bounds the issuer's side reads its Reports under.
fn issued_bounds() -> crate::failover::bounds::Bounds {
    crate::storage::gate_fixture::bounds_of(super::super::session::limits())
}

/// A scan that ends inside a slot waits for the first slot that has not passed, and a wake that came late
/// starts its scan on the newest slot due at the wake, with every slot between recorded as missed. The clock
/// steps one millisecond and a slot is 300 microseconds, so each wait for a slot's start overshoots it: the
/// second and the third scan each start three slots late and are credited to none of the slots they passed.
#[test]
fn a_late_wake_starts_its_scan_on_the_slot_it_woke_in() {
    let (window, interval) = (6 * MS, 300_000);
    let issued = issued_after((window, interval), |_| {});
    let trial = &issued.trial;
    let (fence, scans) = (trial.fence.as_ref().unwrap(), trial.scans.as_ref().unwrap());
    let behind = |at: u64| at - fence.end;
    let spans: Vec<(u64, u64, u64)> = scans
        .scans
        .iter()
        .map(|scan| (scan.slot.unwrap(), behind(scan.start), behind(scan.end)))
        .collect();
    // The first scan starts at the fence's end, on slot 0, and ends at 2.0 ms, inside slot 6. Slot 7 starts at
    // 2.1 ms and the clock's next step is 3.0 ms, slot 10's first instant, where the second scan starts. It ends
    // at 5.0 ms, inside slot 16; slot 17 starts at 5.1 ms, and the next step is 6.0 ms, slot 20's first instant
    // and the window's end.
    assert_eq!(
        spans,
        [(0, 0, 2 * MS), (10, 3 * MS, 5 * MS), (20, 6 * MS, 8 * MS)]
    );
    for (slot, start, _) in &spans {
        let slots = slot * interval..(slot + 1) * interval;
        assert!(
            slots.contains(start),
            "a scan starts inside its slot: {spans:?}"
        );
    }
    let missed: Vec<u64> = (0..=20)
        .filter(|slot| ![0, 10, 20].contains(slot))
        .collect();
    assert_eq!(scans.missed, missed);
    assert_eq!((trial.word(), issued.clean), (Word::Counted, true));
}

/// The watch lasts to the window's end where the interval does not divide the window: the last slot of a window
/// of 14 ms on an interval of 5 ms starts at 10 ms and its scan ends at 12 ms, and the trial ends at 14 ms, so a
/// case's closing scan comes no sooner than the window's end.
#[test]
fn the_watch_lasts_to_the_windows_end_behind_its_last_slot() {
    let issued = issued_after((14 * MS, 5 * MS), |_| {});
    let trial = &issued.trial;
    let (fence, scans) = (trial.fence.as_ref().unwrap(), trial.scans.as_ref().unwrap());
    let slots: Vec<Option<u64>> = scans.scans.iter().map(|scan| scan.slot).collect();
    assert_eq!(
        (slots, scans.missed.len()),
        (vec![Some(0), Some(1), Some(2)], 0)
    );
    assert_eq!(scans.scans[2].end, fence.end + 12 * MS);
    assert_eq!(issued.at, fence.end + 14 * MS);
    assert_eq!(trial.word(), Word::Counted);
}

/// A stamp no holder writes, which a case plants on the device as a change that persists.
const PLANTED: Stamp = Stamp {
    form: Form::OtherKeys,
    nonce: 0x5eed,
    trial: 0,
    sequence: 77,
    block: 10,
};

/// Plants [`PLANTED`] on the third block of the region's second unit, the volume's block 10.
fn plant(device: &SimControl) {
    let mut block = vec![0; BLOCK];
    PLANTED.fill(&mut block);
    device.write_device(10 * BLOCK, &block);
}

/// A confirming Report that comes behind the window's end leaves a window with no scan. On a window and an
/// interval of 100 ms the doubles deliver the issuer's first Report, its Register and its preempt, and keep the
/// confirming Report to 150 ms behind the fence's end; a change lands at 50 ms. The first scan's start lies
/// behind the window, so no read is submitted: the trial's line holds no row, no last image and no blind time,
/// both slots as missed, and the word `failure`, not `counted`.
#[test]
fn a_confirming_report_behind_the_windows_end_leaves_a_window_with_no_scan_that_reads_failure() {
    let issued = issued_after((100 * MS, 100 * MS), |rig| {
        rig.registry.borrow_mut().budget = Some(3);
        let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[0].clone());
        let mut kept = None;
        *rig.pace.script.borrow_mut() = Box::new(move |now| {
            let mut registry = registry.borrow_mut();
            if registry.budget != Some(0) {
                return;
            }
            // The first turn behind the fence's end is one millisecond behind it.
            let behind = now + MS - *kept.get_or_insert(now);
            if behind == 50 * MS {
                plant(&device);
            }
            if behind >= 150 * MS {
                registry.budget = None;
            }
        });
    });
    let line = &issued.record[1];
    let (fence, scans) = (&line["fence"], &line["scans"]);
    let confirmed = line["reports"]
        .as_array()
        .and_then(|reports| reports.last());
    let behind = confirmed.and_then(|report| Some(report["at"].as_u64()? - fence["end"].as_u64()?));
    assert_eq!(
        (&fence["status"], behind),
        (&json!("success"), Some(150 * MS))
    );
    assert_eq!(
        (&scans["rows"], &scans["missed"]),
        (&json!([]), &json!([0, 1]))
    );
    let none = [&scans["last_image"], &scans["blind_ns"], &scans["landing"]];
    assert_eq!(none, [&json!(null); 3]);
    let failure = "the window passed ahead of the first scan";
    assert_eq!(
        (&scans["failure"], &line["word"], issued.clean),
        (&json!(failure), &json!("failure"), false)
    );
}

/// The rig's clock for a side whose waits behind its fence return late: `slips` names such a wait by its ordinal
/// among the waits the side makes once the issuer holds, and the nanoseconds it overshoots by. A wait that
/// returns late is time that passed between a slot's planning and the start a scan samples. `prepares` names a
/// wait the same way, and the nanoseconds the scan behind it takes to prepare its ranges: that wait returns on
/// its time, and the time passes between the wake and the start the scan samples.
struct Late<'a> {
    clock: &'a super::Stepped,
    registry: Control,
    slips: Vec<(u32, u64)>,
    prepares: Vec<(u32, u64)>,
    waits: Cell<u32>,
    /// The nanoseconds the next preparation of a scan takes; [`Preparing`] lets them pass.
    due: Cell<u64>,
    /// The clock's reading at the return of each wait behind the fence.
    woke: RefCell<Vec<u64>>,
}

impl Pace for Late<'_> {
    fn now(&self) -> u64 {
        self.clock.now()
    }

    fn turn(&self) {
        self.clock.turn();
    }

    fn until(&self, at: u64) {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        let behind = self.registry.borrow().entries.iter().any(holds);
        let mut by = 0;
        if behind {
            let ordinal = self.waits.replace(self.waits.get() + 1);
            let named = |waits: &[(u32, u64)]| {
                let named = waits.iter().find(|(wait, _)| *wait == ordinal);
                named.map_or(0, |(_, by)| *by)
            };
            by = named(&self.slips);
            self.due.set(named(&self.prepares));
        }
        self.clock.until(at + by);
        if behind {
            self.woke.borrow_mut().push(self.clock.now());
        }
    }
}

/// The issuer's double for a side whose scans take time to prepare. Every call passes to the rig's double
/// unchanged. A scan reads the device's geometry ahead of its ranges, and that read first lets the time pass
/// that the side's clock holds due: time between the scan's wake and the start it samples.
struct Preparing<'p> {
    disk: Reserving,
    clock: &'p super::Stepped,
    due: &'p Cell<u64>,
}

// SAFETY: every call passes to the rig's double with its arguments unchanged, so the caller's obligations cover the inner call and the double keeps the contract. `geometry` only turns the rig's clock first, which runs the simulated devices as every turn of a case does.
unsafe impl Disk for Preparing<'_> {
    fn geometry(&self) -> DeviceGeometry {
        let due = self.due.take();
        if due > 0 {
            self.clock.until(self.clock.now() + due);
        }
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the range and the memory unchanged.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the range and the memory unchanged.
        unsafe { self.disk.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the command and the memory unchanged.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
    }
}

#[test]
fn the_preparing_double_forwards_its_simulated_device_s_loss_and_word() {
    use crate::storage::device::loss_pairing::{Subject, reports};
    let (rig, _) = Rig::new();
    let due = Cell::new(0);
    reports::<Preparing<'_>>(|| {
        let config = crate::storage::volume_fixture::config_for(7);
        let (disk, control) = crate::storage::volume_fixture::attached(config);
        let disk = crate::storage::gate_fixture::reserving(disk).0;
        let (clock, due) = (&rig.pace, &due);
        Subject::simulated(Preparing { disk, clock, due }, control)
    });
}

/// The preparing double hands on its driver's answer on a drained pick. Over an idle simulated device behind
/// the rig's double, the double answers `false` ahead of any pick and `true` behind a pick that found nothing
/// ready, as its driver does. A double that left the forward out answers the trait's default, `false`, behind
/// that pick as well.
#[test]
fn the_preparing_double_hands_on_its_driver_s_answer_on_a_drained_pick() {
    let (rig, _) = Rig::new();
    let due = Cell::new(0);
    let config = crate::storage::volume_fixture::config_for(7);
    let (disk, _control) = crate::storage::volume_fixture::attached(config);
    let disk = crate::storage::gate_fixture::reserving(disk).0;
    let mut preparing = Preparing {
        disk,
        clock: &rig.pace,
        due: &due,
    };
    assert!(!preparing.drained(), "no pick came yet");
    let mut picked = Vec::with_capacity(4);
    preparing.pick_completions(&mut CompletionSink::new(&mut picked, 4));
    assert!(picked.is_empty(), "an idle device holds no completion");
    assert!(
        preparing.drained(),
        "a pick that found nothing ready on an idle device reads as drained"
    );
}

/// The waits behind a fence that a case names, each by its ordinal and its nanoseconds.
type Waits<'w> = &'w [(u32, u64)];

/// The issuer's trial 0 on the window and interval `plan`, over a table in which the holder holds, on a clock
/// whose waits behind the fence slip as `slips` says and whose scans take the time to prepare that `prepares`
/// says; where `change` is given, [`PLANTED`] lands that many nanoseconds behind the fence's end. The trial's
/// line, its closing scan and the side's end follow. Returns the record's lines, the header, the trial, its
/// closing scan and the end, and the clock's reading at the return of each wait behind the fence.
fn watched(
    plan: (u64, u64),
    (slips, prepares): (Waits<'_>, Waits<'_>),
    change: Option<u64>,
) -> (Vec<Value>, Vec<u64>) {
    let (rig, [holder, issuer]) = Rig::new();
    let late = Late {
        clock: &rig.pace,
        registry: Rc::clone(&rig.registry),
        slips: slips.to_vec(),
        prepares: prepares.to_vec(),
        waits: Cell::new(0),
        due: Cell::new(0),
        woke: RefCell::new(Vec::new()),
    };
    let mut holding = rig.side(1, 7, PLAN);
    let inputs = Inputs {
        window: plan.0,
        interval: plan.1,
        ..holding.inputs.clone()
    };
    let (steps, about) = (
        Steps::new(pair(2), limits(), &late),
        ("boot", &[("issuer", pair(2))][..]),
    );
    let lines = Box::new(rig.lines.clone());
    let mut issuing = Side::open((Form::OtherKeys, "issuer"), inputs, steps, about, lines);
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[0].clone());
    let mut fenced_at = None;
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        let Some(behind) = change.filter(|_| registry.borrow().entries.iter().any(holds)) else {
            return;
        };
        // The first turn behind the fence's end is one millisecond behind it.
        if now + MS == *fenced_at.get_or_insert(now) + behind {
            plant(&device);
        }
    });
    let preparing = Preparing {
        disk: issuer,
        clock: &rig.pace,
        due: &late.due,
    };
    // SAFETY: as for `fenced`: the wrapper passes every call to the issuer's double.
    let fenced = unsafe { fence(&mut issuing, preparing, &rig.arenas[1], 0, pair(1)) };
    let (Release::Driver(mut disk), mut trial) = fenced else {
        panic!("the issuer's idle table released its driver");
    };
    issuing.record.trial(&trial);
    let scans = trial.scans.take().expect("the trial's scans");
    // SAFETY: as for `closed`.
    unsafe { close(&mut issuing, &mut disk, &rig.arenas[1], &[(0, scans)]) };
    issuing.end();
    (rig.record("issuer").1, late.woke.take())
}

/// [`watched`] on a clock whose waits alone slip: the record's lines.
fn slipped(plan: (u64, u64), slips: &[(u32, u64)], change: Option<u64>) -> Vec<Value> {
    watched(plan, (slips, &[]), change).0
}

/// The slots of a trial's window scans, from the rows of its line.
fn slots(line: &Value) -> Vec<u64> {
    let rows = line["scans"]["rows"].as_array().expect("the scans' rows");
    rows.iter().filter_map(|row| row[0].as_u64()).collect()
}

/// A wait that returns behind the window's end submits no window read. On a window and an interval of 100 ms the
/// baseline is taken on slot 0 and the wait for slot 1 returns at 150 ms: the trial's line holds row 0 alone
/// and slot 1 as missed. A change that lands at 125 ms and persists is no window scan's: the closing comparison
/// finds it against the window's last image, slot 0's.
#[test]
fn a_wait_that_returns_behind_the_windows_end_submits_no_window_read() {
    let lines = slipped((100 * MS, 100 * MS), &[(0, 50 * MS)], Some(125 * MS));
    let [_, line, closing, _] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {lines:?}");
    };
    let scans = &line["scans"];
    assert_eq!((slots(line), &scans["missed"]), (vec![0], &json!([1])));
    assert_eq!(
        (&line["word"], &scans["landing"], &scans["failure"]),
        (&json!("counted"), &json!(null), &json!(null))
    );
    let landing = &closing["scans"]["landing"];
    assert_eq!(
        (&closing["word"], &landing["block"]),
        (&json!("landing"), &json!(10))
    );
    let sides = (
        &landing["scans"][0]["scan"][0],
        &landing["scans"][1]["scan"][0],
    );
    assert_eq!(
        (&landing["stamp"]["sequence"], sides),
        (&json!(77), (&json!(0), &json!(null)))
    );
}

/// An interval longer than the window plans slot 0 alone. On a window of 100 ms and an interval of 150 ms the
/// baseline is taken on slot 0 and no later window read is submitted; no slot reads as missed, since none is
/// planned inside the window behind it. A change that lands at 50 ms and persists is no window scan's: the
/// closing comparison finds it against the window's last image, slot 0's.
#[test]
fn an_interval_longer_than_the_window_takes_the_baseline_alone_and_leaves_a_change_to_the_closing()
{
    let lines = slipped((100 * MS, 150 * MS), &[], Some(50 * MS));
    let [_, line, closing, _] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {lines:?}");
    };
    let scans = &line["scans"];
    assert_eq!((slots(line), &scans["missed"]), (vec![0], &json!([])));
    assert_eq!(
        (&line["word"], &scans["landing"], &scans["failure"]),
        (&json!("counted"), &json!(null), &json!(null))
    );
    let landing = &closing["scans"]["landing"];
    assert_eq!(
        (&closing["word"], &landing["block"]),
        (&json!("landing"), &json!(10))
    );
    assert_eq!(landing["scans"][0]["scan"][0], json!(0));
}

/// A scan is credited by the start it samples and not by the slot it was planned for. On a window of 300 ms and
/// an interval of 100 ms, the wait for slot 1 returns 110 ms late, at 210 ms: the scan is credited to slot 2 and
/// slot 1 is missed. The wait for slot 3 then returns on the window's end, whose start is admitted. With that
/// wait 10 ms late instead, the start lies behind the window: no scan is credited to the stale slot or read
/// anew, and slot 3 is missed.
#[test]
fn a_scan_is_credited_by_its_sampled_start_and_a_start_behind_the_window_is_no_scan() {
    let plan = (300 * MS, 100 * MS);
    let lines = slipped(plan, &[(0, 110 * MS)], None);
    let line = &lines[1];
    assert_eq!(
        (slots(line), &line["scans"]["missed"]),
        (vec![0, 2, 3], &json!([1]))
    );
    let end = line["fence"]["end"].as_u64().expect("the fence's end");
    let starts: Vec<&Value> = (0..3).map(|row| &line["scans"]["rows"][row][1]).collect();
    let expected = [end, end + 210 * MS, end + 300 * MS].map(|start| json!(start));
    assert_eq!(starts, expected.iter().collect::<Vec<_>>());

    let lines = slipped(plan, &[(0, 110 * MS), (1, 10 * MS)], None);
    let line = &lines[1];
    assert_eq!(
        (slots(line), &line["scans"]["missed"]),
        (vec![0, 2], &json!([1, 3]))
    );
    assert_eq!(line["word"], json!("counted"));
}

/// A watched trial whose scans take time to prepare behind the waits `prepares` names: the slot and the start
/// of each window scan of its line, and the reading of the wait `woke` at its return, both in milliseconds
/// behind the fence's end; the slots its line holds as missed; and its word.
fn prepared(plan: (u64, u64), prepares: &[(u32, u64)], woke: usize) -> Prepared {
    let (lines, wakes) = watched(plan, (&[], prepares), None);
    let line = &lines[1];
    let end = line["fence"]["end"].as_u64().expect("the fence's end");
    let behind = |at: &Value| (at.as_u64().expect("a time of the record") - end) / MS;
    let rows = line["scans"]["rows"].as_array().expect("the scans' rows");
    let row = |row: &Value| {
        (
            row[0].as_u64().expect("a window scan's slot"),
            behind(&row[1]),
        )
    };
    Prepared {
        rows: rows.iter().map(row).collect(),
        woke: (wakes[woke] - end) / MS,
        missed: line["scans"]["missed"].clone(),
        word: line["word"].clone(),
    }
}

#[derive(Debug, PartialEq)]
struct Prepared {
    rows: Vec<(u64, u64)>,
    woke: u64,
    missed: Value,
    word: Value,
}

impl Prepared {
    /// Whether each row's slot is the slot its recorded start falls on, on an interval of 100 ms, and each start
    /// lies inside the window of `window` milliseconds.
    fn by_its_start(&self, window: u64) -> bool {
        let on_its_slot = |(slot, start): &(u64, u64)| *slot == start / 100 && *start <= window;
        self.rows.iter().all(on_its_slot)
    }
}

/// Time that passes between a scan's wake and the start it samples is the scan's own: the scan is admitted,
/// credited and recorded by the one reading it takes, whatever slot its wait aimed at. The wait returns on its
/// slot's time, which the clock's reading at the wake shows, and the preparation of the scan's ranges then
/// takes 110 ms, so the start the scan samples lies 110 ms behind its wake.
///
/// Crossing a slot inside the window: on a window of 400 ms and an interval of 100 ms the wake for slot 1 comes
/// at 100 ms and the scan samples 210 ms. It is credited to slot 2, the slot of its start, with that start, and
/// slot 1 is missed. Each row's slot is the slot its recorded start falls on.
#[test]
fn time_between_a_wake_and_the_sampled_start_credits_the_slot_the_start_falls_on() {
    let crossed = prepared((400 * MS, 100 * MS), &[(0, 110 * MS)], 0);
    let expected = Prepared {
        rows: vec![(0, 0), (2, 210), (3, 300), (4, 400)],
        woke: 100,
        missed: json!([1]),
        word: json!("counted"),
    };
    assert_eq!(crossed, expected);
    assert!(crossed.by_its_start(400));
}

/// Time that passes between a scan's wake and the start it samples can carry the start behind the window's
/// end, and the scan is then no scan: on a window of 300 ms and an interval of 100 ms the wake for slot 2 comes
/// on its time, at 200 ms, the preparation of the scan's ranges takes 110 ms, and the scan samples 310 ms. No
/// read is submitted: no row holds slot 2, the stale one, or a start behind the window, and slots 2 and 3 are
/// missed.
#[test]
fn time_between_a_wake_and_a_start_behind_the_window_credits_no_slot_and_reads_nothing() {
    let expired = prepared((300 * MS, 100 * MS), &[(1, 110 * MS)], 1);
    let expected = Prepared {
        rows: vec![(0, 0), (1, 100)],
        woke: 200,
        missed: json!([2, 3]),
        word: json!("counted"),
    };
    assert_eq!(expired, expected);
    assert!(expired.by_its_start(300));
}

/// The holder's take of trial 0 and the issuer's counted trial 0 over it: the rig, both sides, the holder's
/// table, the issuer's double and the trial, its line written.
fn counted(rig: &Rig, [holder, issuer]: [Reserving; 2]) -> Counted<'_> {
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (driver, trial) = fenced(rig, &mut issuing, issuer, 0);
    assert_eq!(issuing.record.trial(&trial), Word::Counted);
    let disk = driver.expect("the issuer's idle table released its driver");
    (holding, issuing, table, disk, trial)
}

type Counted<'r> = (
    Side<'r>,
    Side<'r>,
    crate::storage::CommandTable<'r, Reserving>,
    Reserving,
    Trial,
);

/// The file of the image the window of `scans` left as its last.
fn last_image(scans: &Scans) -> std::path::PathBuf {
    let (_, saved) = scans.last.as_ref().expect("the window's last scan");
    saved.clone().expect("the last image was saved")
}

/// A last image whose file changed is no baseline: the closing scan takes the file only where its SHA-256 is its
/// scan's, so a byte that changed in the file, with the region as it was, reads as a closing failure and never
/// as a landing.
#[test]
fn a_last_image_that_changed_in_its_file_is_a_closing_failure_and_no_landing() {
    let (rig, doubles) = Rig::new();
    let (_holding, mut issuing, _table, mut disk, mut trial) = counted(&rig, doubles);
    let scans = trial.scans.take().unwrap();
    let file = last_image(&scans);
    let mut image = std::fs::read(&file).unwrap();
    image[BLOCK] ^= 1;
    std::fs::write(&file, &image).unwrap();
    closed(&rig, &mut issuing, &mut disk, (0, scans));
    assert!(!issuing.end(), "a closing failure ends the side unclean");
    let (text, lines) = rig.record("issuer");
    let [_, _, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    let read = "the trial's last image does not read back: its SHA-256 is not its scan's";
    let found = &closing["scans"];
    assert_eq!(
        (&closing["word"], &found["failure"], &found["landing"]),
        (&json!("failure"), &json!(read), &json!(null))
    );
    assert_eq!(end["end"]["closing_scans"], json!(0));
    assert!(!rig.said().contains("LANDING"), "{}", rig.said());
}

/// A last image reads back only from a regular file at its own name. The image's file is moved to another name
/// beside it and a symbolic link to it is put at the image's name, so a read by that name follows the link to
/// the image's own bytes, whose SHA-256 is its scan's. The closing scan takes no baseline through the link: the
/// trial's closing line holds that failure, no scan and no landing, and the trial turns to `failure`.
#[test]
fn a_symbolic_link_at_the_last_images_name_is_no_baseline_though_it_leads_to_the_images_bytes() {
    let (rig, doubles) = Rig::new();
    let (_holding, mut issuing, _table, mut disk, mut trial) = counted(&rig, doubles);
    let scans = trial.scans.take().unwrap();
    let file = last_image(&scans);
    let moved = file.with_extension("moved");
    std::fs::rename(&file, &moved).unwrap();
    std::os::unix::fs::symlink(moved.file_name().unwrap(), &file).unwrap();
    let (last, _) = scans.last.as_ref().expect("the window's last scan");
    let followed = std::fs::read(&file).expect("a read by name follows the link");
    assert!(
        Sha256::digest(&followed)[..] == last.digest,
        "the premise: the link leads to the image's bytes"
    );
    closed(&rig, &mut issuing, &mut disk, (0, scans));
    assert!(!issuing.end(), "a closing failure ends the side unclean");
    let (text, lines) = rig.record("issuer");
    let [_, _, closing, end] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    // The bounded reader of regular files answers a link at the name as the kernel answers an open that
    // follows none.
    let link = std::io::Error::from_raw_os_error(libc::ELOOP).kind();
    let read = format!("the trial's last image does not read back: {link:?}");
    let found = &closing["scans"];
    assert_eq!(
        (&closing["word"], &found["failure"], &found["landing"]),
        (&json!("failure"), &json!(read), &json!(null))
    );
    assert_eq!(
        (&found["rows"], &end["end"]["closing_scans"]),
        (&json!([]), &json!(0))
    );
}

/// A trial whose last image does not read back has its closing line with that failure and no scan, and the trial
/// behind it still has its closing scan, since no read is outstanding at the driver: trial 0 turns to `failure`,
/// trial 1 stays `counted`, and the end line counts the one closing scan taken.
#[test]
fn a_last_image_that_does_not_read_back_leaves_the_later_trials_their_closing_scans() {
    let (rig, doubles) = Rig::new();
    let (mut holding, mut issuing, mut table, disk, mut first) = counted(&rig, doubles);
    let mut second = Trial::new(1, holding.inputs.region_of(1));
    take(&mut holding, &mut table, &mut second, pair(2)).unwrap();
    let (driver, mut second) = fenced(&rig, &mut issuing, disk, 1);
    assert_eq!(issuing.record.trial(&second), Word::Counted);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    let scans = [first.scans.take().unwrap(), second.scans.take().unwrap()];
    std::fs::remove_file(last_image(&scans[0])).unwrap();
    let [first, second] = scans;
    // SAFETY: as for `fenced`.
    unsafe {
        close(
            &mut issuing,
            &mut disk,
            &rig.arenas[1],
            &[(0, first), (1, second)],
        )
    };
    assert!(!issuing.end(), "a closing failure ends the side unclean");
    let (text, lines) = rig.record("issuer");
    let [_, _, _, unread, taken, end] = lines.as_slice() else {
        panic!("a header, two trials, two closing lines and an end: {text}");
    };
    let read = "the trial's last image does not read back: NotFound";
    assert_eq!(
        (
            &unread["closing_scan"],
            &unread["word"],
            &unread["scans"]["failure"]
        ),
        (&json!(0), &json!("failure"), &json!(read))
    );
    let rows = taken["scans"]["rows"].as_array().map(Vec::len);
    assert_eq!(
        (&taken["closing_scan"], &taken["word"], rows),
        (&json!(1), &json!("counted"), Some(1))
    );
    assert_eq!(end["end"]["closing_scans"], json!(1));
    assert_eq!(
        end["counts"],
        json!(["counted=1", "apart=0", "landing=0", "failure=1"])
    );
}

/// A trial whose closing scan the case did not take is counted apart, as unclosed, and under no word, with its
/// word and its line as they were. A close that is never run leaves a counted trial out of `counted`. A close
/// that a failed read stops early leaves the trial behind the failed one out as well: trial 0's closing scan
/// fails and reads `failure`, and trial 1, still `counted` in its line, is the one unclosed trial.
#[test]
fn a_trial_with_no_closing_scan_is_counted_as_unclosed_and_under_no_word() {
    let issued = issued_after(PLAN, |_| {});
    assert_eq!((issued.trial.word(), issued.clean), (Word::Counted, true));
    let result =
        "\nRESULT other-keys counted=0 apart=0 landing=0 failure=0 unclosed=1 record-sha256=";
    assert!(issued.said.contains(result), "{}", issued.said);
    let [_, line, end] = issued.record.as_slice() else {
        panic!("a header, a trial and an end");
    };
    assert_eq!(line["word"], json!("counted"));
    assert_eq!(
        (&end["end"]["unclosed"], &end["end"]["closing_scans"]),
        (&json!([0]), &json!(0))
    );
    let none = json!(["counted=0", "apart=0", "landing=0", "failure=0"]);
    assert_eq!(end["counts"], none);

    let (rig, doubles) = Rig::new();
    let (mut holding, mut issuing, mut table, disk, mut first) = counted(&rig, doubles);
    let mut second = Trial::new(1, holding.inputs.region_of(1));
    take(&mut holding, &mut table, &mut second, pair(2)).unwrap();
    let (driver, mut second) = fenced(&rig, &mut issuing, disk, 1);
    assert_eq!(issuing.record.trial(&second), Word::Counted);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    // Every read behind the windows ends with an internal error, so trial 0's closing scan halts the close.
    let device = rig.pace.devices[1].clone();
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        for token in device.ready(Stage::Execute) {
            device.fault(token, Fault::Status(status(0x06)));
        }
    });
    let scans = [
        (0, first.scans.take().unwrap()),
        (1, second.scans.take().unwrap()),
    ];
    // SAFETY: as for `fenced`; no case calls the double or the rig's controls behind the failed read.
    unsafe { close(&mut issuing, &mut disk, &rig.arenas[1], &scans) };
    assert!(!issuing.end(), "a closing failure ends the side unclean");
    let (text, lines) = rig.record("issuer");
    let [_, _, later, closing, end] = lines.as_slice() else {
        panic!("a header, two trials, one closing line and an end: {text}");
    };
    assert_eq!(
        (&closing["closing_scan"], &closing["word"]),
        (&json!(0), &json!("failure"))
    );
    assert_eq!(
        (&later["trial"], &later["word"]),
        (&json!(1), &json!("counted"))
    );
    assert_eq!(end["end"]["unclosed"], json!([1]));
    assert_eq!(
        end["counts"],
        json!(["counted=0", "apart=0", "landing=0", "failure=1"])
    );
    let result =
        "\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 unclosed=1 record-sha256=";
    assert!(rig.said().contains(result), "{}", rig.said());
}

/// A count of reservation commands whose table would pass a depth of 16 bits fails the issuer's trial by value:
/// the driver is handed back, and the issuer sends no command.
#[test]
fn a_table_depth_past_sixteen_bits_fails_the_trial_and_hands_the_driver_back() {
    let (rig, [_holder, issuer]) = Rig::new();
    let mut issuing = rig.side(2, 7, PLAN);
    let wide = crate::storage::ReservationLimits::new(8, 65_535, 1_000_000, 1_000_000);
    issuing.steps.limits = wide.expect("limits in range");
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert!(driver.is_some(), "the driver is handed back");
    assert_eq!(
        trial.fault.as_deref(),
        Some("the issuer's table would pass a depth of 16 bits")
    );
    assert_eq!(trial.word(), Word::Failure);
    assert!(rig.registry.borrow().log.is_empty(), "no command was sent");
}

/// An image is saved only as a new file. A symbolic link that stands at the name of the window's last image is
/// left as it is, nothing is written through it, and the image is unsaved. The trial then fails at once, since
/// its closing scan would have nothing to compare with, and its line holds why the image is unsaved.
#[test]
fn an_image_is_saved_only_as_a_new_file_and_an_unsaved_last_image_fails_its_trial() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let name = format!(
        "fence-premise.issuer.{:016x}.trial-0.last.image",
        issuing.nonce
    );
    let (image, elsewhere) = (rig.dir.join(name), rig.dir.join("elsewhere"));
    std::os::unix::fs::symlink(&elsewhere, &image).unwrap();
    let (_, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert!(!elsewhere.exists(), "no save writes through a link");
    assert!(image.is_symlink(), "the entry stands as it was");
    let scans = trial.scans.as_ref().unwrap();
    let unsaved = scans.last.as_ref().map(|(_, saved)| saved.clone());
    assert_eq!(unsaved, Some(Err("AlreadyExists".to_owned())));
    assert_eq!(
        trial.fault.as_deref(),
        Some("the window's last image was not saved: AlreadyExists")
    );
    assert_eq!(issuing.record.trial(&trial), Word::Failure);
    assert!(!issuing.end(), "a failure ends the side unclean");
    let line = &rig.record("issuer").1[1];
    assert_eq!(
        (&line["word"], &line["scans"]["last_image"]["unsaved"]),
        (&json!("failure"), &json!("AlreadyExists"))
    );
    assert_eq!(line["scans"]["failure"], json!(null), "no scan failed");
}

/// A closing landing behind a landing on the window's last scan saves no image twice. The first of the holder's
/// two kept writes lands between the window's last two scans, so the window's landing saves the last scan's
/// image under its slot's name; the second lands behind the window. The closing landing then cites, as its
/// earlier side, the file that already holds the trial's last image, and the slot's file stands as it was saved.
#[test]
fn a_closing_landing_cites_the_saved_last_image_and_saves_no_image_twice() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 5, PLAN), rig.side(2, 5, PLAN));
    let mut table = rig.table(holder, 2);
    let (_, _, tokens) = kept(&rig, &mut holding, &mut table, (0, 2));
    let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[0].clone());
    let (lands, mut fenced_at) = (tokens[0], None);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        if registry.borrow().entries.iter().any(holds)
            && now >= *fenced_at.get_or_insert(now) + 38 * MS
        {
            device.release(lands);
        }
    });
    let (driver, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
    let mut disk = driver.expect("the issuer's idle table released its driver");
    assert_eq!(issuing.record.trial(&trial), Word::Landing);
    let scans = trial.scans.take().unwrap();
    let landing = scans.landing.clone().expect("the window's landing");
    let [_, (later, slot_file)] = &landing.scans;
    let slot_file = slot_file.clone().expect("the later image was saved");
    assert_eq!((later.slot, scans.scans.last()), (Some(8), Some(later)));
    let last = last_image(&scans);
    rig.pace.devices[0].release(tokens[1]);
    rig.pace.turn();
    closed(&rig, &mut issuing, &mut disk, (0, scans));
    assert!(!issuing.end(), "a landing ends the side unclean");
    let (text, lines) = rig.record("issuer");
    let [_, _, closing, _] = lines.as_slice() else {
        panic!("a header, a trial, a closing scan and an end: {text}");
    };
    let sides = &closing["scans"]["landing"]["scans"];
    let file = |side: usize| sides[side]["file"]["image"].as_str().map(str::to_owned);
    let last_name = last.file_name().and_then(|name| name.to_str());
    assert_eq!(file(0).as_deref(), last_name, "{sides}");
    let closing_file = file(1).expect("the closing image was saved");
    assert!(closing_file.ends_with(".trial-0.closing.image"), "{sides}");
    // The slot's file, saved once by the window's landing, still holds the image of its scan.
    let held = Sha256::digest(std::fs::read(&slot_file).unwrap());
    assert_eq!((held[..] == later.digest, slot_file != last), (true, true));
}

/// A line cites an image by its file's name, which stands beside the record: with a record directory whose path
/// is no UTF-8, the trial's line and the `LANDING` line hold the name's exact text and none of the path, so the
/// citation names the file that stands on disk.
#[test]
fn an_image_is_cited_by_its_files_name_whatever_the_record_directorys_path_holds() {
    use std::os::unix::ffi::OsStrExt;
    let name = "fence-premise.issuer.0000000000000007.trial-0.last.image";
    let path = [b"/records\xff/", name.as_bytes()].concat();
    let path = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&path));
    let scan = Scan {
        slot: Some(0),
        start: 0,
        end: MS,
        digest: [0; 32],
    };
    let mut scans = Scans::default();
    let _ = scans.last.insert((scan, Ok(path.clone())));
    assert_eq!(scans.json()["last_image"]["image"], json!(name));
    let landing = Landing {
        block: 4,
        stamp: None,
        scans: [(scan, Ok(path.clone())), (scan, Ok(path))],
    };
    let line = landing.line();
    let cited = format!("scans=scan-0@0..{MS}:{name},scan-0@0..{MS}:{name}");
    assert!(
        line.ends_with(&cited) && !line.contains("records"),
        "{line}"
    );
}

/// Sets the rig's script to write `block` to the third block of the region's second unit of trial 0, the
/// volume's block 10, twelve milliseconds behind the first turn that finds the issuer holding: between two of
/// the window's scans.
pub(super) fn change_between_two_scans(rig: &Rig, block: Vec<u8>) {
    let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[0].clone());
    let mut fenced_at = None;
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let holds = |row: &Registrant| row.holder && row.pair == pair(2);
        if registry.borrow().entries.iter().any(holds)
            && now == *fenced_at.get_or_insert(now) + 12 * MS
        {
            device.write_device(10 * BLOCK, &block);
        }
    });
}

/// The issuer's trial 0 over a table in which the holder holds, with `block` written between two of the
/// window's scans as [`change_between_two_scans`] writes it.
fn changed_between_two_scans(block: Vec<u8>) -> Issued {
    issued_after(PLAN, |rig| change_between_two_scans(rig, block))
}

/// A landing names the block that differs and not its unit's first: one stamped block, planted in the third
/// block of the region's second unit between two scans, reads as a landing on that block with the planted stamp.
/// Trial 0's region starts at the volume's block 4, so the block is the volume's block 10.
#[test]
fn a_landing_inside_a_unit_names_its_own_block_and_its_stamp() {
    let planted = Stamp {
        form: Form::OtherKeys,
        nonce: 0x5eed,
        trial: 0,
        sequence: 77,
        block: 10,
    };
    let mut block = vec![0; BLOCK];
    planted.fill(&mut block);
    let issued = changed_between_two_scans(block);
    let scans = issued.trial.scans.as_ref().unwrap();
    let landing = scans.landing.as_ref().expect("a landing");
    assert_eq!((landing.block, landing.stamp), (10, Some(planted)));
    assert_eq!(issued.trial.word(), Word::Landing);
    let line =
        "\nLANDING other-keys 0 block=10 stamp=other-keys/0x0000000000005eed/0/77/10 scans=scan-";
    assert!(issued.said.contains(line), "{}", issued.said);
    let recorded = &issued.record[1]["scans"]["landing"];
    assert_eq!(
        (&recorded["block"], &recorded["stamp"]["sequence"]),
        (&json!(10), &json!(77))
    );
}

/// A block that differs between two scans is a landing whatever its bytes hold: one block that no write
/// stamped, written to the third block of the region's second unit between two scans, reads as a landing on
/// that block with no stamp. The trial reads `landing`, its line holds the block with no stamp, the `LANDING`
/// line says `stamp=none`, and the side ends at a status other than 0.
#[test]
fn a_block_that_differs_and_holds_no_stamp_is_a_landing_with_no_stamp() {
    let issued = changed_between_two_scans(vec![0xa5; BLOCK]);
    let scans = issued.trial.scans.as_ref().unwrap();
    let landing = scans.landing.as_ref().expect("a landing");
    assert_eq!((landing.block, landing.stamp), (10, None));
    assert_eq!((issued.trial.word(), issued.clean), (Word::Landing, false));
    let line = "\nLANDING other-keys 0 block=10 stamp=none scans=scan-";
    assert!(issued.said.contains(line), "{}", issued.said);
    let recorded = &issued.record[1]["scans"]["landing"];
    assert_eq!(
        (&recorded["block"], &recorded["stamp"]),
        (&json!(10), &json!(null))
    );
    let result = "\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 ";
    assert!(issued.said.contains(result), "{}", issued.said);
}

/// The figures the bound on a scanning side's history counts, held against this side's own types and code. A
/// scan's row is 64 bytes, so a slot in a vector at twice its rows costs the 128 bytes the bound counts. A kept
/// trial's record is 544 bytes: twice that, with its two vectors' least capacity of four entries, its last
/// image's path at twice 4,096 bytes and its word of 24 bytes, is 9,592 bytes, within the 32,768 a trial counts
/// for. A trial's line of 4,096 rows asks the allocator for no more than 448 bytes a row while its value is
/// built, and for more than 447: the value is built once as a list and once more as the member of the line.
#[test]
fn the_bounds_figures_hold_for_a_row_a_kept_trial_and_a_line() {
    use super::super::session::{ROW_WRITTEN, SLOT_KEPT, TRIAL_AS_SLOTS};
    use crate::instrument::{live_bytes, peak_bytes, reset_peak};
    let row = size_of::<Scan>() as u64;
    assert_eq!((row, 2 * row), (64, SLOT_KEPT));
    let record = size_of::<(u32, Scans)>() as u64;
    let kept = 2 * record + 4 * (row + 8) + 2 * 4_096 + 24;
    assert_eq!((record, kept), (544, 9_592));
    assert!(kept <= TRIAL_AS_SLOTS * SLOT_KEPT);

    const ROWS: u64 = 4_096;
    let scan = |slot| Scan {
        slot: Some(slot),
        start: slot,
        end: slot + 1,
        digest: [7; 32],
    };
    let mut scans = Scans::default();
    scans.scans = (0..ROWS).map(scan).collect();
    let before = live_bytes();
    reset_peak();
    let line = scans.json();
    let peak = peak_bytes().wrapping_sub(before) as u64;
    drop(line);
    // The members of the line beside its rows stay within 4,096 bytes.
    let rows = ROWS * (ROW_WRITTEN - 1)..=ROWS * ROW_WRITTEN + 4_096;
    assert!(
        rows.contains(&peak),
        "a line of {ROWS} rows peaked at {peak} bytes"
    );
}
