//! A serving tenure whose periodic Report stays pending past its deadline.

use super::super::device::sim::SimControl;
use super::super::device::{PoolKind, Refusal};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{ample_io, open_stepping};
use super::authority::{AuthorityRefusal, ReportCounts, Unsent};
use super::authority_tests::Clock;
use super::gate_fixture::{
    Control, Reserving, arena, attach_reserving, bounds_with, foreign, limits, own, ticks,
};
use super::journal_tests::storage_with;
use crate::failover::evidence::Registrant;
use crate::failover::serving::{Cause, Denial, Machine, MetadataKind, Operation, State, Token};
use std::cell::Cell;
use std::rc::Rc;

const START: u64 = 10;
const PERIOD: u64 = 100;
const DEADLINE: u64 = 100;
const WINDOW: u64 = 10_000;
const GOOD: u64 = START + PERIOD;
const END: u64 = GOOD + WINDOW;
const ASKED: u64 = GOOD + PERIOD;
const TIMED: u64 = ASKED + DEADLINE + 1;
const FILLED: u64 = TIMED + DEADLINE + 1;

struct Tenure<'s, 'a> {
    volume: super::Volume<'s, 'a, TestPlatform, Reserving>,
    control: SimControl,
    registry: Control,
    time: Rc<Cell<u64>>,
    token: Token,
    logged: usize,
    stale: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    state: State,
    refusal: Option<AuthorityRefusal>,
    gates: [Result<Token, Denial>; 4],
    metadata: [bool; 2],
    window: (Option<u64>, Option<u64>),
    out: Option<u64>,
    asked: usize,
    detached: u32,
    quarantined: u32,
    late: u64,
}

impl Tenure<'_, '_> {
    fn shown(&self, arena: &super::super::device::BufferArena<TestPlatform>) -> Shown {
        let report = self.volume.authority_report();
        let token = self.token;
        Shown {
            state: report.state,
            refusal: report.refusal,
            gates: [
                Operation::Get,
                Operation::Read,
                Operation::Fill,
                Operation::Reply {
                    lineage: token.lineage,
                },
            ]
            .map(|operation| self.volume.admit_authority(operation, Some(token))),
            metadata: [MetadataKind::CheckpointRoot, MetadataKind::CheckpointUnit]
                .map(|kind| self.volume.metadata_authorized(kind)),
            window: (
                self.volume.authority.machine.window_start(),
                self.volume.authority.machine.window_end(),
            ),
            out: self.volume.authority.report.map(|(_, _, at)| at),
            asked: self.registry.borrow().log.len() - self.logged,
            detached: self.volume.table.report().abandoned,
            quarantined: arena.report(PoolKind::Reservation).quarantined,
            late: self.volume.report().stale - self.stale,
        }
    }

    fn silent(&mut self, now: u64) {
        self.time.set(now);
        self.registry.borrow_mut().budget = Some(0);
        let mut out = Vec::with_capacity(16);
        let _ = self.volume.poll_storage(0, &mut out);
    }

    fn answering(&mut self, now: u64, completions: Option<usize>) {
        self.time.set(now);
        self.registry.borrow_mut().budget = completions;
        ticks(&mut self.volume, &self.control, 1);
    }
}

fn serving<'s, 'a>(
    storage: &'s super::super::Storage<TestPlatform>,
    arena: &'a super::super::device::BufferArena<TestPlatform>,
) -> Tenure<'s, 'a> {
    let bounds = bounds_with(limits(), WINDOW, 0);
    assert_eq!(
        (bounds.report_period(), bounds.report_deadline()),
        (PERIOD, DEADLINE),
        "premise: the fixture's period and deadline"
    );
    let session = crate::storage::next_session();
    let time = Rc::new(Cell::new(START));
    let authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(Clock(Rc::clone(&time))),
        session,
    );
    let (mut volume, control, registry) = attach_reserving(storage, arena, authority);
    open_stepping(
        &mut volume,
        |rounds| rounds < 64,
        |volume| ticks(volume, &control, 1),
    );
    ticks(&mut volume, &control, 1);
    let token = volume.serving_token().expect("the gate issued a token");
    time.set(GOOD);
    ticks(&mut volume, &control, 2);
    let logged = registry.borrow().log.len();
    let stale = volume.report().stale;
    let tenure = Tenure {
        volume,
        control,
        registry,
        time,
        token,
        logged,
        stale,
    };
    assert_eq!(
        tenure.shown(arena),
        open(token, None, 0),
        "premise: the Report submitted at GOOD opened [GOOD, END), and every gate admits, a root command and a \
         checkpoint unit among them"
    );
    assert_eq!(
        tenure.volume.authority_report_counts(),
        counts(2, 2, 0),
        "premise: the gate's Report and the Report of GOOD were submitted and ended"
    );
    tenure
}

fn open(token: Token, out: Option<u64>, asked: usize) -> Shown {
    Shown {
        state: State::Serving,
        refusal: None,
        gates: [Ok(token); 4],
        metadata: [true; 2],
        window: (Some(GOOD), Some(END)),
        out,
        asked,
        detached: 0,
        quarantined: 0,
        late: 0,
    }
}

fn ended(shown: Shown) -> Shown {
    Shown {
        refusal: Some(AuthorityRefusal::ReportTimeout),
        gates: [Err(Denial::WindowExpired); 4],
        metadata: [false; 2],
        ..shown
    }
}

fn write_out<'s, 'a>(
    storage: &'s super::super::Storage<TestPlatform>,
    tenure: &mut Tenure<'s, 'a>,
) -> crate::storage::WritableFill<'s, 'a, TestPlatform> {
    let mut fill = super::super::writable_tests::reserve(storage, &[3; 32], 0, 20).unwrap();
    for piece in [&[3; 20][..], &[]] {
        fill.receive(&mut tenure.volume, piece, &mut ample_io())
            .unwrap();
    }
    assert!(
        fill.progress(&tenure.volume).outstanding_commands > 0,
        "premise: the fill's write is out at the device"
    );
    fill
}

#[test]
fn a_report_answered_262_late_leaves_the_window_open_and_renews_nothing() {
    const ANSWERED: u64 = ASKED + 262;
    let storage = storage_with(|_| {});
    let arena = arena();
    let mut tenure = serving(&storage, &arena);
    let token = tenure.token;
    tenure.silent(ASKED);
    assert_eq!(
        tenure.shown(&arena),
        open(token, Some(ASKED), 1),
        "premise: the Report of ASKED is out"
    );
    let fill = write_out(&storage, &mut tenure);
    let writes = tenure.volume.report();

    tenure.silent(TIMED);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            detached: 1,
            quarantined: 1,
            ..open(token, Some(TIMED), 2)
        },
        "past the first Report's deadline every gate admits inside [GOOD, END), and the second Report is out"
    );
    tenure.silent(FILLED);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            detached: 2,
            quarantined: 2,
            ..open(token, None, 2)
        },
        "past the second Report's deadline the window stands and both reserve buffers are held"
    );

    tenure.answering(ANSWERED, Some(2));
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            late: 2,
            ..open(token, Some(ANSWERED), 3)
        },
        "the two late terminals freed the reserve and moved neither bound of the window, and the third Report \
         went out"
    );
    let progress = fill.progress(&tenure.volume);
    let report = tenure.volume.report();
    assert_eq!(
        (
            progress.failed,
            progress.outstanding_commands,
            report.writes_done - writes.writes_done,
            report.writes_failed - writes.writes_failed,
        ),
        (false, 0, 1, 0),
        "the write that ended Written inside the window completed its units"
    );

    tenure.answering(ANSWERED, None);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            window: (Some(ANSWERED), Some(ANSWERED + WINDOW)),
            late: 2,
            ..open(token, None, 3)
        },
        "the third Report's terminal inside its deadline renewed the window from its own submission"
    );
    drop(fill);
    tenure.volume.close();
}

#[test]
fn a_report_answered_behind_the_window_finds_it_ended_at_its_own_end() {
    let storage = storage_with(|_| {});
    let arena = arena();
    let mut tenure = serving(&storage, &arena);
    let token = tenure.token;
    tenure.silent(ASKED);
    let fill = write_out(&storage, &mut tenure);
    let writes = tenure.volume.report();
    tenure.silent(TIMED);
    tenure.silent(FILLED);
    let held = Shown {
        detached: 2,
        quarantined: 2,
        ..open(token, None, 2)
    };

    tenure.silent(END - 1);
    assert_eq!(
        tenure.shown(&arena),
        held,
        "one sample ahead of END every gate admits, and the two submits moved neither bound of the window"
    );
    tenure.answering(END, Some(0));
    assert_eq!(
        tenure.shown(&arena),
        ended(held),
        "at END every gate refuses, the report names the timeout and the state stays Serving"
    );
    let progress = fill.progress(&tenure.volume);
    let report = tenure.volume.report();
    assert_eq!(
        (
            progress.failed,
            report.writes_done - writes.writes_done,
            report.writes_failed - writes.writes_failed,
        ),
        (true, 0, 1),
        "the write that ended Written at END failed its set"
    );

    tenure.answering(END + 1, Some(2));
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            out: Some(END + 1),
            asked: 3,
            detached: 0,
            quarantined: 0,
            late: 2,
            ..ended(held)
        },
        "the two late terminals behind END opened no window, and the third Report went out"
    );
    tenure.answering(END + 1, None);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            window: (Some(END + 1), Some(END + 1 + WINDOW)),
            late: 2,
            ..open(token, None, 3)
        },
        "the third Report, submitted behind END and answered inside its deadline, opened a window from its \
         own submission"
    );
    drop(fill);
    tenure.volume.close();
}

#[test]
fn a_report_never_answered_ends_admission_at_the_window_s_end_and_keeps_the_tenure() {
    let storage = storage_with(|_| {});
    let arena = arena();
    let mut tenure = serving(&storage, &arena);
    let token = tenure.token;
    tenure.silent(ASKED);
    assert_eq!(
        tenure.volume.authority_report_counts(),
        counts(3, 2, 0),
        "the Report of ASKED is pending: submitted, and neither ended nor given up"
    );
    tenure.silent(TIMED);
    assert_eq!(
        tenure.volume.authority_report_counts(),
        counts(4, 2, 1),
        "the pass gave up the Report of ASKED and the turn submitted the next one"
    );
    let held = Shown {
        detached: 2,
        quarantined: 2,
        ..open(token, None, 2)
    };
    for now in [FILLED, FILLED + PERIOD, END / 2, END - 1] {
        tenure.silent(now);
        assert_eq!(tenure.shown(&arena), held, "{now}: inside [GOOD, END)");
        assert_eq!(
            tenure.volume.authority_report_counts(),
            counts(4, 2, 2),
            "{now}: both Reports of the silence are given up and the full reserve takes no third"
        );
        assert_eq!(
            tenure.volume.authority_report().report_age_us,
            Some(now - GOOD),
            "{now}: the Report age counts from GOOD"
        );
        assert!(
            tenure.volume.authority_report_due(),
            "{now}: a Report is due"
        );
        assert_eq!(
            tenure.volume.submit_report(),
            Err(Unsent::Refused(Refusal::TableFull { abandoned: 2 })),
            "{now}: the two pending Reports hold the reserve"
        );
    }
    for now in [END, END + 1, GOOD + 6 * WINDOW + 1] {
        tenure.silent(now);
        assert_eq!(tenure.shown(&arena), ended(held), "{now}: at or behind END");
        let report = tenure.volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.report_age_us),
            (None, None, Some(now - GOOD)),
            "{now}: the tenure stands and the Report age counts from GOOD"
        );
        assert_eq!(
            (tenure.volume.serving_token(), tenure.volume.is_lost()),
            (Some(token), false),
            "{now}: the token and the device stand"
        );
    }

    let back = GOOD + 6 * WINDOW + 2;
    tenure.answering(back, Some(2));
    tenure.answering(back, None);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            window: (Some(back), Some(back + WINDOW)),
            late: 2,
            ..open(token, None, 3)
        },
        "once the device answers, the next Report that shows the own pair holding opens a window from its \
         own submission"
    );
    assert_eq!(
        tenure.volume.authority_report_counts(),
        counts(5, 3, 2),
        "a late terminal counts in neither, and the Report behind them is submitted and ended"
    );
    tenure.volume.close();
}

fn counts(submitted: u64, ended: u64, given_up: u64) -> ReportCounts {
    ReportCounts {
        submitted,
        ended,
        given_up,
    }
}

fn held_by_another(tenure: &Tenure<'_, '_>) {
    let mut registry = tenure.registry.borrow_mut();
    for entry in &mut registry.entries {
        entry.holder = false;
    }
    registry.entries.push(Registrant {
        cntlid: 11,
        holder: true,
        pair: foreign(),
    });
}

fn deposed(tenure: &Tenure<'_, '_>) -> (State, bool, bool, Option<AuthorityRefusal>) {
    let report = tenure.volume.authority_report();
    (
        report.state,
        matches!(report.withdrawal, Some(Cause::Report(_))),
        report.flip.is_some(),
        report.refusal,
    )
}

const DEPOSED: (State, bool, bool, Option<AuthorityRefusal>) = (
    State::Withdrawn,
    true,
    true,
    Some(AuthorityRefusal::ForeignHigher),
);

#[test]
fn a_report_naming_another_holder_behind_a_late_one_withdraws_at_its_terminal() {
    let storage = storage_with(|_| {});
    let arena = arena();
    let mut tenure = serving(&storage, &arena);
    let token = tenure.token;
    tenure.silent(ASKED);
    held_by_another(&tenure);
    tenure.silent(TIMED);
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            detached: 1,
            quarantined: 1,
            ..open(token, Some(TIMED), 2)
        },
        "between the first Report's timeout and the second Report's terminal every gate admits"
    );
    tenure.answering(TIMED, None);
    assert_eq!(
        deposed(&tenure),
        DEPOSED,
        "the second Report's terminal, inside its deadline, withdraws the tenure with the flip request"
    );
    let shown = tenure.shown(&arena);
    assert_eq!(
        (shown.gates, shown.metadata),
        ([Err(Denial::NotServing(State::Withdrawn)); 4], [false; 2])
    );
    tenure.volume.close();
}

#[test]
fn two_late_answers_naming_another_holder_leave_admission_to_end_at_the_window_s_end() {
    let storage = storage_with(|_| {});
    let arena = arena();
    let mut tenure = serving(&storage, &arena);
    let token = tenure.token;
    tenure.silent(ASKED);
    held_by_another(&tenure);
    tenure.silent(TIMED);
    tenure.silent(FILLED);
    let held = Shown {
        detached: 2,
        quarantined: 2,
        ..open(token, None, 2)
    };
    tenure.silent(END - 1);
    assert_eq!(
        tenure.shown(&arena),
        held,
        "one sample ahead of END every gate admits"
    );
    tenure.silent(END);
    assert_eq!(
        tenure.shown(&arena),
        ended(held),
        "at END every gate refuses and the state stays Serving"
    );

    tenure.answering(END + 1, Some(2));
    assert_eq!(
        tenure.shown(&arena),
        Shown {
            out: Some(END + 1),
            asked: 3,
            detached: 0,
            quarantined: 0,
            late: 2,
            ..ended(held)
        },
        "the two late terminals end custody alone: the window keeps its bounds, the state stays Serving and \
         the third Report goes out"
    );
    assert_eq!(tenure.volume.authority_report().withdrawal, None);
    tenure.answering(END + 1, None);
    assert_eq!(
        deposed(&tenure),
        DEPOSED,
        "the third Report's terminal, inside its deadline, withdraws the tenure with the flip request"
    );
    tenure.volume.close();
}
