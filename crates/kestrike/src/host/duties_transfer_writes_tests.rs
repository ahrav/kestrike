//! These tests exercise planned exits when the device holds payload writes at request time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{
    AT_BOUNDARY, Answer, Built, FILL_AFTER_RESUME, Request, Requested, Turn, probed, record_of,
    requested_with, restart_request, standby_serves, transfer_request, warm, with_cell,
};
use crate::failover::planned::Deadline;
use crate::failover::report::{ExitStatus, Resume};
use crate::failover::serving::{Cause, Event};
use crate::host::{Exit, Rerun};
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::owner_fixture::reserve_at;
use crate::storage::warm_sim::{object_key, prefix};
use crate::storage::{CacheVersion, CommandToken, DeviceStatus, WorkBudget};

const FIRST: u8 = 90;
const BODY: usize = 40;
const HELD_TURNS: u64 = 40;
const DEADLINE_US: u64 = 20_000;

thread_local! {
    static READY: Cell<bool> = const { Cell::new(false) };
}

fn once_ready(_: bool) -> bool {
    READY.get()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Written,
    Held,
    Failed,
    HeldPastTheAuthority,
}

#[derive(Default)]
struct Watched {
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
        let ready = turn.device.ready(Stage::Execute);
        let candidates = turn.device.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            let [.., operation, _, _, high, mid, low] = candidate.0;
            let unit = u32::from_be_bytes([0, high, mid, low]);
            let payload = operation == 1 && u64::from(unit) >= prefix();
            if payload && !self.held.contains(&token) {
                turn.device.hold(token);
                self.held.push(token);
            }
        }
    }
}

fn exit_beside(
    (writes, end): (u8, End),
    request: Request,
    deadline: Deadline,
    roll: bool,
) -> (Requested, Watched) {
    READY.set(false);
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
            if watched.device.is_none() {
                watched.device = Some(turn.device.clone());
                (FIRST..FIRST + writes).for_each(|n| watched.fill(&mut turn, n));
                assert_eq!(watched.held.len(), usize::from(writes), "premise: held");
                if end == End::Failed {
                    let failed = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
                    turn.device.fault(watched.held[0], failed);
                    watched.release();
                }
            }
            let failed = turn.owner.volume_report().writes_failed > 0;
            READY.set(end != End::Failed || failed && watched.open() == 0);
            return;
        }
        watched.turns += 1;
        let submitted = turn.owner.volume_report().writes_submitted;
        if turn.owner.draining() == Some(crate::net::DrainStage::Mutations) {
            watched.sealed += 1;
            let first = *watched.submitted.get_or_insert(submitted);
            assert_eq!(submitted, first, "a payload write left behind the count");
        }
        if watched.sealed >= HELD_TURNS && watched.open() > 0 {
            if end == End::Written {
                let next = watched.held[usize::from(writes) - watched.open()];
                turn.device.release(next);
                watched.last_end = Some(watched.turns);
            } else if end == End::HeldPastTheAuthority {
                let withdraw = Event::Withdraw(Cause::Unheld);
                turn.owner.authority_event(withdraw, turn.now);
            }
        }
        if super::super::roll_tests::resumed_reason().is_some() {
            watched.release();
        }
    };
    let left = probed(look, || {
        with_cell(&FILL_AFTER_RESUME, end != End::HeldPastTheAuthority, || {
            requested_with(
                (warm(), request, once_ready),
                Answer::Commit,
                Built::BOTH,
                deadline,
                |_| {},
                |slot| {
                    let duties = slot.as_mut().expect("the duties");
                    duties.roll_due |= roll && READY.get();
                },
            )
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
    let (left, watched) = exit_beside((1, End::Written), transfer_request, long(), false);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let last = watched.last_end.expect("premise: the device ended a write");
    assert!(watched.sealed >= HELD_TURNS, "{}", watched.sealed);
    assert_eq!(watched.withdrawal, Some((last, 0)));
    assert_eq!(left.medium_after, Some(0), "no medium command follows");
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_transfer_whose_payload_write_stands_past_the_deadline_resumes_and_serves_on() {
    let deadline = Deadline::new(DEADLINE_US).expect("a nonzero deadline");
    let before = record_of(&warm().0);
    let (left, watched) = exit_beside((1, End::Held), transfer_request, deadline, false);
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
    let (left, watched) = exit_beside(held, transfer_request, deadline, false);
    assert_eq!((watched.withdrawal, left.transfer_entry), (None, None));
    assert_eq!(left.resumed, Some(Resume::Deadline));
    assert!(left.drained && !left.admission_open);
    let kept = (before.owner, before.standby, before.attempts + 1);
    let record = left.record;
    assert_eq!((record.owner, record.standby, record.attempts), kept);
}

#[test]
fn a_tenure_with_a_failed_payload_write_resumes_a_transfer_before_any_drain_and_restarts() {
    let (left, watched) = exit_beside((1, End::Failed), transfer_request, long(), false);
    assert_eq!(watched.withdrawal, None);
    assert_eq!(left.resumed, Some(Resume::Cut));
    assert!(!left.drained, "the request entered no drain stage");
    assert_eq!(left.filled, Some(true), "the tenure publishes a later FILL");
    let (left, watched) = exit_beside((1, End::Failed), restart_request, long(), false);
    assert!(watched.withdrawal.is_some());
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_restart_and_a_roll_withdraw_beside_open_writes_on_the_turn_of_a_quiet_device() {
    for roll in [false, true] {
        let [quiet, beside] = [0, 1].map(|writes| {
            let exit = (writes, End::Held);
            let (left, watched) = exit_beside(exit, restart_request, long(), roll);
            assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "roll {roll}");
            watched.withdrawal.expect("the exit withdrew")
        });
        assert_eq!((quiet.1, beside.1), (0, 1), "roll {roll}: writes open");
        assert_eq!(beside.0, quiet.0, "roll {roll}: turns to the withdrawal");
    }
}

#[test]
fn a_transfer_beside_a_quiet_device_withdraws_on_the_turn_a_restart_does() {
    let [transfer, restart] = [transfer_request as Request, restart_request].map(|request| {
        let (_, watched) = exit_beside((0, End::Held), request, long(), false);
        watched.withdrawal.expect("the exit withdrew")
    });
    assert_eq!(transfer, restart);
}
