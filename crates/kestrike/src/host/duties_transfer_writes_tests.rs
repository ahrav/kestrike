//! These tests exercise planned exits when the device holds payload writes at request time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::capture::{Pass, Unit};
use super::super::roll_tests::{resumes, starts};
use super::{
    AT_BOUNDARY, Answer, Built, Deliver, FILL_AFTER_RESUME, READS_LESS, Request, Requested,
    SERVES_ON, STOP_AT, Turn, Volume, marks, probed, record_of, requested_with, restart_request,
    standby_serves, transfer_request, walk_a_pass, warm, with_cell,
};
use crate::failover::planned::{Deadline, ExitKind, State, Writes};
use crate::failover::records::ShardRecord;
use crate::failover::report::{ExitStatus, Resume};
use crate::failover::serving::{Cause, Event};
use crate::host::{Exit, Rerun};
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::owner_fixture::reserve_at;
use crate::storage::warm_sim::{WRITE_JOIN, layout, object_key, prefix};
use crate::storage::{CacheVersion, CommandToken, DeviceStatus, WorkBudget};

const FIRST: u8 = 90;
const BODY: usize = 40;
const HELD_TURNS: u64 = 40;
const DEADLINE_US: u64 = 20_000;
const JOIN: u32 = 16_384;
const SERVED_ROUNDS: u64 = 900;
const EIO: Fault = Fault::Status(DeviceStatus::Kernel(-libc::EIO));

thread_local! {
    static READY: Cell<bool> = const { Cell::new(false) };
}

fn once_ready(_: bool) -> bool {
    READY.get()
}

fn never(_: bool) -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Written,
    WrittenAheadOfARun,
    Held,
    Failed,
    FailedUnderTheDrain,
    HeldPastTheAuthority,
}

#[derive(Debug, Clone, Copy)]
enum Ask {
    Request(Request),
    Roll,
    Nothing,
}

const TRANSFER: Ask = Ask::Request(transfer_request);
const RESTART: Ask = Ask::Request(restart_request);

struct Case {
    volume: Volume,
    writes: (u8, End),
    ask: Ask,
    deadline: Deadline,
    built: Built,
}

#[derive(Default)]
struct Watched {
    roll_due: bool,
    first: Option<Writes>,
    device: Option<SimControl>,
    held: Vec<CommandToken>,
    turns: u64,
    sealed: u64,
    submitted: Option<u64>,
    last_end: Option<u64>,
    withdrawal: Option<(u64, usize)>,
}

impl Watched {
    fn open(&self) -> usize {
        let device = self.device.as_ref().expect("the device");
        let held = device.held();
        let stands = |token: &&CommandToken| {
            held.iter()
                .any(|held| held.token == **token && !held.posted)
        };
        self.held.iter().filter(stands).count()
    }

    fn release(&mut self) {
        let device = self.device.as_ref().expect("the device");
        self.held.iter().for_each(|&token| device.release(token));
    }

    fn hold(&mut self, device: &SimControl, units: std::ops::Range<u64>) {
        let ready = device.ready(Stage::Execute);
        let candidates = device.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., operation, _, _, high, mid, low] = candidate.0;
            let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
            if operation == 1 && units.contains(&unit) && !self.held.contains(&token) {
                device.hold(token);
                self.held.push(token);
            }
        }
    }

    fn fill(&mut self, turn: &mut Turn<'_, '_>, n: u8) {
        let storage = turn.owner.storage();
        let fill = reserve_at(storage, &object_key(n), CacheVersion(0), 4, BODY);
        let mut fill = fill.expect("premise: the fill reserves");
        let payload = [&object_key(n)[..4], &[0x5a; BODY][..]].concat();
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let taken = turn.owner.receive_fill(&mut fill, &payload, &mut budget);
        assert_eq!(
            taken.ok(),
            Some(payload.len()),
            "premise: the fill is taken"
        );
        let progress = turn.owner.fill_progress(&fill);
        assert_eq!(
            progress.outstanding_commands, 1,
            "premise: a write or a run"
        );
        if WRITE_JOIN.get() > 0 {
            turn.owner.poll(turn.now);
        }
        self.hold(turn.device, prefix()..u64::MAX);
    }
}

fn own_publication(turn: &mut Turn<'_, '_>) -> bool {
    let session = turn.owner.tenure().get();
    let read = turn.duties.read.as_ref().map(|read| *read.value());
    let named = read.and_then(|record| record.checkpoint);
    let own = named.is_some_and(|named| named.session == session);
    let capture = turn.duties.capture.as_mut().expect("the capture policy");
    let idle = matches!(capture.pass, Pass::Idle);
    if idle && !own {
        (capture.publish_due, capture.start_at) = (true, 0);
    }
    idle && own
}

fn exit_beside(writes: (u8, End), ask: Ask, deadline: Deadline) -> (Requested, Watched) {
    exit_of(Case {
        volume: warm(),
        writes,
        ask,
        deadline,
        built: Built::BOTH,
    })
}

fn exit_of(case: Case) -> (Requested, Watched) {
    let (writes, end) = case.writes;
    let (request, deliver, roll): (Request, Deliver, bool) = match case.ask {
        Ask::Request(request) => (request, once_ready, false),
        Ask::Roll => (restart_request, never, true),
        Ask::Nothing => (restart_request, never, false),
    };
    READY.set(false);
    let joined = end == End::WrittenAheadOfARun;
    let watched = Rc::new(RefCell::new(Watched::default()));
    let (probe, boundary) = (watched.clone(), watched.clone());
    AT_BOUNDARY.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(move || {
            let mut watched = boundary.borrow_mut();
            watched.withdrawal = Some((watched.turns, watched.open()));
            watched.release();
        }));
    });
    let look = move |mut turn: Turn<'_, '_>| {
        let mut watched = probe.borrow_mut();
        if !READY.get() {
            if turn.duties.open() != super::super::Open::Opened {
                return;
            }
            if joined && !own_publication(&mut turn) {
                return;
            }
            if watched.device.is_none() {
                watched.device = Some(turn.device.clone());
                watched.first = Some(turn.owner.tenure_writes());
                (FIRST..FIRST + writes).for_each(|n| watched.fill(&mut turn, n));
                assert_eq!(watched.held.len(), usize::from(writes), "premise: held");
                if joined {
                    let sent = turn.owner.volume_report().writes_submitted;
                    watched.fill(&mut turn, FIRST + writes);
                    let staged = turn.owner.volume_report().writes_submitted;
                    assert_eq!(staged, sent, "premise: a short run waits behind the writes");
                }
                if end == End::Failed {
                    turn.device.fault(watched.held[0], EIO);
                    watched.release();
                }
            }
            let failed = turn.owner.volume_report().writes_failed > 0;
            READY.set(end != End::Failed || failed && watched.open() == 0);
            return;
        }
        watched.turns += 1;
        watched.roll_due = turn.duties.roll_due();
        let submitted = turn.owner.volume_report().writes_submitted;
        if turn.owner.draining() == Some(crate::net::DrainStage::Mutations) {
            watched.sealed += 1;
            let first = *watched.submitted.get_or_insert(submitted);
            assert_eq!(submitted, first, "a payload write left behind the count");
        }
        if watched.sealed >= HELD_TURNS && watched.open() > 0 {
            if matches!(end, End::Written | End::WrittenAheadOfARun) {
                let next = watched.held[usize::from(writes) - watched.open()];
                turn.device.release(next);
                watched.last_end = Some(watched.turns);
            } else if end == End::FailedUnderTheDrain {
                turn.device.fault(watched.held[0], EIO);
                watched.release();
            } else if end == End::HeldPastTheAuthority {
                let withdraw = Event::Withdraw(Cause::Unheld);
                turn.owner.authority_event(withdraw, turn.now);
            }
        }
        if super::super::roll_tests::resumed_reason().is_some() {
            watched.release();
        }
    };
    let served = || {
        with_cell(&FILL_AFTER_RESUME, end != End::HeldPastTheAuthority, || {
            requested_with(
                (case.volume, request, deliver),
                Answer::Commit,
                case.built,
                case.deadline,
                |_| {},
                |slot| {
                    let duties = slot.as_mut().expect("the duties");
                    duties.roll_due |= roll && READY.get();
                },
            )
        })
    };
    let left = probed(look, || {
        with_cell(&WRITE_JOIN, if joined { JOIN } else { 0 }, || {
            with_cell(&READS_LESS, u32::from(joined), served)
        })
    });
    AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
    (left, watched.take())
}

fn long() -> Deadline {
    super::super::roll_tests::deadline()
}

#[test]
fn a_transfer_withdraws_on_the_turn_behind_the_end_of_its_last_payload_write() {
    let (left, watched) = exit_beside((1, End::Written), TRANSFER, long());
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let last = watched.last_end.expect("premise: the device ended a write");
    assert!(watched.sealed >= HELD_TURNS, "{}", watched.sealed);
    assert_eq!(watched.withdrawal, Some((last, 0)));
    assert_eq!(left.medium_after, Some(0), "no medium command follows");
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_payload_run_staged_behind_two_writes_leaves_in_no_turn_behind_the_count_of_a_transfer() {
    let ahead = (2, End::WrittenAheadOfARun);
    let (left, watched) = exit_beside(ahead, TRANSFER, long());
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let last = watched.last_end.expect("premise: the device ended a write");
    assert!(watched.sealed > HELD_TURNS, "{}", watched.sealed);
    assert_eq!(watched.withdrawal, Some((last, 0)));
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_transfer_whose_payload_write_stands_past_the_deadline_resumes_and_serves_on() {
    let deadline = Deadline::new(DEADLINE_US).expect("a nonzero deadline");
    let before = record_of(&warm().0);
    let (left, watched) = exit_beside((1, End::Held), TRANSFER, deadline);
    assert_eq!(watched.withdrawal, None);
    assert_eq!(left.resumed, Some(Resume::Deadline));
    assert!(left.drained && left.admission_open);
    assert_eq!(left.filled, Some(true), "the tenure publishes a later FILL");
    let kept = (before.owner, before.standby, before.attempts + 1);
    let record = left.record;
    assert_eq!((record.owner, record.standby, record.attempts), kept);
}

#[test]
fn a_tenure_whose_authority_ends_beside_an_open_write_writes_no_transfer_and_stays_shut() {
    let deadline = Deadline::new(DEADLINE_US).expect("a nonzero deadline");
    let before = record_of(&warm().0);
    let held = (1, End::HeldPastTheAuthority);
    drop(marks());
    let (left, watched) = exit_beside(held, TRANSFER, deadline);
    assert_eq!((watched.withdrawal, left.transfer_entry), (None, None));
    assert_eq!(
        left.resumed,
        Some(Resume::Deadline),
        "the machine passed its deadline"
    );
    let reported: Vec<ExitStatus> = marks().into_iter().map(|(_, status)| status).collect();
    assert_eq!(
        reported,
        [
            ExitStatus::Received,
            ExitStatus::Draining,
            ExitStatus::Withdrawn,
            ExitStatus::Waiting
        ]
    );
    assert_eq!(left.status, Some(ExitStatus::Waiting));
    assert!(left.drained && !left.admission_open);
    let kept = (before.owner, before.standby, before.attempts + 1);
    let record = left.record;
    assert_eq!((record.owner, record.standby, record.attempts), kept);
}

#[test]
fn a_tenure_with_a_failed_payload_write_resumes_a_transfer_before_any_drain_and_restarts() {
    let (left, watched) = exit_beside((1, End::Failed), TRANSFER, long());
    assert_eq!(watched.withdrawal, None);
    assert_eq!(left.resumed, Some(Resume::Cut));
    assert!(!left.drained, "the request entered no drain stage");
    assert_eq!(left.filled, Some(true), "the tenure publishes a later FILL");
    let (left, watched) = exit_beside((1, End::Failed), RESTART, long());
    assert!(watched.withdrawal.is_some());
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_payload_write_that_fails_under_the_drain_of_a_transfer_resumes_the_tenure_there() {
    let failed = (1, End::FailedUnderTheDrain);
    let (left, watched) = exit_beside(failed, TRANSFER, long());
    assert_eq!((watched.sealed, watched.withdrawal), (HELD_TURNS, None));
    assert!(watched.roll_due);
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Cut)));
    assert!(left.drained && left.admission_open);
    assert_eq!(left.filled, Some(true), "the tenure publishes a later FILL");
}

#[test]
fn a_transfer_asked_of_a_strayed_tenure_restarts_its_owner_once_and_the_next_tenure_transfers() {
    let before = record_of(&warm().0);
    let (left, watched) = with_cell(&SERVES_ON, true, || {
        exit_beside((1, End::Failed), TRANSFER, long())
    });
    assert!(watched.roll_due);
    assert_eq!((left.resumed, resumes()), (Some(Resume::Cut), 1));
    assert_eq!(left.started, Some(ExitKind::Roll { publish: true }));
    assert_eq!(starts(), 2, "the request's machine and one roll");
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(left.filled, Some(true), "the tenure served on to its roll");
    let named = |record: &ShardRecord| (record.owner, record.standby);
    assert_eq!(named(&left.record), named(&before));

    let next = |writes, ask| Case {
        volume: left.volume.clone(),
        writes,
        ask,
        deadline: long(),
        built: Built::BOTH,
    };
    let (second, watched) = with_cell(&STOP_AT, Some(SERVED_ROUNDS), || {
        exit_of(next((1, End::Failed), Ask::Nothing))
    });
    assert_eq!(watched.first, Some(Writes::Ended), "no stray is inherited");
    assert_eq!((second.exit, starts()), (Exit::Stopped, 0));
    assert!(!watched.roll_due, "a stray alone asks for no roll");
    let (third, _) = exit_of(next((0, End::Held), TRANSFER));
    assert_eq!(third.status, Some(ExitStatus::Exited));
}

#[test]
fn a_strayed_tenure_with_no_roll_cap_serves_on_behind_the_resume_of_its_transfer() {
    let case = Case {
        volume: warm(),
        writes: (1, End::Failed),
        ask: TRANSFER,
        deadline: long(),
        built: Built {
            rolling: false,
            ..Built::BOTH
        },
    };
    let stop = Some(SERVED_ROUNDS);
    let (left, watched) = with_cell(&SERVES_ON, true, || {
        with_cell(&STOP_AT, stop, || exit_of(case))
    });
    assert!(watched.roll_due);
    assert_eq!((left.exit, starts()), (Exit::Stopped, 1));
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Cut)));
    assert_eq!((left.admission_open, left.filled), (true, Some(true)));
}

#[test]
fn a_transfer_over_a_running_pass_publishes_it_and_withdraws_behind_the_end_of_its_unit_write() {
    READY.set(false);
    let watched = Rc::new(RefCell::new(Watched::default()));
    let pass = Rc::new(Cell::new(None));
    let (probe, boundary, counted) = (watched.clone(), watched.clone(), pass.clone());
    AT_BOUNDARY.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(move || {
            let mut watched = boundary.borrow_mut();
            watched.withdrawal = Some((watched.turns, watched.open()));
            watched.release();
        }));
    });
    let look = move |turn: Turn<'_, '_>| {
        let mut watched = probe.borrow_mut();
        if !READY.get() {
            let capture = turn.duties.capture.as_ref().expect("the capture policy");
            let Pass::Writing {
                counter,
                staged,
                unit: Unit::Written(at),
                ..
            } = &capture.pass
            else {
                return;
            };
            let unit = layout()
                .prefix_unit(staged.slot(), *at)
                .expect("a unit of the slot");
            counted.set(Some(*counter));
            watched.device = Some(turn.device.clone());
            turn.owner.poll(turn.now);
            watched.hold(turn.device, unit..unit + 1);
            assert_eq!(watched.held.len(), 1, "premise: the pass's write is held");
            READY.set(true);
            return;
        }
        watched.turns += 1;
        let state = turn.duties.planned_state();
        watched.sealed += u64::from(state == Some(State::FillsStopped));
        if watched.sealed == HELD_TURNS && watched.open() > 0 {
            watched.release();
            watched.last_end = Some(watched.turns);
        }
        if watched.open() > 0 {
            assert!(
                matches!(state, None | Some(State::FillsStopped)),
                "{state:?}"
            );
        }
    };
    let left = probed(look, || {
        requested_with(
            (warm(), transfer_request, once_ready),
            Answer::Commit,
            Built::BOTH,
            long(),
            |_| {},
            |slot| walk_a_pass(slot.as_mut().expect("the duties")),
        )
    });
    AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
    let watched = watched.take();
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let last = watched
        .last_end
        .expect("premise: the device ended the write");
    let (withdrew, open) = watched.withdrawal.expect("the transfer withdrew");
    assert!(last < withdrew && open == 0, "{last} {withdrew} {open}");
    let named = left.record.checkpoint.expect("a checkpoint");
    assert_eq!(Some(named.capture), pass.get(), "the pass under way");
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_restart_and_a_roll_withdraw_beside_open_writes_on_the_turn_of_a_quiet_device() {
    for (ask, kind) in [
        (RESTART, ExitKind::Restart),
        (Ask::Roll, ExitKind::Roll { publish: true }),
    ] {
        let [quiet, beside] = [0, 1].map(|writes| {
            let exit = (writes, End::Held);
            let (left, watched) = exit_beside(exit, ask, long());
            assert_eq!(left.started, Some(kind));
            let asked = matches!(ask, Ask::Request(_));
            assert_eq!(left.received_at.is_some(), asked, "{kind:?}: a request");
            assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{kind:?}");
            watched.withdrawal.expect("the exit withdrew")
        });
        assert_eq!((quiet.1, beside.1), (0, 1), "{kind:?}: writes open");
        assert_eq!(beside.0, quiet.0, "{kind:?}: turns to the withdrawal");
    }
}

#[test]
fn a_transfer_beside_a_quiet_device_withdraws_on_the_turn_a_restart_does() {
    let [transfer, restart] = [TRANSFER, RESTART].map(|ask| {
        let (_, watched) = exit_beside((0, End::Held), ask, long());
        watched.withdrawal.expect("the exit withdrew")
    });
    assert_eq!(transfer, restart);
}

/// The step of a turn clock that gave no reading, one millisecond.
const FAILED_STEP_US: u64 = 1_000;

/// An answer of the turn clock that is no reading ends a wait (STEP-READING). A transfer drains here with a payload
/// write open, and the roll's step of one turn is answered a step of a clock that gave no reading, whose value has
/// reached the transfer's deadline: the transfer resumes `deadline` on that turn, writes no transfer and serves on,
/// as it does on a reading. That holds where the turn's sample read at the deadline and where the sample stands
/// ahead of it and the step's value alone has reached it. An owner that handed its machine no step would leave the
/// transfer draining on that turn, and one that judged the step on the turn's sample would resume in the first
/// history alone.
#[test]
fn a_transfer_with_a_write_open_resumes_deadline_on_a_turn_whose_step_s_value_has_reached_it_with_no_reading()
 {
    let deadline = Deadline::new(DEADLINE_US).expect("a nonzero deadline");
    for ahead_us in [0, DEADLINE_US / 5] {
        let before = record_of(&warm().0);
        let stepped = Rc::new(Cell::new(None));
        let first = stepped.clone();
        let steps = move |_: &super::TestDuties<'_>, received: Option<u64>, now: u64| {
            let due = received? + DEADLINE_US;
            let value = match ahead_us {
                0 => now + FAILED_STEP_US,
                ahead_us => now + ahead_us,
            };
            if first.get().is_some() || now + ahead_us < due {
                return None;
            }
            first.set(Some((now, due)));
            Some(value)
        };
        let (left, watched) =
            super::stepping(steps, || exit_beside((1, End::Held), TRANSFER, deadline));
        let (sampled, due) = stepped.get().expect("a turn got no reading");
        assert_eq!(sampled < due, ahead_us > 0, "the premise: {sampled} {due}");
        assert_eq!(watched.withdrawal, None);
        assert_eq!(
            (left.resumed, left.resumed_at),
            (Some(Resume::Deadline), Some(sampled)),
            "the transfer resumes on the turn whose step's value reached its deadline at {due}"
        );
        assert!(left.drained && left.admission_open);
        assert_eq!(left.filled, Some(true), "the tenure publishes a later FILL");
        let kept = (before.owner, before.standby, before.attempts + 1);
        let record = left.record;
        assert_eq!((record.owner, record.standby, record.attempts), kept);
    }
}

/// An answer of the turn clock that is no reading starts no act (STEP-READING). The control's transfer leaves the
/// stage in which its fills are stopped within a count of turns. The same transfer, answered a step inside its
/// deadline on more turns than that from the start of that stage, takes no input on them: each of those turns
/// finds the machine where the one before left it, and a turn whose clock reads finds it there too. The transfer
/// then goes on as the control's does: its payload write stands open to the deadline, and it resumes `deadline`
/// and serves on. An owner that took a step for a reading would leave the stage inside those turns.
#[test]
fn a_running_transfer_takes_no_input_on_turns_whose_clock_gives_no_reading_inside_its_deadline() {
    let deadline = Deadline::new(DEADLINE_US).expect("a nonzero deadline");
    let stopped_for = |unread: u32| {
        let turns = Rc::new(Cell::new((0_u32, 0_u32)));
        let seen = turns.clone();
        let steps = move |duties: &super::TestDuties<'_>, _: Option<u64>, now: u64| {
            if duties.planned_state() != Some(State::FillsStopped) {
                return None;
            }
            let (began, stepped) = seen.get();
            let stepping = stepped < unread;
            seen.set((began + 1, stepped + u32::from(stepping)));
            stepping.then_some(now + FAILED_STEP_US)
        };
        let (left, watched) =
            super::stepping(steps, || exit_beside((1, End::Held), TRANSFER, deadline));
        assert_eq!(watched.withdrawal, None);
        assert_eq!(left.resumed, Some(Resume::Deadline));
        assert!(left.drained && left.admission_open);
        turns.get()
    };
    let (control, _) = stopped_for(0);
    assert!(control > 0, "the control's fills stopped");
    let unread = control + 4;
    let (began, stepped) = stopped_for(unread);
    assert_eq!(
        stepped, unread,
        "each turn with no reading found the machine with its fills stopped, past the {control} turns of the \
         control"
    );
    assert!(
        began > unread,
        "a turn whose clock reads found it there too: {began}"
    );
}

/// A running exit whose writes are all acknowledged withdraws on a reading alone (STEP-READING). The control's
/// transfer, beside a quiet device, withdraws on one turn. The same turn, answered a step inside the transfer's
/// deadline, withdraws nothing, and the turn behind it, whose clock reads, withdraws and transfers as the control
/// does. An owner that took the step for a reading would withdraw on it.
#[test]
fn a_transfer_whose_writes_ended_withdraws_on_no_turn_without_a_reading_and_on_the_next_reading() {
    let withdrew = |unread: Option<u64>| {
        let mut turn = 0;
        let steps = move |_: &super::TestDuties<'_>, _: Option<u64>, now: u64| {
            if !READY.get() {
                return None;
            }
            turn += 1;
            (Some(turn - 1) == unread).then_some(now + FAILED_STEP_US)
        };
        let (left, watched) =
            super::stepping(steps, || exit_beside((0, End::Held), TRANSFER, long()));
        assert_eq!(left.exit, Exit::Stopped);
        assert_eq!(left.status, Some(ExitStatus::Exited));
        watched.withdrawal.expect("the transfer withdrew")
    };
    let (control, open) = withdrew(None);
    assert_eq!(open, 0, "the premise: no write is open");
    assert_eq!(
        withdrew(Some(control)),
        (control + 1, 0),
        "the turn that withdraws the control, with no reading, and the turn behind it"
    );
}
