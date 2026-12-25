use std::cell::Cell;
use std::rc::Rc;

use super::{
    Answer, Built, CLOCK_READS, Deliver, FILL_AFTER_RESUME, Request, Requested, STOP_AT,
    TestDuties, Turn, at_open, bindings, key, probed, record_of, requested_with, restart_request,
    sealed, transfer_request, warm, with_cell,
};
use crate::failover::planned::{Binding, ExitKind, Kind, PlannedRequest, Sequence, encode};
use crate::failover::records::ShardRecord;
use crate::failover::report::{ExitOperation, ExitStatus, Restart, Resume};
use crate::host::{Exit, Rerun};
use crate::storage::next_start_fixture::{Composition, sized};
use crate::storage::volume_fixture::{BUFFER, specs_with};
use crate::storage::{
    AttachError, NextStart, PlanMember, PlanShort, RegisterError, ShapeMember, ShapeRefusal,
    StartRefusal,
};

thread_local! {
    /// `NOW` holds the turn time the probe last saw and `CHECKS` the value of `NOW` at each `next_start` call.
    static NOW: Cell<u64> = const { Cell::new(0) };
    static CHECKS: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Next {
    all: Vec<Composition>,
    at: Rc<Cell<usize>>,
}

impl crate::host::duties::Composes for Next {
    fn next_start(&self) -> NextStart<'_> {
        CHECKS.with(|checks| checks.borrow_mut().push(NOW.get()));
        self.all[self.at.get()].start()
    }
}

fn hosted() -> Composition {
    Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
        .changed(|composition| composition.limits = Some(crate::storage::gate_fixture::limits()))
}

fn refusing() -> Composition {
    hosted().changed(|composition| composition.storage.volume.read_commands = 8)
}

const READ_COMMANDS: StartRefusal = StartRefusal::Attach(AttachError::ReadCommandsOutOfRange {
    read_commands: 8,
    depth: 8,
});

#[derive(Default)]
struct Kept {
    refused: Cell<Option<StartRefusal>>,
    drained: Cell<bool>,
    begun: Cell<Option<u32>>,
}

fn composed(
    request: Request,
    compositions: Vec<Composition>,
    at: &Rc<Cell<usize>>,
    each: impl FnMut(&mut Option<TestDuties<'_>>),
) -> (Requested, Rc<Kept>) {
    composed_with((request, at_open), compositions, at, |_| {}, each)
}

fn composed_with(
    (request, deliver): (Request, Deliver),
    compositions: Vec<Composition>,
    at: &Rc<Cell<usize>>,
    setup: impl FnOnce(&mut TestDuties<'_>),
    each: impl FnMut(&mut Option<TestDuties<'_>>),
) -> (Requested, Rc<Kept>) {
    let kept = Rc::new(Kept::default());
    crate::net::owner_drain_tests::reset_drains();
    let (probe, next) = (Rc::clone(&kept), Rc::clone(at));
    let left = probed(
        move |turn: Turn<'_, '_>| {
            NOW.set(turn.now);
            if let Some(refused) = turn.duties.start_refused() {
                probe.refused.set(Some(refused));
                let begun = crate::net::owner_drain_tests::drains_begun();
                probe.begun.set(probe.begun.get().or(Some(begun)));
            }
            probe
                .drained
                .set(probe.drained.get() || turn.owner.draining().is_some());
        },
        || {
            requested_with(
                (warm(), request, deliver),
                Answer::Commit,
                Built::BOTH,
                super::super::roll_tests::deadline(),
                |slot| {
                    let duties = slot.as_mut().expect("the harness keeps its duties");
                    duties.set_composing(Box::new(Next {
                        all: compositions,
                        at: next,
                    }));
                    setup(duties);
                },
                each,
            )
        },
    );
    (left, kept)
}

type Named = (
    crate::failover::records::Host,
    Option<crate::failover::records::Host>,
    u32,
);

fn tenure_of(record: &ShardRecord) -> Named {
    (record.owner, record.standby, record.attempts)
}

#[test]
fn a_requested_restart_whose_next_composition_is_admitted_restarts_once() {
    let before = record_of(&warm().0);
    let (left, kept) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(left.started, Some(ExitKind::Restart));
    assert_eq!(left.status, Some(ExitStatus::Restarting(Restart::Planned)));
    assert_eq!(kept.refused.get(), None);
    assert_eq!(left.record.attempts, before.attempts + 1);
}

fn never(_: bool) -> bool {
    false
}

fn unrequested() -> Requested {
    with_cell(&STOP_AT, Some(600), || {
        requested_with(
            (warm(), restart_request, never),
            Answer::Commit,
            Built::BOTH,
            super::super::roll_tests::deadline(),
            |_| {},
            |_| {},
        )
    })
}

#[test]
fn a_requested_restart_whose_next_composition_is_refused_resumes_before_any_drain() {
    let control = unrequested();
    assert_eq!(control.exit, Exit::Stopped);
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed(restart_request, vec![refusing()], &Rc::default(), |_| {})
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(kept.refused.get(), Some(READ_COMMANDS));
    assert_eq!(READ_COMMANDS.stage(), "attach");
    assert_eq!(left.resumed, Some(Resume::Store));
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!((left.commands_after, left.medium_after), (None, None));
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
    let kept_record = (
        left.record.checkpoint,
        left.record.cut,
        &left.record.ancestry,
    );
    let control_record = (
        control.record.checkpoint,
        control.record.cut,
        &control.record.ancestry,
    );
    assert_eq!(kept_record, control_record);
}

#[test]
fn an_admission_on_a_serving_owner_issues_no_command_and_no_store_request() {
    let (passes, refuses) = (hosted(), refusing());
    let checked = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&checked);
    let left = probed(
        move |turn: Turn<'_, '_>| {
            let Some(record) = turn.duties.read.as_ref().map(|read| *read.value()) else {
                return;
            };
            if turn.duties.open() != super::super::Open::Opened {
                return;
            }
            let read = |turn: &Turn<'_, '_>| {
                (
                    turn.device.driver_calls(),
                    turn.device.logged(),
                    crate::host::fencer_tests::commands(turn.registry).len(),
                    turn.registry.borrow().medium,
                    turn.store.0.borrow().asked(),
                    turn.owner.storage().engine_used(),
                )
            };
            let before = read(&turn);
            assert_eq!(turn.owner.admit_restart(&passes.start(), &record), Ok(()));
            let refused = turn.owner.admit_restart(&refuses.start(), &record);
            assert_eq!(refused, Err(READ_COMMANDS));
            assert_eq!(read(&turn), before);
            counted.set(counted.get() + 1);
        },
        unrequested,
    );
    assert!(checked.get() > 100, "{} admissions ran", checked.get());
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(tenure_of(&left.record), tenure_of(&unrequested().record));
}

#[test]
fn a_composition_changed_between_the_check_and_the_stop_resumes_the_restart_at_the_withdrawal() {
    let control = unrequested();
    let at = Rc::new(Cell::new(0));
    let switch = Rc::clone(&at);
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed(
            restart_request,
            vec![hosted(), refusing()],
            &at,
            move |slot| {
                let duties = slot.as_ref().expect("the harness keeps its duties");
                if duties.planned_state() == Some(crate::failover::planned::State::Sealed) {
                    switch.set(1);
                }
            },
        )
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(
        at.get(),
        1,
        "the restart reached its seal under the first composition"
    );
    assert!(
        left.drained,
        "the first admission passed and the restart drained"
    );
    assert!(
        kept.begun.get().is_some_and(|begun| begun >= 1),
        "the drain the restart began ahead of the refusal"
    );
    assert_eq!(kept.refused.get(), Some(READ_COMMANDS));
    assert_eq!(left.resumed, Some(Resume::Store));
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert_eq!(left.exit, Exit::Stopped);
    assert!(left.admission_open, "admission reopened in place");
    assert!(left.session_kept, "the client's session");
    assert_eq!(left.filled, Some(true), "a FILL behind the resume");
    assert_eq!((left.commands_after, left.medium_after), (None, None));
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

#[test]
fn a_refused_bound_roll_checks_again_a_view_period_apart_and_starts_in_the_same_tenure_once_admitted()
 {
    let due = |duties: &mut TestDuties<'_>| duties.roll_due = true;
    CHECKS.with(|checks| checks.borrow_mut().clear());
    let at = Rc::new(Cell::new(0));
    let switch = Rc::clone(&at);
    let refused = Rc::new(Cell::new(0_usize));
    let counted = Rc::clone(&refused);
    let (left, kept) = composed_with(
        (restart_request, never),
        vec![refusing(), hosted()],
        &at,
        due,
        move |_| {
            let checks = CHECKS.with(|checks| checks.borrow().len());
            if checks >= 3 && switch.get() == 0 {
                counted.set(checks);
                switch.set(1);
            }
        },
    );
    let checks = CHECKS.with(|checks| checks.borrow().clone());
    let refused = refused.get();
    assert!(refused >= 3, "{checks:?}");
    let view = super::super::tests::TEST_VIEW_US;
    for pair in checks[..refused].windows(2) {
        assert!(pair[1] - pair[0] >= view, "{checks:?}");
    }
    assert_eq!(kept.refused.get(), Some(READ_COMMANDS));
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_composition_whose_own_code_unwinds_refuses_the_restart_and_the_tenure_serves_on() {
    let control = unrequested();
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed(restart_request, Vec::new(), &Rc::default(), |_| {})
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(kept.refused.get(), Some(StartRefusal::Unwound));
    assert_eq!(left.resumed, Some(Resume::Store));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
    let kept_record = (
        left.record.checkpoint,
        left.record.cut,
        &left.record.ancestry,
    );
    let control_record = (
        control.record.checkpoint,
        control.record.cut,
        &control.record.ancestry,
    );
    assert_eq!(kept_record, control_record);
}

#[test]
fn a_transfer_runs_no_admission_of_the_source_s_next_composition() {
    let (left, kept) = composed(transfer_request, vec![refusing()], &Rc::default(), |_| {});
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(kept.refused.get(), None);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.status, Some(ExitStatus::Exited));
    assert_eq!(Some(left.record.owner), record_of(&warm().0).standby);
}

type Change = fn(&mut Composition);

#[test]
fn a_requested_restart_under_a_plan_below_the_serving_plan_is_refused_before_any_drain() {
    let control = unrequested();
    let below: [(Change, PlanShort); 3] = [
        (
            |composition| {
                sized(composition, 65, 63);
                composition.shards = vec![32, 31];
            },
            PlanShort {
                member: PlanMember::Slots,
                serving: 64,
                next: 63,
            },
        ),
        (
            |composition| sized(composition, 64, 64),
            PlanShort {
                member: PlanMember::PayloadUnits,
                serving: 65,
                next: 64,
            },
        ),
        (
            |composition| composition.storage.volume.reserve_units = 2,
            PlanShort {
                member: PlanMember::Reserve,
                serving: 1,
                next: 2,
            },
        ),
    ];
    for (change, short) in below {
        let next = vec![hosted().changed(change)];
        let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
            composed(restart_request, next, &Rc::default(), |_| {})
        });
        assert_eq!(bindings(), [Binding::Accept], "{short:?}");
        assert_eq!(kept.refused.get(), Some(StartRefusal::Plan(short)));
        assert_eq!(StartRefusal::Plan(short).stage(), "plan");
        assert_eq!(left.resumed, Some(Resume::Store), "{short:?}");
        assert!(
            !left.drained && !kept.drained.get(),
            "{short:?}: a drain stage"
        );
        assert!(left.admission_open && left.session_kept, "{short:?}");
        assert_eq!(left.filled, Some(true), "{short:?}");
        assert_eq!(left.exit, Exit::Stopped, "{short:?}");
        assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
        assert_eq!(left.record.checkpoint, control.record.checkpoint);
        assert_eq!(left.record.cut, control.record.cut, "{short:?}");
    }
}

#[test]
fn a_next_composition_with_no_reader_record_for_the_owner_is_refused_before_any_drain() {
    let next = vec![hosted().changed(|composition| composition.storage.reader_limit = 0)];
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed(restart_request, next, &Rc::default(), |_| {})
    });
    let refused = StartRefusal::Register(RegisterError::ReaderLimit);
    assert_eq!(kept.refused.get(), Some(refused));
    assert_eq!(refused.stage(), "register");
    assert_eq!(left.resumed, Some(Resume::Store));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
}

#[test]
fn a_next_composition_that_departs_from_the_host_gate_s_shape_is_refused_before_any_drain() {
    let shaped = |duties: &mut TestDuties<'_>| {
        duties.shaped = crate::host::HostGate::serving().shaped();
    };
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed_with(
            (restart_request, at_open),
            vec![hosted()],
            &Rc::default(),
            shaped,
            |_| {},
        )
    });
    let chunk = hosted().storage.volume.record.chunk_len;
    let granted = crate::storage::AttachShape::select(BUFFER, chunk)
        .expect("a grant whose buffer holds the chunk");
    let refused = StartRefusal::Shape(ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: hosted().storage.volume.read_ops,
        shape: granted.read_ops,
    });
    assert_eq!(kept.refused.get(), Some(refused));
    assert_eq!(refused.stage(), "attach");
    assert_eq!(left.resumed, Some(Resume::Store));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.exit, Exit::Stopped);
}

#[test]
fn a_bound_roll_starts_only_under_a_composition_its_admission_passes() {
    let due = |duties: &mut TestDuties<'_>| duties.roll_due = true;
    let (left, kept) = with_cell(&STOP_AT, Some(600), || {
        composed_with(
            (restart_request, never),
            vec![refusing()],
            &Rc::default(),
            due,
            |_| {},
        )
    });
    assert_eq!(kept.refused.get(), Some(READ_COMMANDS));
    assert_eq!((left.started, left.resumed), (None, None));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert_eq!(left.exit, Exit::Stopped);
    let (left, kept) = composed_with(
        (restart_request, never),
        vec![hosted()],
        &Rc::default(),
        due,
        |_| {},
    );
    assert_eq!(kept.refused.get(), None);
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

/// The probe samples the first turn that publishes a FILL after the refused restart resumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Marked {
    status: Option<ExitStatus>,
    refused: Option<StartRefusal>,
    drained: bool,
    session_kept: bool,
    record: Named,
    /// `gets[0]` records the GET counters when the probe first observes the resume; `gets[1]` records their
    /// increases through the sampled FILL.
    gets: [(u64, u64); 2],
}

#[derive(Default)]
struct History {
    session: Cell<Option<u64>>,
    at_resume: Cell<Option<(u64, u64)>>,
    drained: Cell<bool>,
    begun: Cell<Option<u32>>,
    marked: Cell<Option<Marked>>,
    starts: Cell<u32>,
}

fn request(record: &ShardRecord, operation: u8, counter: u32) -> Vec<u8> {
    let request = PlannedRequest {
        kind: Kind::Restart,
        operation: ExitOperation::new([operation; 16]).expect("a nonzero operation"),
        sequence: Sequence::of(1, counter),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
        owner: record.owner,
        deadline_us: std::num::NonZeroU32::MAX,
    };
    encode(&request, &key()).to_vec()
}

thread_local! {
    static HITS: Cell<u64> = const { Cell::new(0) };
}

fn after_four_hits(_: bool) -> bool {
    HITS.with(Cell::get) >= 4
}

fn refused_then_restarted() -> (Requested, Rc<History>) {
    let history = Rc::new(History::default());
    let (probe, at) = (Rc::clone(&history), Rc::new(Cell::new(0)));
    let (next, switch) = (Rc::clone(&at), Rc::clone(&at));
    HITS.with(|hits| hits.set(0));
    let left = probed(
        move |turn: Turn<'_, '_>| {
            HITS.with(|hits| hits.set(turn.gets.0));
            if probe.marked.get().is_some() {
                return;
            }
            let session = turn.owner.session_epoch(crate::net::PeerId(0));
            let bound = super::BOUND.with(|cell| cell.borrow().len());
            if probe.session.get().is_none() && bound > 0 {
                probe.session.set(session);
            }
            probe
                .drained
                .set(probe.drained.get() || turn.owner.draining().is_some());
            let resumed = super::super::roll_tests::resumed_reason().is_some();
            if resumed && probe.at_resume.get().is_none() {
                probe.at_resume.set(Some(turn.gets));
            }
            let (Some(before), Some(true)) = (probe.at_resume.get(), turn.filled) else {
                return;
            };
            let entry = turn.owner.report_entry(turn.now, &turn.duties.observed());
            probe.marked.set(Some(Marked {
                status: entry.and_then(|entry| entry.exit).map(|exit| exit.status),
                refused: turn.duties.start_refused(),
                drained: probe.drained.get(),
                session_kept: session.is_some() && session == probe.session.get(),
                record: tenure_of(&record_of(turn.store)),
                gets: [before, (turn.gets.0 - before.0, turn.gets.1 - before.1)],
            }));
            probe.starts.set(super::super::roll_tests::starts());
            let record = *turn
                .duties
                .read
                .as_ref()
                .expect("the opened tenure's read")
                .value();
            switch.set(1);
            for (operation, counter) in [(1, 1), (9, 1), (10, 0), (2, 2)] {
                turn.duties.deliver(&request(&record, operation, counter));
            }
            super::super::roll_tests::reset();
        },
        || {
            with_cell(&FILL_AFTER_RESUME, true, || {
                requested_with(
                    (warm(), restart_request, after_four_hits),
                    Answer::Commit,
                    Built::BOTH,
                    super::super::roll_tests::deadline(),
                    |slot| {
                        let duties = slot.as_mut().expect("the harness keeps its duties");
                        duties.set_composing(Box::new(Next {
                            all: vec![refusing(), hosted()],
                            at: next,
                        }));
                    },
                    |_| {},
                )
            })
        },
    );
    (left, history)
}

#[test]
fn a_refused_restart_leaves_the_ledger_and_the_tenure_as_they_were_and_the_next_request_restarts() {
    let control = unrequested();
    let (left, history) = refused_then_restarted();
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::Repeat,
            Binding::LowSequence,
            Binding::LowSequence,
            Binding::Accept
        ]
    );
    let marked = history
        .marked
        .get()
        .expect("the FILL behind the resume published");
    assert_eq!(marked.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert_eq!(marked.refused, Some(READ_COMMANDS));
    assert!(!marked.drained, "a drain stage ahead of the fifth request");
    assert!(marked.session_kept, "the client's session ended");
    assert_eq!(marked.record, tenure_of(&control.record));
    let [before, behind] = marked.gets;
    assert!(
        before.0 >= 4 && behind.0 > 0,
        "hits on both sides: {marked:?}"
    );
    assert_eq!((before.1, behind.1), (0, 0), "a GET that was no hit");
    assert_eq!(left.filled, Some(true));
    assert_eq!(
        history.starts.get(),
        1,
        "the refused request started one machine"
    );
    assert_eq!(
        super::super::roll_tests::starts(),
        1,
        "the fifth request started one"
    );
    assert_eq!(left.started, Some(ExitKind::Restart));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(left.status, Some(ExitStatus::Restarting(Restart::Planned)));
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

fn refused_before_any_drain(next: Composition, refused: StartRefusal) {
    let control = unrequested();
    let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
        composed(restart_request, vec![next], &Rc::default(), |_| {})
    });
    assert_eq!(bindings(), [Binding::Accept], "{refused:?}");
    assert_eq!(kept.refused.get(), Some(refused));
    assert_eq!(left.resumed, Some(Resume::Store), "{refused:?}");
    assert!(
        !left.drained && !kept.drained.get(),
        "{refused:?}: a drain stage"
    );
    assert_eq!(kept.begun.get(), Some(0), "{refused:?}: a drain begun");
    assert!(left.admission_open && left.session_kept, "{refused:?}");
    assert_eq!(left.filled, Some(true), "{refused:?}");
    assert_eq!(left.exit, Exit::Stopped, "{refused:?}");
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

#[test]
fn a_next_interval_bound_below_the_serving_fencing_s_is_refused_before_any_drain() {
    let lower = hosted().changed(|composition| composition.intervals = 3);
    let refused = StartRefusal::Plan(PlanShort {
        member: PlanMember::Intervals,
        serving: 4,
        next: 3,
    });
    assert_eq!(refused.stage(), "plan");
    refused_before_any_drain(lower, refused);
    let (left, kept) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
    assert_eq!(hosted().intervals, 4);
    assert_eq!(kept.refused.get(), None);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_next_driver_whose_report_outgrows_the_reservation_buffers_is_refused_before_any_drain() {
    use crate::storage::{ReservationLimits, TableError};
    let limits = ReservationLimits::new(63, 2, 100, 100).expect("valid reservation limits");
    assert_eq!(limits.report_bytes(), 4160);
    let wider = hosted().changed(|composition| composition.limits = Some(limits));
    let refused = StartRefusal::Attach(AttachError::Table(TableError::ReservationReserve));
    assert_eq!(refused.stage(), "attach");
    refused_before_any_drain(wider, refused);
}

fn narrow_clock() -> Composition {
    hosted().changed(|composition| composition.storage.volume.clock.max_uncertainty_ns = 1_000_000)
}

fn raised_caps() -> Composition {
    hosted().changed(|composition| {
        crate::storage::next_start_fixture::capped(
            &mut composition.storage,
            16,
            3 * crate::storage::IO_UNIT,
        );
    })
}

type Make = fn() -> crate::storage::Storage<crate::storage::test_platform::TestPlatform>;

const UNCHANGED: Make = || hosted().storage_built();
const RAISED: Make = || raised_caps().storage_built();
const NARROW: Make = || narrow_clock().storage_built();

#[derive(Debug, PartialEq, Eq)]
struct Served {
    warm: bool,
    hits: usize,
    others: usize,
}

fn served(mut stage: crate::host::serve::loop_tests::Stage<'_>) -> Served {
    let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
    let warm = owner.warm_committed();
    let mut ended = Vec::new();
    let mut pending = None;
    let _ = stage.serve(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == crate::net::SessionState::Active;
            if active && pending.is_none() && ended.len() < 4 {
                pending = Some(rounds.get(ended.len() as u8 + 1));
            }
            if let Some(id) = pending
                && let Some(outcome) = rounds.fetched(id, &mut Vec::new())
            {
                ended.push(outcome == crate::net::Outcome::Complete);
                pending = None;
            }
            if ended.len() == 4 {
                stop.store(true, std::sync::atomic::Ordering::Release);
            }
        },
        |_, _| {},
    );
    let hits = ended.iter().filter(|hit| **hit).count();
    Served {
        warm,
        hits,
        others: ended.len() - hits,
    }
}

#[test]
fn an_admitted_restart_runs_on_through_a_bring_up_under_its_own_composition_to_hits() {
    use crate::host::serve::loop_tests::staged_over_on;
    let starts: [(fn() -> Composition, Make); 2] = [(hosted, UNCHANGED), (raised_caps, RAISED)];
    for (composition, make) in starts {
        let (left, kept) = composed(restart_request, vec![composition()], &Rc::default(), |_| {});
        assert_eq!(kept.refused.get(), None);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        let volume = left.volume.clone();
        let served = staged_over_on(volume, left.registry.clone(), make, |stage| {
            let arena = crate::storage::gate_fixture::arena_with(16, 9);
            assert!(
                composition().composes(stage.storage, &arena),
                "the bring-up's storage and arena hold the composition's values"
            );
            served(stage)
        });
        let all = Served {
            warm: true,
            hits: 4,
            others: 0,
        };
        assert_eq!(served, all);
    }
}

#[test]
fn a_next_clock_bound_below_the_volume_clock_s_width_is_refused_where_its_own_start_holds_on_the_clock()
 {
    use crate::host::serve::loop_tests::staged_over_on;
    let refused = StartRefusal::Clock {
        reason: Some(ClockReason::Contract(ClockContractFailure::WidthExceeded)),
        width_ns: 2_000_000,
        bound_ns: 1_000_000,
    };
    assert_eq!(refused.stage(), "load");
    refused_before_any_drain(narrow_clock(), refused);

    let (left, _) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let volume = left.volume.clone();
    let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        staged_over_on(volume, left.registry.clone(), NARROW, |_| ())
    }));
    let payload = held.expect_err("the start under the narrow bound reached Live");
    let text = (payload.downcast_ref::<String>()).expect("the stage's own panic text");
    assert!(text.contains("Unloadable(Unrestorable)"), "{text}");
}

use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{
    ClockContractFailure, ClockOther, ClockReason, ProviderCause, Reading, Trust, Untrusted,
};

const WIDE: Reading = Reading {
    earliest: TEST_EARLIEST,
    latest: TEST_EARLIEST + 5_000_000,
    trust: Trust::Trusted,
};

const DISRUPTED: Reading = Reading::untrusted(Untrusted::Disrupted);

fn clocked(reading: Reading) -> StartRefusal {
    let reason = match reading.trust {
        Trust::Trusted => ClockReason::Contract(ClockContractFailure::WidthExceeded),
        Trust::Untrusted(cause) => ClockReason::Other(ClockOther::Provider(
            ProviderCause::new(cause).expect("a provider cause"),
        )),
    };
    StartRefusal::Clock {
        reason: Some(reason),
        width_ns: reading.latest - reading.earliest,
        bound_ns: hosted().storage.volume.clock.max_uncertainty_ns,
    }
}

#[test]
fn a_requested_restart_is_refused_while_the_volume_clock_reads_what_the_next_load_refuses() {
    use crate::host::serve::loop_tests::staged_reading_on;
    use crate::storage::{LoadRefusal, MetadataOutcome};
    for reading in [WIDE, DISRUPTED] {
        with_cell(&CLOCK_READS, Some(reading), || {
            refused_before_any_drain(hosted(), clocked(reading));
        });

        let (left, _) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
        assert_eq!(bindings(), [Binding::Accept]);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        let volume = left.volume.clone();
        let short = staged_reading_on(volume, left.registry.clone(), reading, |staged| {
            staged.err()
        });
        let outcome = short.and_then(|(_, outcome)| outcome);
        let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
        assert_eq!(outcome, Some(unrestorable), "{reading:?}");
    }
}

#[test]
fn a_bound_roll_starts_no_drain_while_the_volume_clock_reads_what_the_next_load_refuses() {
    let due = |duties: &mut TestDuties<'_>| duties.roll_due = true;
    for reading in [WIDE, DISRUPTED] {
        let (left, kept) = with_cell(&CLOCK_READS, Some(reading), || {
            with_cell(&STOP_AT, Some(600), || {
                composed_with(
                    (restart_request, never),
                    vec![hosted()],
                    &Rc::default(),
                    due,
                    |_| {},
                )
            })
        });
        assert_eq!(kept.refused.get(), Some(clocked(reading)), "{reading:?}");
        assert_eq!((left.started, left.resumed), (None, None), "{reading:?}");
        assert!(!left.drained && !kept.drained.get(), "a drain stage");
        assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
        assert!(left.admission_open, "{reading:?}");
        assert_eq!(left.exit, Exit::Stopped, "{reading:?}");
    }
}

#[test]
fn a_volume_clock_that_turns_between_the_check_and_the_stop_resumes_the_restart_at_the_withdrawal()
{
    let control = unrequested();
    for reading in [WIDE, DISRUPTED] {
        let (left, kept) = with_cell(&CLOCK_READS, None, || {
            with_cell(&FILL_AFTER_RESUME, true, || {
                composed(restart_request, vec![hosted()], &Rc::default(), |slot| {
                    let duties = slot.as_ref().expect("the harness keeps its duties");
                    if duties.planned_state() == Some(crate::failover::planned::State::Sealed) {
                        CLOCK_READS.with(|cell| cell.set(Some(reading)));
                    }
                })
            })
        });
        assert_eq!(bindings(), [Binding::Accept], "{reading:?}");
        assert_eq!(kept.refused.get(), Some(clocked(reading)), "{reading:?}");
        assert!(
            left.drained && kept.begun.get().is_some_and(|begun| begun >= 1),
            "{reading:?}: the first admission passed and the restart drained"
        );
        assert_eq!(left.resumed, Some(Resume::Store), "{reading:?}");
        let resumed = ExitStatus::Resumed(Resume::Store);
        assert_eq!(left.status, Some(resumed), "{reading:?}");
        assert_eq!(left.exit, Exit::Stopped, "{reading:?}");
        assert!(left.admission_open && left.session_kept, "{reading:?}");
        assert_eq!(left.filled, Some(true), "{reading:?}");
        assert_eq!((left.commands_after, left.medium_after), (None, None));
        assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
    }
}
