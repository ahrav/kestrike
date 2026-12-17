//! The cases without hardware that need a fence: the issuer's trial against a holder's kept write, its scans,
//! its closing scan and its record.

use std::rc::Rc;

use serde_json::json;
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::hex;
use super::super::issue::{close, fence};
use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::scan::{Scan, Scans};
use super::super::session::{Side, pair, take};
use super::super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::super::writer::Class;
use super::{MS, PLAN, Rig, drained, kept, status};
use crate::failover::evidence::{Holding, PREEMPT_ABORTED, RESERVATION_CONFLICT, Registrant};
use crate::host::fencer::Release;
use crate::storage::Operation;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::gate_fixture::Reserving;

/// The issuer's trial `number` over its host double, and the double back where its table ended idle.
fn fenced(
    rig: &Rig,
    issuing: &mut Side<'_>,
    issuer: Reserving,
    number: u32,
) -> (Option<Reserving>, Trial) {
    // SAFETY: the double holds no command at its start, and no case submits through it behind a failed scan. The simulated device writes a read's memory only inside a call of the double or of the rig's controls, and behind the drop of the rig's arenas, on an unwind too, nothing calls either: a case's doubles and the rig's controls are dropped with no call.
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
    // SAFETY: as for `fenced`; `close` scans nothing once a scan failed.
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
    assert!(
        said.contains("\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 record-sha256=")
    );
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
    assert!(
        said.contains("\nRESULT other-keys counted=1 apart=0 landing=0 failure=0 record-sha256=")
    );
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

/// What the issuer's trial 0 left over a table in which the holder holds: the trial, whether its table ended
/// idle, whether its side ended at status 0, what it said, and its record's lines.
struct Issued {
    trial: Trial,
    idle: bool,
    clean: bool,
    said: String,
    record: Vec<serde_json::Value>,
}

/// The issuer's trial over a table in which the holder holds, after `script` set the rig's faults.
fn issued_after(plan: (u64, u64), script: impl FnOnce(&Rig)) -> Issued {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, plan));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    script(&rig);
    let (driver, trial) = fenced(&rig, &mut issuing, issuer, 0);
    issuing.record.trial(&trial);
    let clean = issuing.end();
    Issued {
        trial,
        idle: driver.is_some(),
        clean,
        said: rig.said(),
        record: rig.record("issuer").1,
    }
}

/// A preempt that ends with another status than success, and one that never completes, each read `failure`: no
/// confirming Report and no scan follows, the side ends at a status other than 0, and the table of the preempt
/// that never completed keeps its command for a proven stop.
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
    assert!(failed.idle, "a failed preempt leaves the table idle");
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
    assert!(
        !late.idle && !late.clean,
        "the table still owns the preempt"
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
    assert!(
        said.contains("\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 record-sha256=")
    );
    // Trial 8's region starts past the volume's last byte, so the device refuses the first scan's first read.
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (_, trial) = fenced(&rig, &mut issuing, issuer, 8);
    let scans = trial.scans.as_ref().unwrap();
    let failure = scans.failure.as_deref().expect("the refused read");
    assert!(
        failure.starts_with("a scan failed: Refused { start: 1064960, "),
        "{failure}"
    );
    assert_eq!((trial.word(), scans.scans.len()), (Word::Failure, 0));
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
    assert!(
        said.contains("\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 record-sha256=")
    );
}
