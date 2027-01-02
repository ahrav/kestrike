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
    static CAP_US: Cell<Option<u64>> = const { Cell::new(None) };
    static GROWN: Cell<bool> = const { Cell::new(false) };
    static ASKS: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct Next {
    all: Vec<Composition>,
    at: Rc<Cell<usize>>,
}

impl crate::host::duties::Composes for Next {
    fn next_start(&mut self) -> NextStart<'_> {
        CHECKS.with(|checks| checks.borrow_mut().push(NOW.get()));
        self.all[self.at.get()].start()
    }

    fn filed(&mut self, again: bool) -> crate::host::duties::Filed {
        ASKS.with(|asks| asks.borrow_mut().push(again));
        crate::host::duties::Filed::Admitted
    }
}

fn hosted() -> Composition {
    Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), 1 << 26)
        .changed(|composition| composition.limits = Some(crate::storage::gate_fixture::limits()))
}

pub(super) fn awaited_until() -> (Box<dyn crate::host::duties::Composes>, Box<dyn Fn()>) {
    let at = Rc::new(Cell::new(0));
    let switch = Rc::clone(&at);
    let all = vec![read_as(UNSYNCHRONIZED, true), hosted()];
    (Box::new(Next { all, at }), Box::new(move || switch.set(1)))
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
    tracked: Cell<Option<u64>>,
    resumed: Cell<Option<u64>>,
    /// The lines on a held planned restart that the owner's emitter said, one turn after another.
    held: std::cell::RefCell<Vec<String>>,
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
    let mut told = crate::host::range_serves::Told::default();
    let left = probed(
        move |turn: Turn<'_, '_>| {
            NOW.set(turn.now);
            told.turned(turn.owner, turn.duties, &|line| {
                let line = line.to_string();
                if line.starts_with("a planned restart is held") {
                    probe.held.borrow_mut().push(line);
                }
            });
            if GROWN.get() && turn.registry.borrow().admin.is_none() {
                let admin = crate::storage::device::ScriptedAdmin::grown("scripted:grown-roll");
                turn.registry.borrow_mut().admin = Some(admin);
            }
            if let Some(refused) = turn.duties.start_refused() {
                probe.refused.set(Some(refused));
                let begun = crate::net::owner_drain_tests::drains_begun();
                probe.begun.set(probe.begun.get().or(Some(begun)));
            }
            probe
                .drained
                .set(probe.drained.get() || turn.owner.draining().is_some());
            let entry = turn.owner.report_entry(turn.now, &turn.duties.observed());
            if let Some(exit) = entry.and_then(|entry| entry.exit) {
                probe.tracked.set(probe.tracked.get().or(Some(turn.now)));
                if matches!(exit.status, ExitStatus::Resumed(_)) {
                    probe.resumed.set(probe.resumed.get().or(Some(turn.now)));
                }
            }
        },
        || {
            let cap = CAP_US.get().map(|cap| {
                crate::failover::planned::Deadline::new(cap).expect("a request cap above zero")
            });
            requested_with(
                (warm(), request, deliver),
                Answer::Commit,
                Built::BOTH,
                cap.unwrap_or(super::super::roll_tests::deadline()),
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
fn a_record_that_names_another_page_count_or_cap_than_the_serving_fencing_refuses_the_restart() {
    let passes = hosted();
    let checked = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&checked);
    let left = probed(
        move |turn: Turn<'_, '_>| {
            let Some(record) = turn.duties.read.as_ref().map(|read| *read.value()) else {
                return;
            };
            if turn.duties.open() != super::super::Open::Opened || !turn.owner.covered() {
                return;
            }
            assert_eq!((record.pages.get(), record.page_cap.get()), (2, 20_467));
            let start = passes.start();
            assert_eq!(turn.owner.admit_restart(&start, &record), Ok(()));
            for (pages, cap) in [
                (1, 20_467),
                (3, 20_467),
                (65_535, 20_467),
                (2, 20_466),
                (2, 40_960),
            ] {
                let named = ShardRecord {
                    pages: std::num::NonZeroU16::new(pages).unwrap(),
                    page_cap: std::num::NonZeroU32::new(cap).unwrap(),
                    ..record
                };
                let refused = turn.owner.admit_restart(&start, &named);
                let differs = StartRefusal::Pages {
                    serving: (2, 20_467),
                    record: (pages, u64::from(cap)),
                };
                assert_eq!(refused, Err(differs), "{pages} pages of {cap} bytes");
                assert_eq!(differs.stage(), "shard-record");
            }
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
        assert!(
            (view..2 * view).contains(&(pair[1] - pair[0])),
            "{checks:?}"
        );
    }
    assert_eq!(kept.refused.get(), Some(READ_COMMANDS));
    assert_eq!(
        kept.begun.get(),
        Some(0),
        "a drain begun on the refusing turn"
    );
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
                composition.shards = vec![61, 61];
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
fn a_shared_record_s_restart_is_refused_before_any_drain_under_limits_the_next_fencer_refuses() {
    use crate::storage::ReservationLimits;
    let limits = |registrants, preempt| {
        ReservationLimits::new(registrants, 2, 100, preempt).expect("valid reservation limits")
    };
    assert_eq!(crate::storage::gate_fixture::limits(), limits(8, 100));
    let slower = hosted().changed(|composition| composition.inputs = Some(limits(8, 200)));
    let refused = StartRefusal::Unreserved {
        driver: Some(limits(8, 100)),
        fencer: limits(8, 200),
    };
    refused_before_any_drain(slower, refused);
    let lower = hosted().changed(|composition| composition.limits = Some(limits(7, 100)));
    let refused = StartRefusal::Plan(PlanShort {
        member: PlanMember::Registrants,
        serving: 8,
        next: 7,
    });
    refused_before_any_drain(lower, refused);
}

#[test]
fn a_restart_over_a_grown_volume_is_refused_before_any_drain() {
    let refused = StartRefusal::Grown(crate::storage::Grown {
        bound: 1 << 30,
        now: 2 << 30,
    });
    assert_eq!(refused.stage(), "geometry");
    with_cell(&GROWN, true, || refused_before_any_drain(hosted(), refused));
}

#[test]
fn a_next_storage_that_carries_a_sequence_arena_is_refused_before_any_drain() {
    let sequenced = hosted().changed(|composition| composition.storage.volume.block_roots = 1);
    assert!(sequenced.storage_built().has_sequence_arena());
    assert!(!hosted().storage_built().has_sequence_arena());
    assert_eq!(StartRefusal::SequenceArena.stage(), "capture");
    refused_before_any_drain(sequenced, StartRefusal::SequenceArena);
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
        composition.storage = crate::storage::warm_sim::config_changed(|config| {
            crate::storage::next_start_fixture::capped(config, 16, 3 * crate::storage::IO_UNIT);
        });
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
    let mut bytes = Vec::new();
    let _ = stage.serve(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == crate::net::SessionState::Active;
            if active && pending.is_none() && ended.len() < 4 {
                pending = Some(rounds.get(ended.len() as u8 + 1));
            }
            if let Some(id) = pending
                && let Some(outcome) = rounds.fetched(id, &mut bytes)
            {
                let held = crate::host::duties::capture_tests::replaced(ended.len() as u8 + 1);
                let whole = std::mem::take(&mut bytes) == held;
                ended.push(outcome == crate::net::Outcome::Complete && whole);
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
            assert!(
                composition().composes(stage.storage, stage.arena),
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

const SERVING_CAPS: (usize, usize) = (16, 3 * crate::storage::IO_UNIT);

fn under_serving_caps<T>(body: impl FnOnce() -> T) -> T {
    with_cell(&crate::storage::warm_sim::CAPS, Some(SERVING_CAPS), body)
}

fn lowered_caps() -> Composition {
    hosted().changed(|composition| {
        crate::storage::next_start_fixture::capped(&mut composition.storage, 16, 200);
    })
}

const LOWERED: Make = || lowered_caps().storage_built();

const UNCOUNTED: StartRefusal = StartRefusal::Uncounted { next_units: 1 };

const ONE_ABOVE: StartRefusal = StartRefusal::Record(crate::storage::RecordShort {
    members: 1,
    largest_units: 2,
    largest_bytes: Some(5004),
    next_units: 1,
    next_bytes: 216,
});

fn opened(duties: &TestDuties<'_>) -> bool {
    duties.open() == super::super::Open::Opened
}

fn awaiting(duties: &TestDuties<'_>) -> bool {
    matches!(
        duties.start_refused(),
        Some(StartRefusal::Clock { waits: true, .. })
    )
}

fn large_filled(_: bool) -> bool {
    super::LARGE_FILLED.get() == Some(true)
}

use super::Due;

#[test]
fn a_requested_restart_under_a_cap_that_every_member_fits_counts_ahead_of_any_drain_and_loads_warm()
{
    use crate::host::serve::loop_tests::staged_over_on;
    let counting = Rc::new(Cell::new((0_u32, false)));
    let seen = Rc::clone(&counting);
    let (left, kept) = under_serving_caps(|| {
        composed(
            restart_request,
            vec![lowered_caps()],
            &Rc::default(),
            move |slot| {
                let duties = slot.as_ref().expect("the harness keeps its duties");
                if duties.start_refused() == Some(UNCOUNTED) {
                    let (turns, drained) = seen.get();
                    let begun = crate::net::owner_drain_tests::drains_begun() > 0;
                    seen.set((turns + 1, drained || begun));
                }
            },
        )
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(counting.get(), (3, false), "turns under the count");
    assert_eq!(kept.refused.get(), Some(UNCOUNTED));
    assert_eq!(UNCOUNTED.stage(), "record");
    assert_eq!(left.resumed, None);
    assert_eq!(left.started, Some(ExitKind::Restart));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let volume = left.volume.clone();
    let served = staged_over_on(volume, left.registry.clone(), LOWERED, served);
    let all = Served {
        warm: true,
        hits: 4,
        others: 0,
    };
    assert_eq!(served, all);
}

#[test]
fn a_requested_restart_under_a_cap_below_a_member_is_refused_before_any_drain_with_the_count_and_the_tenure_serves_on()
 {
    let control = under_serving_caps(unrequested);
    let (left, kept) = under_serving_caps(|| {
        with_cell(&super::LARGE_FILL, Some((opened as Due, 5000)), || {
            with_cell(&FILL_AFTER_RESUME, true, || {
                composed_with(
                    (restart_request, large_filled),
                    vec![lowered_caps()],
                    &Rc::default(),
                    |_| {},
                    |_| {},
                )
            })
        })
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(kept.refused.get(), Some(ONE_ABOVE));
    assert_eq!(ONE_ABOVE.stage(), "record");
    assert_eq!(left.resumed, Some(Resume::Store));
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside a turn");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!((left.commands_after, left.medium_after), (None, None));
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
    assert_eq!(left.record.checkpoint, control.record.checkpoint);
}

#[test]
fn a_member_admitted_between_the_check_and_the_stop_resumes_the_restart_at_the_withdrawal_with_its_count()
 {
    let control = under_serving_caps(unrequested);
    let at = Rc::new(Cell::new(0));
    let switch = Rc::clone(&at);
    let (left, kept) = under_serving_caps(|| {
        with_cell(&super::LARGE_FILL, Some((awaiting as Due, 5000)), || {
            with_cell(&FILL_AFTER_RESUME, true, || {
                let waits = lowered_caps().changed(|composition| {
                    composition.reading = StartReading {
                        reading: UNSYNCHRONIZED,
                        waits: true,
                        ..READY
                    };
                });
                composed(
                    restart_request,
                    vec![waits, lowered_caps()],
                    &at,
                    move |_| {
                        if super::LARGE_FILLED.get() == Some(true) {
                            switch.set(1);
                        }
                    },
                )
            })
        })
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(at.get(), 1, "the member published under the awaited check");
    assert_eq!(left.started, Some(ExitKind::Restart));
    assert!(left.drained, "the check passed and the restart drained");
    assert_eq!(kept.refused.get(), Some(ONE_ABOVE));
    assert_eq!(left.resumed, Some(Resume::Store));
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert_eq!(left.exit, Exit::Stopped);
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true), "a FILL behind the resume");
    assert_eq!((left.commands_after, left.medium_after), (None, None));
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

#[test]
fn a_withdrawal_waits_for_a_count_that_a_held_pool_gate_delays_and_the_restart_runs_on() {
    const HELD: u32 = 12;
    let waited = Rc::new(Cell::new(0_u32));
    let seen = Rc::clone(&waited);
    let (left, kept) = under_serving_caps(|| {
        with_cell(&super::GATE_SEALED, HELD, || {
            composed(
                restart_request,
                vec![lowered_caps()],
                &Rc::default(),
                move |slot| {
                    let duties = slot.as_ref().expect("the harness keeps its duties");
                    if duties.roll_certify_held() {
                        seen.set(seen.get() + 1);
                    }
                },
            )
        })
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(super::GATED_TURNS.get(), HELD, "turns under the pool gate");
    assert!(waited.get() > 0, "the acknowledged certify waited");
    assert_eq!(kept.refused.get(), Some(UNCOUNTED));
    assert_eq!(left.resumed, None);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_count_on_a_serving_owner_issues_no_command_and_no_store_request() {
    use crate::storage::{Counted, MemberCount};
    let checked = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&checked);
    let left = under_serving_caps(|| {
        let lowered = lowered_caps();
        probed(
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
                let uncounted = turn.owner.admit_restart(&lowered.start(), &record);
                assert_eq!(uncounted, Err(UNCOUNTED));
                let mut count = MemberCount::over(1);
                let mut calls = 1;
                while turn.owner.count_members(&mut count) == Counted::More {
                    calls += 1;
                }
                assert_eq!(calls, 4, "calls of 16 slots over 64");
                let start = NextStart {
                    counted: Some(count),
                    ..lowered.start()
                };
                assert_eq!(turn.owner.admit_restart(&start, &record), Ok(()));
                assert_eq!(read(&turn), before);
                counted.set(counted.get() + 1);
            },
            unrequested,
        )
    });
    assert!(checked.get() > 100, "{} counts ran", checked.get());
    assert_eq!(left.exit, Exit::Stopped);
}

/// A count visits 16 of the harness's 64 slots a turn and ends three turns after its first call.
const WALK_US: u64 = (64 / 16 - 1) * crate::host::serve::loop_tests::ROUND_US;

fn rolled_under_lowered_caps(large: bool) -> (Requested, Vec<u64>, Option<bool>) {
    CHECKS.with(|checks| checks.borrow_mut().clear());
    let removed = Rc::new(Cell::new(None::<bool>));
    let removal = Rc::clone(&removed);
    let probe = move |turn: Turn<'_, '_>| {
        NOW.set(turn.now);
        if turn.duties.start_refused() == Some(ONE_ABOVE) && removal.get().is_none() {
            let mut budget = crate::storage::WorkBudget::new(1 << 20);
            let key = crate::storage::warm_sim::object_key(super::LARGE);
            removal.set(Some(turn.owner.invalidate(&key, 4, &mut budget).is_ok()));
        }
    };
    let tenure = || {
        requested_with(
            (warm(), restart_request, never),
            Answer::Commit,
            Built::BOTH,
            super::super::roll_tests::deadline(),
            |slot| {
                let duties = slot.as_mut().expect("the harness keeps its duties");
                duties.set_composing(Box::new(Next {
                    all: vec![lowered_caps()],
                    at: Rc::default(),
                }));
            },
            move |slot| {
                let duties = slot.as_mut().expect("the harness keeps its duties");
                duties.roll_due |= !large || super::LARGE_FILLED.get() == Some(true);
            },
        )
    };
    let fill = large.then_some((opened as Due, 5000));
    let left = under_serving_caps(|| {
        with_cell(&super::LARGE_FILL, fill, || {
            with_cell(&STOP_AT, Some(4_000), || probed(probe, tenure))
        })
    });
    let checks = CHECKS.with(|checks| checks.borrow().clone());
    (left, checks, removed.get())
}

#[test]
fn a_bound_roll_under_a_lowered_cap_starts_within_the_count_s_turns_and_one_refused_for_a_member_starts_a_view_period_behind_its_removal()
 {
    let view = super::super::tests::TEST_VIEW_US;
    let (left, checks, removed) = rolled_under_lowered_caps(false);
    assert_eq!(removed, None, "a check that named a member");
    let [uncounted, admitted, _withdrawal] = checks[..] else {
        panic!("the uncounted check, the admitted one and the withdrawal's: {checks:?}");
    };
    assert_eq!(admitted - uncounted, WALK_US, "{checks:?}");
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));

    let (left, checks, removed) = rolled_under_lowered_caps(true);
    assert_eq!(removed, Some(true), "the member's removal");
    let [uncounted, refused, again, admitted, _withdrawal] = checks[..] else {
        panic!("two checks ahead of the removal, two behind it and the withdrawal's: {checks:?}");
    };
    assert_eq!(refused - uncounted, WALK_US, "{checks:?}");
    assert_eq!(again - refused, view, "{checks:?}");
    assert_eq!(admitted - again, WALK_US, "{checks:?}");
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_next_clock_bound_below_the_width_of_the_next_start_s_reading_is_refused_where_its_own_start_holds_on_the_clock()
 {
    use crate::host::serve::loop_tests::staged_over_on;
    let refused = StartRefusal::Clock {
        reason: Some(ClockReason::Contract(ClockContractFailure::WidthExceeded)),
        width_ns: 2_000_000,
        bound_ns: 1_000_000,
        waits: false,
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

use crate::storage::next_start_fixture::READY;
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{
    ClockContractFailure, ClockOther, ClockReason, ProviderCause, Reading, StartReading, Trust,
    Untrusted,
};

const WIDE: Reading = Reading {
    earliest: TEST_EARLIEST,
    latest: TEST_EARLIEST + 5_000_000,
    trust: Trust::Trusted,
};

const DISRUPTED: Reading = Reading::untrusted(Untrusted::Disrupted);

const STOPPED: Reading = Reading::untrusted(Untrusted::NoWriterUpdate);

const UNSYNCHRONIZED: Reading = Reading::untrusted(Untrusted::Unknown);

/// A reading that ends at the one that the members' times came from, and one that ends about five seconds below it.
const LEVEL: Reading = Reading {
    earliest: TEST_EARLIEST - 2_000_000,
    latest: TEST_EARLIEST,
    trust: Trust::Trusted,
};

const BEHIND: Reading = Reading {
    earliest: TEST_EARLIEST - 5_000_000_000,
    latest: TEST_EARLIEST - 5_000_000_000 + 2_000_000,
    trust: Trust::Trusted,
};

const BACKWARD: ClockReason = ClockReason::Other(ClockOther::BackwardStep);

fn refused_behind() -> StartRefusal {
    StartRefusal::Clock {
        reason: Some(BACKWARD),
        width_ns: 2_000_000,
        bound_ns: hosted().storage.volume.clock.max_uncertainty_ns,
        waits: false,
    }
}

fn reason_of(reading: Reading) -> ClockReason {
    match reading.trust {
        Trust::Trusted => ClockReason::Contract(ClockContractFailure::WidthExceeded),
        Trust::Untrusted(cause) => ClockReason::Other(ClockOther::Provider(
            ProviderCause::new(cause).expect("a provider cause"),
        )),
    }
}

fn clock_refusal(reading: Reading, waits: bool) -> StartRefusal {
    StartRefusal::Clock {
        reason: Some(reason_of(reading)),
        width_ns: reading.latest - reading.earliest,
        bound_ns: hosted().storage.volume.clock.max_uncertainty_ns,
        waits,
    }
}

fn clocked(reading: Reading) -> StartRefusal {
    clock_refusal(reading, false)
}

fn awaited(reading: Reading) -> StartRefusal {
    clock_refusal(reading, true)
}

fn read_as(reading: Reading, waits: bool) -> Composition {
    hosted().changed(|composition| {
        composition.reading = StartReading {
            reading,
            waits,
            ..READY
        };
    })
}

/// A start over the medium and the record that `left`'s run drained and left holds its load on the clock under
/// `reading`, for `reason`.
fn held_for(left: &Requested, reading: Reading, reason: ClockReason) {
    use crate::host::serve::Custody;
    use crate::host::serve::loop_tests::{REFUSED, staged_reading_on};
    use crate::storage::{LoadCause, LoadRefusal, MetadataOutcome};
    let volume = left.volume.clone();
    let caused = Rc::new(Cell::new((None, None)));
    let seen = Rc::clone(&caused);
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, _| {
            if let Custody::Owner(owner) = &unbrought.custody {
                let warm = owner.recovery_report().warm;
                seen.set((warm.cause, warm.reason));
            }
        })));
    });
    let short = staged_reading_on(volume, left.registry.clone(), reading, |staged| {
        staged.err()
    });
    REFUSED.with(|observer| observer.replace(None));
    let outcome = short.and_then(|(_, outcome)| outcome);
    let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    assert_eq!(outcome, Some(unrestorable), "{reading:?}");
    let clock = (Some(LoadCause::Clock), Some(reason));
    assert_eq!(caused.get(), clock, "{reading:?}");
}

fn held_under(left: &Requested, reading: Reading) {
    held_for(left, reading, reason_of(reading));
}

#[test]
fn a_requested_restart_is_refused_where_the_next_start_s_reader_finds_the_clock_daemon_stopped() {
    refused_before_any_drain(read_as(STOPPED, false), clocked(STOPPED));

    let (left, _) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    held_under(&left, STOPPED);
}

/// The members' times came from a reading five seconds above the one of the next start's reader. Two runs of one
/// tenure: the first is asked under that reading, is refused and serves on, so it leaves no medium to start over.
/// The second is asked under a right reading, drains and ends, and the start over the medium that it left meets the
/// lower reading and holds its load for the reason that the first run's refusal named.
#[test]
fn a_requested_restart_is_refused_by_name_where_the_next_start_s_clock_stands_below_a_member_s() {
    let refused = refused_behind();
    refused_before_any_drain(read_as(BEHIND, false), refused);
    // The owner's report line ends with the refusal's debug text.
    let told = format!("{refused:?}");
    assert!(told.contains("reason: Some(Other(BackwardStep))"), "{told}");

    let (left, _) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    held_for(&left, BEHIND, BACKWARD);
}

/// A due roll asks again at each view. Its next start's reader first waits for a clock that is not synchronized, then
/// trusts one that stands below the members' times, then reads that clock a little later and wider. The owner's
/// emitter says one line for each reason and none for the numbers that moved. One that compares the stage alone says
/// nothing of the second reason, and one that compares the whole refusal says a third line.
#[test]
fn the_owner_s_line_on_a_held_roll_is_said_once_for_each_reason_of_the_clock() {
    let wider = Reading {
        latest: BEHIND.latest + 1_000_000,
        ..BEHIND
    };
    let compositions = vec![
        read_as(UNSYNCHRONIZED, true),
        read_as(BEHIND, false),
        read_as(wider, false),
        hosted(),
    ];
    CHECKS.with(|checks| checks.borrow_mut().clear());
    let at = Rc::new(Cell::new(0));
    let (switch, widest) = (Rc::clone(&at), Rc::new(Cell::new(0)));
    let seen = Rc::clone(&widest);
    let (left, kept) = composed_with(
        (restart_request, never),
        compositions,
        &at,
        |duties| duties.roll_due = true,
        move |slot| {
            let duties = slot.as_ref().expect("the harness keeps its duties");
            if let Some(StartRefusal::Clock { width_ns, .. }) = duties.start_refused() {
                seen.set(seen.get().max(width_ns));
            }
            // Each refused composition is asked twice.
            let checks = CHECKS.with(|checks| checks.borrow().len());
            switch.set((checks / 2).min(3));
        },
    );
    assert_eq!(widest.get(), 3_000_000, "premise: the width moved");
    let line =
        "a planned restart is held: the next start is refused at its stage load: Clock { reason: ";
    let said = [
        "Some(Other(Provider(ProviderCause(Unknown)))), width_ns: 0, bound_ns: 4000000, waits: true }",
        "Some(Other(BackwardStep)), width_ns: 2000000, bound_ns: 4000000, waits: false }",
    ];
    assert_eq!(
        *kept.held.borrow(),
        said.map(|rest| format!("{line}{rest}"))
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_requested_restart_is_admitted_where_the_segment_was_made_anew_behind_the_serving_reader() {
    use crate::host::serve::loop_tests::staged_over_on;
    let (left, kept) = with_cell(&CLOCK_READS, Some(STOPPED), || {
        composed(restart_request, vec![hosted()], &Rc::default(), |_| {})
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(kept.refused.get(), None);
    assert_eq!(left.resumed, None);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(left.status, Some(ExitStatus::Restarting(Restart::Planned)));
    let volume = left.volume.clone();
    let served = staged_over_on(volume, left.registry.clone(), UNCHANGED, served);
    let all = Served {
        warm: true,
        hits: 4,
        others: 0,
    };
    assert_eq!(served, all);
}

#[derive(Default)]
struct Waited {
    turns: Cell<u32>,
    drained: Cell<bool>,
}

fn waiting(
    request: (Request, Deliver),
    compositions: Vec<Composition>,
    setup: impl FnOnce(&mut TestDuties<'_>),
    switch_at: Option<usize>,
) -> (Requested, Rc<Kept>, Rc<Waited>, Vec<u64>) {
    CHECKS.with(|checks| checks.borrow_mut().clear());
    let at = Rc::new(Cell::new(0));
    let switch = Rc::clone(&at);
    let waited = Rc::new(Waited::default());
    let seen = Rc::clone(&waited);
    let expected = awaited(UNSYNCHRONIZED);
    let (left, kept) = composed_with(request, compositions, &at, setup, move |slot| {
        let duties = slot.as_ref().expect("the harness keeps its duties");
        if duties.start_refused() == Some(expected) {
            seen.turns.set(seen.turns.get() + 1);
            seen.drained
                .set(seen.drained.get() || crate::net::owner_drain_tests::drains_begun() > 0);
        }
        let checks = CHECKS.with(|checks| checks.borrow().len());
        if switch_at.is_some_and(|after| checks >= after) {
            switch.set(1);
        }
    });
    let checks = CHECKS.with(|checks| checks.borrow().clone());
    (left, kept, waited, checks)
}

#[test]
fn a_requested_restart_waits_with_the_tenure_serving_while_a_clock_daemon_started_ten_seconds_ago_synchronizes()
 {
    let unsynchronized = read_as(UNSYNCHRONIZED, true);
    let (left, kept, waited, checks) = waiting(
        (restart_request, at_open),
        vec![unsynchronized, hosted()],
        |_| {},
        Some(3),
    );
    assert_eq!(bindings(), [Binding::Accept]);
    assert!(
        waited.turns.get() >= 200,
        "{} turns under the awaited reading",
        waited.turns.get()
    );
    assert!(!waited.drained.get(), "a drain began under the wait");
    for pair in checks[..3].windows(2) {
        assert!(
            (100_000..200_000).contains(&(pair[1] - pair[0])),
            "{checks:?}"
        );
    }
    assert_eq!(kept.refused.get(), Some(awaited(UNSYNCHRONIZED)));
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside the wait");
    assert_eq!(left.resumed, None, "the wait resumed the request");
    assert_eq!(left.started, Some(ExitKind::Restart));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(left.status, Some(ExitStatus::Restarting(Restart::Planned)));
}

#[test]
fn a_requested_restart_whose_reader_s_wait_ends_with_no_trusted_reading_resumes_before_any_drain() {
    let control = unrequested();
    let waits = read_as(UNSYNCHRONIZED, true);
    let ended = read_as(UNSYNCHRONIZED, false);
    let (left, kept, waited, _) = with_cell(&FILL_AFTER_RESUME, true, || {
        waiting(
            (restart_request, at_open),
            vec![waits, ended],
            |_| {},
            Some(3),
        )
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert!(waited.turns.get() >= 200 && !waited.drained.get());
    assert_eq!(kept.refused.get(), Some(clocked(UNSYNCHRONIZED)));
    assert_eq!(left.resumed, Some(Resume::Store));
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

#[test]
fn a_requested_restart_whose_deadline_passes_under_an_awaited_reading_resumes_deadline_before_any_drain()
 {
    const CAP: u64 = 1_000_000;
    let control = unrequested();
    let (left, kept, waited, checks) = with_cell(&FILL_AFTER_RESUME, true, || {
        with_cell(&CAP_US, Some(CAP), || {
            let waits = read_as(UNSYNCHRONIZED, true);
            waiting((restart_request, at_open), vec![waits], |_| {}, None)
        })
    });
    assert_eq!(bindings(), [Binding::Accept]);
    assert!(checks.len() >= 2, "{checks:?}");
    let asked = checks[checks.len() - 1] - checks[0];
    assert!(asked < CAP, "the check ran past the deadline: {checks:?}");
    assert!(waited.turns.get() > 0 && !waited.drained.get());
    assert_eq!(kept.refused.get(), Some(awaited(UNSYNCHRONIZED)));
    assert_eq!(left.resumed, Some(Resume::Deadline));
    let tracked = kept.tracked.get().expect("a turn that tracked the request");
    let resumed = kept.resumed.get().expect("a turn that read the resume");
    let turn = crate::host::serve::loop_tests::ROUND_US;
    assert!(
        (CAP..CAP + 2 * turn).contains(&(resumed - tracked)),
        "the request resumed {} us behind its receipt under a cap of {CAP} us",
        resumed - tracked
    );
    let resumed = ExitStatus::Resumed(Resume::Deadline);
    assert_eq!(left.status, Some(resumed));
    assert_eq!(left.started, None, "the request's machine started");
    assert!(!left.drained && !kept.drained.get(), "a drain stage");
    assert_eq!(kept.begun.get(), Some(0), "a drain begun inside the wait");
    assert!(left.admission_open && left.session_kept);
    assert_eq!(left.filled, Some(true));
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(tenure_of(&left.record), tenure_of(&control.record));
}

/// The returned vectors contain `again` flags for the requested restart and the bound roll, respectively.
fn asks_behind_a_request_that_ended(ends: Resume) -> (Vec<bool>, Vec<bool>) {
    let cap = match ends {
        Resume::Deadline => crate::failover::planned::Deadline::new(10_000),
        _ => Ok(super::super::roll_tests::deadline()),
    };
    ASKS.with(|asks| asks.borrow_mut().clear());
    let volume = warm();
    crate::failover::takeover::tests::designate(&volume.0, None);
    assert_eq!(record_of(&volume.0).standby, None, "premise: no standby");
    let at = Rc::new(Cell::new(0));
    let (next, switch) = (Rc::clone(&at), Rc::clone(&at));
    let ended_behind = Rc::new(Cell::new(None::<usize>));
    let seen = Rc::clone(&ended_behind);
    let waited = Rc::new(Cell::new(false));
    let awaited_seen = Rc::clone(&waited);
    let mut closed = None::<u64>;
    let left = requested_with(
        (volume, restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        cap.expect("a request cap above zero"),
        |slot| {
            let duties = slot.as_mut().expect("the harness keeps its duties");
            duties.set_composing(Box::new(Next {
                all: vec![read_as(UNSYNCHRONIZED, true), hosted()],
                at: next,
            }));
        },
        move |slot| {
            let duties = slot.as_mut().expect("the harness keeps its duties");
            if duties.start_refused() == Some(awaited(UNSYNCHRONIZED)) {
                awaited_seen.set(true);
                if ends == Resume::Cut && closed.is_none() {
                    let capture = duties.capture.as_mut().expect("a capture policy");
                    closed = Some(std::mem::replace(&mut capture.start_at, u64::MAX));
                }
            }
            let ended = super::super::roll_tests::resumed_reason() == Some(ends);
            if ended && seen.get().is_none() {
                seen.set(Some(ASKS.with(|asks| asks.borrow().len())));
                switch.set(1);
                if let Some(start_at) = closed {
                    duties.capture.as_mut().expect("a capture policy").start_at = start_at;
                }
                duties.roll_due = true;
                super::super::roll_tests::reset();
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept]);
    let asks = ASKS.with(|asks| asks.borrow().clone());
    let ended = ended_behind.get().expect("the request ended");
    let (request, roll) = asks.split_at(ended);
    assert!(waited.get(), "premise: the request's admission waited");
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    (request.to_vec(), roll.to_vec())
}

/// When `standby` is `None`, a requested restart reuses the file's first judgment while its admission waits for
/// the clock. After that request ends on its deadline, the bound roll's first ask passes `again` set.
#[test]
fn a_roll_behind_a_request_that_ended_on_its_deadline_under_an_awaited_reading_has_the_file_read_again()
 {
    let (request, roll) = asks_behind_a_request_that_ended(Resume::Deadline);
    assert!(
        request.first() == Some(&true) && !request[1..].contains(&true),
        "premise: one read for the request, whose admission then waited for the clock: {request:?}"
    );
    assert_eq!(
        roll,
        [true, false],
        "the roll asks for a new read, whose judgment stands at its withdrawal"
    );
}

#[test]
fn a_roll_behind_a_request_that_resumed_cut_under_an_awaited_reading_has_the_file_read_again() {
    let (request, roll) = asks_behind_a_request_that_ended(Resume::Cut);
    assert_eq!(request, [true], "premise: one read for the request");
    assert_eq!(
        roll,
        [true, false],
        "the roll asks for a new read, whose judgment stands at its withdrawal"
    );
}

#[test]
fn a_requested_restart_is_refused_while_the_next_start_s_reader_reads_what_its_load_refuses() {
    for reading in [WIDE, DISRUPTED] {
        refused_before_any_drain(read_as(reading, false), clocked(reading));

        let (left, _) = composed(restart_request, vec![hosted()], &Rc::default(), |_| {});
        assert_eq!(bindings(), [Binding::Accept]);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        held_under(&left, reading);
    }
}

#[test]
fn a_bound_roll_starts_no_drain_while_the_next_start_s_reader_reads_what_its_load_refuses() {
    let due = |duties: &mut TestDuties<'_>| duties.roll_due = true;
    for reading in [STOPPED, WIDE, DISRUPTED] {
        let (left, kept) = with_cell(&STOP_AT, Some(600), || {
            composed_with(
                (restart_request, never),
                vec![read_as(reading, false)],
                &Rc::default(),
                due,
                |_| {},
            )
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
fn a_bound_roll_waits_under_an_awaited_reading_and_starts_in_the_same_tenure_once_it_reads_trusted()
{
    let due = |duties: &mut TestDuties<'_>| duties.roll_due = true;
    let unsynchronized = read_as(UNSYNCHRONIZED, true);
    let (left, kept, waited, checks) = waiting(
        (restart_request, never),
        vec![unsynchronized, hosted()],
        due,
        Some(3),
    );
    assert!(waited.turns.get() >= 200 && !waited.drained.get());
    for pair in checks[..3].windows(2) {
        assert!(
            (100_000..200_000).contains(&(pair[1] - pair[0])),
            "{checks:?}"
        );
    }
    assert_eq!(kept.refused.get(), Some(awaited(UNSYNCHRONIZED)));
    assert_eq!(left.resumed, None);
    assert!(matches!(left.started, Some(ExitKind::Roll { .. })));
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
}

#[test]
fn a_next_start_s_reading_that_turns_between_the_check_and_the_stop_resumes_the_restart_at_the_withdrawal()
 {
    let control = unrequested();
    for (first, turned, refused) in [
        (hosted(), read_as(WIDE, false), clocked(WIDE)),
        (hosted(), read_as(DISRUPTED, false), clocked(DISRUPTED)),
        (
            hosted(),
            read_as(UNSYNCHRONIZED, true),
            awaited(UNSYNCHRONIZED),
        ),
        // A check that asks for the members' times at the request alone withdraws here.
        (
            read_as(LEVEL, false),
            read_as(BEHIND, false),
            refused_behind(),
        ),
    ] {
        let reading = turned.reading;
        let at = Rc::new(Cell::new(0));
        let switch = Rc::clone(&at);
        let (left, kept) = with_cell(&FILL_AFTER_RESUME, true, || {
            composed(restart_request, vec![first, turned], &at, move |slot| {
                let duties = slot.as_ref().expect("the harness keeps its duties");
                if duties.planned_state() == Some(crate::failover::planned::State::Sealed) {
                    switch.set(1);
                }
            })
        });
        assert_eq!(bindings(), [Binding::Accept], "{reading:?}");
        assert_eq!(kept.refused.get(), Some(refused), "{reading:?}");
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

fn least_budget(
    owner: &crate::host::serve::loop_tests::TestOwner<'_>,
    record: &ShardRecord,
) -> usize {
    let admitted = |budget: usize| {
        let next = Composition::over(specs_with((16, BUFFER), (9, BUFFER), 4096, 2), budget)
            .changed(|composition| {
                composition.limits = Some(crate::storage::gate_fixture::limits());
            });
        owner.admit_restart(&next.start(), record).is_ok()
    };
    crate::storage::next_start_fixture::least(1 << 26, admitted)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Priced {
    heap: usize,
    least: usize,
}

#[test]
fn the_owner_s_admission_charges_a_start_nothing_for_the_tenure_s_coverage_table() {
    use super::super::cover_tests::{entry, hold, key_on, pages};
    const HELD: usize = 14;
    let seen = Rc::new((
        Cell::new(None::<Priced>),
        Cell::new(0_usize),
        Cell::new(None::<Priced>),
    ));
    let probe = Rc::clone(&seen);
    let left = probed(
        move |turn: Turn<'_, '_>| {
            let Some(record) = turn.duties.read.as_ref().map(|read| *read.value()) else {
                return;
            };
            if turn.duties.open() != super::super::Open::Opened || probe.2.get().is_some() {
                return;
            }
            let priced = |owner: &mut crate::host::serve::loop_tests::TestOwner<'_>| {
                let fencing = owner.coverage_mut().expect("the fencing");
                let heap = fencing.coverage().expect("a complete coverage");
                Priced {
                    heap: heap.heap_bytes(),
                    least: least_budget(owner, &record),
                }
            };
            if probe.0.get().is_none() {
                probe.0.set(Some(priced(turn.owner)));
            }
            if turn.owner.held_invalidations() > 0 || turn.duties.paging {
                return;
            }
            let held = probe.1.get();
            if held < HELD {
                let pages = pages(turn.owner);
                hold(turn.owner, entry(key_on(0, pages, held)));
                probe.1.set(held + 1);
                return;
            }
            probe.2.set(Some(priced(turn.owner)));
        },
        || {
            with_cell(&STOP_AT, Some(4_000), || {
                requested_with(
                    (warm(), restart_request, never),
                    Answer::Commit,
                    Built::BOTH,
                    super::super::roll_tests::deadline(),
                    |_| {},
                    |_| {},
                )
            })
        },
    );
    assert_eq!(left.exit, Exit::Stopped);
    let before = seen
        .0
        .get()
        .expect("the admission ran over the empty table");
    let after = (seen.2.get()).expect("each INVALIDATE's page write was acknowledged");
    assert!(
        after.heap > before.heap,
        "premise: the held intervals grow the tenure's table: {before:?} to {after:?}"
    );
    assert_eq!(after.least, before.least, "{before:?} to {after:?}");
}

/// A roll that falls due between the two unit writes of a pass drops that pass over the standing checkpoint, and
/// the next start's composition refuses the roll's admission at each view from then on. The tenure's next pass
/// runs beside the due roll and publishes, so the roll dropped one pass for its start. A roll that asked for a
/// drop at each refused start would end that pass unpublished as well.
#[test]
fn a_roll_whose_admission_is_refused_at_each_view_drops_one_pass_and_no_more() {
    CHECKS.with(|checks| checks.borrow_mut().clear());
    let next = Next {
        all: vec![refusing()],
        at: Rc::new(Cell::new(0)),
    };
    let met = super::an_exit_that_meets_under(
        super::Asks::Roll,
        super::Meets::Between,
        Some(Box::new(next)),
        1,
        None,
    );
    let asked = CHECKS.with(|checks| checks.borrow().len());
    assert!(
        asked >= 2,
        "the admission was asked at {asked} views: {met:?}"
    );
    assert_eq!(met.started, None, "{met:?}");
    assert_eq!(
        met.passes,
        (2, 1),
        "the dropped pass and the one that published behind it: {met:?}"
    );
}
