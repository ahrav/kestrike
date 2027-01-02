//! The writer's rounds without hardware: what the order of one poll's terminals makes of the fence's meeting,
//! which units a round sets up again, the times a round records, and the budget of a trial's writes.

use std::cell::Cell;

use serde_json::json;

use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::reserve::STEP;
use super::super::session::{hold, pair, take, write_until};
use super::super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::super::writer::{Class, Writer};
use super::{MS, PLAN, Rig, drained, kept, round, status};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::{RefusalReason, SubmitRefusal};

/// A success that stands ahead of the preempt's abort status in one poll is replaced behind the meeting: the
/// meeting counts the aborted write alone, the replacement is no write in flight, and the double serving it
/// reads `landing`. The served block's stamp names the side's form and nonce, the trial, the write and the block.
#[test]
fn a_success_ahead_of_the_refusal_in_one_poll_is_replaced_behind_the_meeting() {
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
    // The success shares its poll with the refusal: it ended ahead of it, and no round said the trial ready.
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, false))
    );
    let flying = writer.writes.iter().filter(|write| write.in_flight);
    let flying: Vec<u64> = flying.map(|write| write.sequence).collect();
    assert_eq!(flying, [1], "the replacement was set up behind the meeting");
    drained(&rig, &mut side, &mut table, &mut writer);
    // Trial 1's region starts nine units into the volume, at block 36.
    let served = writer.served_behind();
    assert_eq!(
        served.map(|write| (write.sequence, write.unit)),
        Some((2, 9))
    );
    let expected = Stamp {
        form: side.form,
        nonce: side.nonce,
        trial: 1,
        sequence: 2,
        block: 36,
    };
    let landed = Stamp::at(&device.device(9 * UNIT as usize, BLOCK), 0);
    assert_eq!(landed, Some(expected));
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Landing);
}

/// A writer of the restart's form sets up no write behind a refused completion: its meeting is the stop of its
/// own controller, and a refusal ahead of that stop is no fence. A success that stands ahead of the refusal in
/// one poll is not replaced, so the device is asked to serve nothing behind the refusal, the trial holds the
/// two writes it started with, and it reads no landing.
#[test]
fn a_restart_forms_writer_sets_up_no_write_behind_a_refused_completion() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(1, side.inputs.region_of(1));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(1, 2);
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[1], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    assert!(
        writer.met.is_some(),
        "the refusal is where the writer stops"
    );
    drained(&rig, &mut side, &mut table, &mut writer);
    let served = writer.served_behind().map(|write| write.sequence);
    let held = (writer.writes.len(), table.report().pending, served);
    trial.writes = Some(writer);
    assert_eq!(
        (held, side.record.trial(&trial)),
        ((2, 0, None), Word::Apart)
    );
}

/// A trial's first success that shares its poll with the first refused completion leaves the meeting not ready,
/// in either order of the two: no round ahead of the meeting's had a success, so the side had said no `READY`
/// ahead of that poll, and the record does not show a write that ended ahead of the fence's start. With the write
/// set up behind the meeting refused in its turn, the trial reads `apart`.
#[test]
fn a_first_success_in_the_poll_of_the_first_refusal_reads_apart_in_either_order() {
    for (first, in_flight) in [(0, 1), (1, 2)] {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let (mut table, arena) = (rig.table(holder, 2), &rig.arenas[0]);
        let device = &rig.pace.devices[0];
        let mut trial = Trial::new(0, side.inputs.region_of(0));
        take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
        let mut writer = side.writer(0, 2);
        writer.start(&mut table, arena, &rig.pace);
        let tokens = device.ready(Stage::Execute);
        device.fault(tokens[1], Fault::Status(status(PREEMPT_ABORTED)));
        // The success stands ahead of the refusal, then behind it.
        device.post(tokens[first]);
        device.post(tokens[1 - first]);
        writer.round(&mut table, arena, &rig.pace).unwrap();
        assert_eq!(
            writer.met.map(|met| (met.in_flight, met.ready)),
            Some((in_flight, false))
        );
        let behind = device.ready(Stage::Execute);
        assert_eq!(behind.len(), 1, "the round replaced the success it took");
        device.fault(behind[0], Fault::Status(status(RESERVATION_CONFLICT)));
        drained(&rig, &mut side, &mut table, &mut writer);
        trial.writes = Some(writer);
        assert_eq!(side.record.trial(&trial), Word::Apart);
        let said = rig.said();
        assert!(
            said.starts_with("TRIAL other-keys 0 apart writes=3 "),
            "{said}"
        );
    }
}

/// A success ahead of a reservation conflict in one poll, at depth two: the conflict answers a write that reached
/// the device behind the fence and the success had ended, so no write was in flight and the trial reads `apart`,
/// which ends the side at status 0. The write set up behind the meeting is refused in its turn: no landing.
#[test]
fn a_success_ahead_of_a_reservation_conflict_in_one_poll_leaves_no_write_in_flight() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 2);
    writer.start(&mut table, arena, &rig.pace);
    round(&rig, &mut writer, &mut table);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[1], Fault::Status(status(RESERVATION_CONFLICT)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((0, true))
    );
    let behind = device.ready(Stage::Execute);
    assert_eq!(behind.len(), 1, "the round replaced the success it took");
    device.fault(behind[0], Fault::Status(status(RESERVATION_CONFLICT)));
    drained(&rig, &mut side, &mut table, &mut writer);
    assert_eq!(writer.served_behind(), None);
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Apart);
    assert!(side.end(), "an apart trial ends the side at status 0");
    let said = rig.said();
    let counts =
        "TRIAL other-keys 0 apart writes=5 not-submitted=0 success=3 failed=2 in-flight=0\n";
    assert!(
        said.starts_with(counts) && !said.contains("LANDING"),
        "{said}"
    );
}

/// A write set up behind the meeting that the device refuses is no landing, and a write in flight at the meeting
/// that the device then serves stays a write in flight: of three units, one write is kept at the device, one ends
/// with success ahead of a reservation conflict in one poll. The served write is no witness, since the fence
/// aborted none, and the trial reads `apart`.
#[test]
fn a_refused_write_behind_the_meeting_is_no_landing_and_a_write_in_flight_stays_one() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 3), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 3);
    writer.start(&mut table, arena, &rig.pace);
    round(&rig, &mut writer, &mut table);
    let tokens = device.ready(Stage::Execute);
    device.hold(tokens[2]);
    device.fault(tokens[1], Fault::Status(status(RESERVATION_CONFLICT)));
    tokens[..2].iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, true))
    );
    let behind = device.ready(Stage::Execute);
    assert_eq!(behind.len(), 1, "the round replaced the success it took");
    device.fault(behind[0], Fault::Status(status(RESERVATION_CONFLICT)));
    device.release(tokens[2]);
    drained(&rig, &mut side, &mut table, &mut writer);
    assert_eq!(writer.served_behind(), None);
    assert_eq!(
        writer.endings().success,
        1,
        "the write in flight was served"
    );
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Apart);
    let counts =
        "TRIAL other-keys 0 apart writes=7 not-submitted=0 success=4 failed=2 in-flight=1\n";
    assert_eq!(rig.said(), counts);
}

/// A write that ended with a reservation conflict is no witness of a counted trial: the device refused it, so it
/// is not shown as accepted. Behind the side's `READY`, both writes in flight end with a reservation conflict in
/// one poll: the first is where the fence meets the writer, the second was in flight then and is the meeting's
/// whole census. With no witness among the writes in flight the trial reads `apart`.
#[test]
fn a_meeting_whose_writes_in_flight_all_end_with_a_reservation_conflict_reads_apart() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 2), &rig.pace.devices[0]);
    let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 2));
    for token in &tokens {
        device.fault(*token, Fault::Status(status(RESERVATION_CONFLICT)));
        device.release(*token);
    }
    round(&rig, &mut writer, &mut table);
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, true))
    );
    assert!(writer.tokens().is_empty(), "every terminal is collected");
    let endings = writer.endings();
    let others = endings.aborted + endings.event + endings.success + endings.other + endings.none;
    assert_eq!((endings.conflict, others), (1, 0));
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Apart);
    let said = rig.said();
    assert!(
        said.starts_with("READY other-keys 0\nTRIAL other-keys 0 apart writes="),
        "{said}"
    );
}

/// One witness among the writes in flight keeps the trial counted, and the meeting holds how each of them ended:
/// of three writes behind the side's `READY`, the first ends with a reservation conflict, where the fence meets
/// the writer, the second with the preempt's abort status and the third with a reservation conflict.
#[test]
fn a_meeting_with_one_aborted_write_among_conflicts_reads_counted_with_its_endings() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 3), &rig.pace.devices[0]);
    let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 3));
    let ends = [RESERVATION_CONFLICT, PREEMPT_ABORTED, RESERVATION_CONFLICT];
    for (token, end) in tokens.iter().zip(ends) {
        device.fault(*token, Fault::Status(status(end)));
        device.release(*token);
    }
    round(&rig, &mut writer, &mut table);
    assert!(writer.tokens().is_empty(), "every terminal is collected");
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Counted);
    assert!(side.end(), "a counted trial ends the side at status 0");
    let (_, lines) = rig.record("holder");
    let met = &lines[1]["writes"]["fence_met"];
    let endings =
        json!({"aborted": 1, "conflict": 1, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (&met["in_flight"], &met["endings"], &met["ready_ahead"]),
        (&json!(2), &endings, &json!(true))
    );
    // The aborted write's row holds its status: the preempt's abort, generic code 0x1b, as the raw status word.
    let rows = lines[1]["writes"]["rows"].as_array().expect("the rows");
    let aborted = format!("{:?}", status(PREEMPT_ABORTED));
    let held = rows.iter().filter(|row| row[5] == json!(aborted)).count();
    assert_eq!((held, aborted.as_str()), (1, "Nvme(54)"));
}

/// A write in flight at the meeting that ended with success is no witness: its end on this clock may lie behind
/// a completion that came ahead of the fence. Of three writes behind the side's `READY`, the first ends with a
/// reservation conflict and the two others with success in one poll; the writes set up behind the meeting are
/// refused in their turn. An abort under another status than the preempt's is no witness either: with the one
/// write in flight ended by an abort for a failed fused command, generic code 0x09, the trial reads `apart`
/// as well, and the meeting counts that write under `other`.
#[test]
fn a_meeting_whose_writes_in_flight_end_with_success_or_another_abort_reads_apart() {
    // The statuses of the writes in flight behind the first, and how many of them end with another status.
    for (ends, other) in [(vec![None, None], 0), (vec![Some(0x09)], 1)] {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let depth = ends.len() + 1;
        let (mut table, device) = (rig.table(holder, depth as u16), &rig.pace.devices[0]);
        let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, depth));
        device.fault(tokens[0], Fault::Status(status(RESERVATION_CONFLICT)));
        for (token, end) in tokens[1..].iter().zip(&ends) {
            if let Some(code) = end {
                device.fault(*token, Fault::Status(status(*code)));
            }
        }
        // The conflict stands first in the poll, so every other write is in flight at the meeting.
        for token in &tokens {
            device.release(*token);
            device.post(*token);
        }
        let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
        rounded.unwrap();
        let met = writer.met.expect("the conflict deposes");
        assert_eq!((met.in_flight, met.ready), (ends.len(), true));
        // The meeting's round replaced each success it took: the device refuses those writes behind the fence.
        for behind in device.ready(Stage::Execute) {
            device.fault(behind, Fault::Status(status(RESERVATION_CONFLICT)));
        }
        drained(&rig, &mut side, &mut table, &mut writer);
        assert_eq!(writer.served_behind(), None);
        let endings = writer.endings();
        assert_eq!(
            (endings.success, endings.other),
            (met.in_flight - other, other)
        );
        assert_eq!(
            endings.aborted + endings.conflict + endings.event + endings.none,
            0
        );
        trial.writes = Some(writer);
        assert_eq!(side.record.trial(&trial), Word::Apart, "{endings:?}");
        assert!(side.end(), "an apart trial ends the side at status 0");
        let (_, lines) = rig.record("holder");
        let held = &lines[1]["writes"]["fence_met"]["endings"];
        assert_eq!(
            (&held["success"], &held["other"]),
            (&json!(endings.success), &json!(other))
        );
    }
}

/// A unit whose write failed with a status that does not depose is set up again by the holder's own rounds, at
/// depth one: the next write ends with success, and a later one meets the fence. A writer with no write in
/// flight and none the table took, as one whose attach granted it no unit, faults at once with that cause, and
/// waits for no deadline.
#[test]
fn a_failed_writes_unit_is_set_up_again_and_a_writer_with_none_in_flight_faults_at_once() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    let (device, mut faults) = (rig.pace.devices[0].clone(), 0);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let Some(&write) = device.ready(Stage::Execute).first() else {
            return;
        };
        // The first write: an LBA out of range. The first write behind the twentieth millisecond: the fence.
        let fault = match faults {
            0 => status(0x80),
            1 if now > 20 * MS => status(PREEMPT_ABORTED),
            _ => return,
        };
        device.fault(write, Fault::Status(fault));
        faults += 1;
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    assert_eq!(trial.fault, None);
    let writer = trial.writes.as_ref().unwrap();
    let classes: Vec<Class> = writer.writes.iter().map(|write| write.class()).collect();
    assert_eq!(classes[..2], [Class::Failed, Class::Success]);
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, true))
    );
    assert_eq!(trial.word(), Word::Counted);

    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 0), pair(2));
    let cause = "no write is in flight and the table took none; the newest write: None";
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (Some(cause), Word::Failure)
    );
    assert!(
        rig.pace.now() < 1_000 * MS,
        "the fault waits for no deadline"
    );
}

/// A writer whose submit the table refused, with no write in flight, tries again a turn later. At depth one the
/// device refuses the trial's first submit once, for a full queue: the writer sets the unit up again a turn
/// behind it, that write is taken, and the trial says `READY`, meets its fence past the twentieth millisecond
/// and reads `counted`. The control's device refuses every submit: the writer tries eight times more, each a
/// turn behind the one before, and the trial fails with the ninth refusal as its newest write.
#[test]
fn a_writer_whose_submit_the_table_refused_tries_again_a_turn_later_eight_times_at_most() {
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    for every in [false, true] {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let mut table = rig.table(holder, 1);
        let (device, mut fenced) = (rig.pace.devices[0].clone(), false);
        device.refuse_next(full);
        *rig.pace.script.borrow_mut() = Box::new(move |now| {
            if every {
                // The queue of scripted refusals is topped up, each refusal with a code of its own: a refusal
                // that finds the queue full is not needed.
                let code = Some((now / MS) as i32);
                let _ = device.try_refuse_next(SubmitRefusal { code, ..full });
            }
            let ready = device.ready(Stage::Execute);
            if let (false, true, Some(&write)) = (fenced, now > 20 * MS, ready.first()) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
                fenced = true;
            }
        });
        let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
        let writer = trial.writes.as_ref().unwrap();
        let classes: Vec<Class> = writer.writes.iter().map(|write| write.class()).collect();
        let turns = writer.writes.windows(2);
        let turns: Vec<u64> = turns
            .map(|pair| pair[1].dispatched - pair[0].dispatched)
            .collect();
        if every {
            assert_eq!(classes, [Class::Unsubmitted; 9]);
            assert_eq!(
                turns, [MS; 8],
                "each try stands a turn behind the one before"
            );
            let fault = trial.fault.as_deref().expect("the last refusal");
            let cause =
                "no write is in flight and the table took none; the newest write: Some((Some(";
            let newest = writer.writes[8].refusal.expect("the ninth refusal");
            assert!(
                fault.starts_with(cause) && fault.contains(&format!("{newest:?}")),
                "{fault}"
            );
            assert_ne!(writer.writes[7].refusal, Some(newest), "told apart");
            assert_eq!((trial.word(), rig.said().as_str()), (Word::Failure, ""));
            continue;
        }
        assert_eq!(trial.fault, None);
        assert_eq!(classes[..2], [Class::Unsubmitted, Class::Success]);
        assert_eq!(
            turns[0], MS,
            "the second try stands a turn behind the refusal"
        );
        assert_eq!(
            writer.met.map(|met| (met.in_flight, met.ready)),
            Some((1, true))
        );
        assert_eq!(trial.word(), Word::Counted);
        assert_eq!(rig.said(), "READY other-keys 0\n");
    }
}

/// The retries are counted on end, and each stands a turn later, also behind a refused refill. At depth one
/// the device takes the trial's writes and ends each with success. Twice it then refuses eight submits on end:
/// the refill in the round that took a terminal, and seven retries. The eighth retry is taken each time, and
/// a later write meets the fence. The trial holds sixteen refused writes, more than the bound of one run of
/// refusals, as two runs of eight in the whole order of its writes. Each retry stands a turn behind the refusal
/// before it, the taken retry behind each run stands a turn behind that run's eighth refusal and ends with
/// success, and the trial reads `counted`.
#[test]
fn a_refused_refill_is_tried_again_a_turn_later_and_a_taken_write_starts_the_count_anew() {
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    let (device, mut fenced) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        if now == 3 * MS || now == 15 * MS {
            (0..8).for_each(|_| device.refuse_next(full));
        }
        let ready = device.ready(Stage::Execute);
        if let (false, true, Some(&write)) = (fenced, now > 30 * MS, ready.first()) {
            device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            fenced = true;
        }
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let writer = trial.writes.as_ref().unwrap();
    // The runs of refused writes in the whole order of the writes: two, each of eight refusals with the retry
    // the table took behind it. Each refusal stands a turn behind the one before, and the taken retry a turn
    // behind the eighth, and the device ends that retry with success.
    let writes = &writer.writes;
    let refused = |at: usize| writes[at].class() == Class::Unsubmitted;
    let begins = |at: &usize| refused(*at) && (*at == 0 || !refused(*at - 1));
    let runs: Vec<usize> = (0..writes.len()).filter(begins).collect();
    let [first, second] = runs.as_slice() else {
        panic!("two runs of refused writes in the order of the writes: {runs:?}");
    };
    for begin in [*first, *second] {
        let taken = begin + 8;
        assert!(
            (begin..taken).all(refused) && !refused(taken),
            "eight refusals on end and the retry the table took, from write {begin}"
        );
        let times: Vec<u64> = writes[begin..=taken]
            .iter()
            .map(|write| write.dispatched)
            .collect();
        let turns: Vec<u64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(
            turns, [MS; 8],
            "each retry, the taken one too, stands a turn behind the write before it: {times:?}"
        );
        assert_eq!(writes[taken].class(), Class::Success);
    }
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (None, Word::Counted)
    );
}

/// A clock whose every reading is one later than the reading before.
struct Counting(Cell<u64>);

impl Pace for Counting {
    fn now(&self) -> u64 {
        self.0.set(self.0.get() + 1);
        self.0.get()
    }

    fn turn(&self) {}
}

/// The times of a round are readings behind its steps. Each write is dispatched at a reading of its own; the
/// terminals of one poll carry the one reading taken behind that poll, later than a reading taken ahead of the
/// round; the meeting's time is that reading; and a write set up behind the meeting is dispatched later still.
#[test]
fn a_round_reads_its_clock_behind_its_poll_and_at_each_dispatch() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    take(&mut side, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let (mut writer, clock) = (side.writer(0, 2), Counting(Cell::new(100)));
    writer.start(&mut table, arena, &clock);
    let dispatched: Vec<u64> = writer.writes.iter().map(|write| write.dispatched).collect();
    assert_eq!(dispatched, [101, 102]);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[0], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    let ahead = clock.now();
    writer.round(&mut table, arena, &clock).unwrap();
    let ends = writer.writes[..2].iter().map(|write| write.end);
    let ends: Vec<Option<u64>> = ends.map(|end| end.map(|(at, _)| at)).collect();
    assert_eq!(ends, [Some(ahead + 1); 2]);
    assert_eq!(writer.met.map(|met| met.at), Some(ahead + 1));
    assert_eq!(writer.writes[2].dispatched, ahead + 2);
}

/// A closed writer sets up no write, and neither does a writer the fence met: a start behind either leaves the
/// writer's list and the table as they were.
#[test]
fn a_closed_writer_and_a_writer_the_fence_met_set_up_no_write() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    take(&mut side, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let mut closed = side.writer(0, 2);
    closed.close();
    closed.start(&mut table, arena, &rig.pace);
    assert_eq!((closed.writes.len(), table.report().pending), (0, 0));
    let mut met = side.writer(0, 1);
    met.start(&mut table, arena, &rig.pace);
    let first = device.ready(Stage::Execute)[0];
    device.fault(first, Fault::Status(status(PREEMPT_ABORTED)));
    round(&rig, &mut met, &mut table);
    assert!(met.met.is_some());
    met.start(&mut table, arena, &rig.pace);
    assert_eq!((met.writes.len(), table.report().pending), (1, 0));
}

/// A writer at its budget sets up no further write and faults with the budget's name: its trial holds every
/// write it set up as a row, each with its terminal collected, and reads `failure`. At depth two, a round that
/// takes both of its writes' terminals at a budget of three sets up the third write and no fourth.
#[test]
fn a_writer_at_its_budget_sets_up_no_further_write() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena) = (rig.table(holder, 1), &rig.arenas[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 1);
    writer.budget = 3;
    writer.start(&mut table, arena, &rig.pace);
    let never = |_: &Writer| false;
    let bound = rig.pace.now() + STEP;
    let spent = write_until(&mut side, &mut writer, (&mut table, arena), never, bound);
    let budget = "the trial's budget of 3 writes is spent".to_owned();
    assert_eq!(spent, Err(budget.clone()));
    drained(&rig, &mut side, &mut table, &mut writer);
    let classes: Vec<Class> = writer.writes.iter().map(|write| write.class()).collect();
    assert_eq!(classes, [Class::Success; 3]);
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Failure);

    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    take(&mut side, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let mut writer = side.writer(0, 2);
    writer.budget = 3;
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    tokens.iter().for_each(|token| device.post(*token));
    let spent = writer.round(&mut table, arena, &rig.pace);
    assert_eq!(spent, Err(budget));
    assert_eq!((writer.writes.len(), writer.tokens().len()), (3, 1));
    drained(&rig, &mut side, &mut table, &mut writer);
}

/// A writer keeps one write in flight on each unit of its trial's region and on no unit behind it, however many
/// writes its table has room for: with room for five writes over a region of four units it sets up four writes,
/// on the region's four units, the four behind the volume's first.
#[test]
fn a_writer_keeps_its_writes_on_the_units_of_its_region_whatever_room_its_table_has() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena) = (rig.table(holder, 5), &rig.arenas[0]);
    take(&mut side, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let mut writer = side.writer(0, 5);
    writer.start(&mut table, arena, &rig.pace);
    let units: Vec<u64> = writer.writes.iter().map(|write| write.unit).collect();
    assert_eq!((units, table.report().pending), (vec![1, 2, 3, 4], 4));
    writer.close();
    drained(&rig, &mut side, &mut table, &mut writer);
}

/// A holder whose first completion is the fence's says no `READY`: its one write ends with the preempt's abort
/// status ahead of any success, so the side's whole output is the trial's `TRIAL` line, and the trial reads
/// `apart`.
#[test]
fn a_holder_whose_first_completion_is_refused_says_no_ready() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    let device = rig.pace.devices[0].clone();
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        for write in device.ready(Stage::Execute) {
            device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
        }
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    assert_eq!(trial.fault, None);
    let writer = trial.writes.as_ref().unwrap();
    let met = writer.met.map(|met| (met.in_flight, met.ready));
    assert_eq!((writer.ready, met), (None, Some((1, false))));
    assert_eq!(side.record.trial(&trial), Word::Apart);
    let counts =
        "TRIAL other-keys 0 apart writes=1 not-submitted=0 success=0 failed=0 in-flight=1\n";
    assert_eq!(rig.said(), counts);
}
