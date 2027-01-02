//! WINDOW-WAIT at the attach gate and at the step that opens reads (`storage::volume::fence`): a tenure that
//! displaced another host loads inside its wait and admits no get, read, fill or reply below its close.
//! No case of this module sets a flag: each runs under the default of a test build, which records the close as
//! the product's gate does.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::sim::SimControl;
use super::super::readiness::State as Readiness;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::open_stepping;
use super::gate_fixture::{
    Control, Reserving, arena, attach_reserving, bounds_with, limits, own, pend, ticks,
};
use super::journal_tests::storage_with;
use super::{ServingAuthority, ServingClock};
use crate::failover::evidence::Registrant;
use crate::failover::serving::{Cause, Denial, Machine, MetadataKind, Operation, State, Token};

/// The serving window of the tenure and, by the zone's one `window_us`, of the host it displaced.
const WINDOW: u64 = 10_000;
/// The serving clock's reading behind the displacing preempt.
const SINCE: u64 = 1_000;
/// The reading at which the gate is crossed and the load runs.
const CROSSED: u64 = 1_200;
/// Worked by hand: 10,000 us counted on a clock 226,000 ppm slow last 12,260 us, and a clock 226,000 ppm fast
/// counts 0.774 us in each of them, 15,839.79 in all, so 15,840 is the least count that outlasts the window.
const WAIT: u64 = 15_840;
const CLOSE: u64 = SINCE + WAIT;

/// A serving clock the test sets: `None` is a failed read, and `suspended` a detected suspend.
#[derive(Clone)]
struct Hand {
    now: Rc<Cell<Option<u64>>>,
    suspended: Rc<Cell<bool>>,
}

impl ServingClock for Hand {
    fn now_us(&self) -> Option<u64> {
        self.now.get()
    }

    fn clear_suspend(&mut self) {
        self.suspended.set(false);
    }

    fn suspended(&self) -> bool {
        self.suspended.get()
    }
}

struct Tenure<'s, 'a> {
    volume: super::Volume<'s, 'a, TestPlatform, Reserving>,
    control: SimControl,
    registry: Control,
    clock: Hand,
}

/// A volume over a driver with reservation limits whose authority passes the gate on a pending Report-basis
/// value, as a restart's or a takeover's does, armed with `displaced`. The device's Report shows the own pair as
/// the one holder, and the clock reads `now`.
fn attached<'s, 'a>(
    storage: &'s super::super::Storage<TestPlatform>,
    arena: &'a super::super::device::BufferArena<TestPlatform>,
    displaced: Option<Option<u64>>,
    now: Option<u64>,
) -> Tenure<'s, 'a> {
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let clock = Hand {
        now: Rc::new(Cell::new(now)),
        suspended: Rc::default(),
    };
    let machine = Machine::new(bounds, &session);
    let mut authority = ServingAuthority::new(bounds, machine, Box::new(clock.clone()), session);
    pend(&mut authority, own());
    let authority = match displaced {
        Some(since) => authority.displacing(since),
        None => authority,
    };
    let (volume, control, registry) = attach_reserving(storage, arena, authority);
    {
        let mut registry = registry.borrow_mut();
        registry.rtype = 2;
        registry.entries.push(Registrant {
            cntlid: 10,
            holder: true,
            pair: own(),
        });
    }
    Tenure {
        volume,
        control,
        registry,
        clock,
    }
}

impl Tenure<'_, '_> {
    /// Runs the bootstrap to `Live` at the clock's present reading.
    fn load(&mut self) {
        let Self {
            volume, control, ..
        } = self;
        open_stepping(
            volume,
            |rounds| rounds < 64,
            |volume| ticks(volume, control, 1),
        );
    }

    /// Two ticks at the serving clock's reading `now`.
    fn at(&mut self, now: u64) {
        self.clock.now.set(Some(now));
        ticks(&mut self.volume, &self.control, 2);
    }

    fn token(&self) -> Token {
        self.volume
            .serving_token()
            .expect("the crossing issued a token")
    }

    /// What the gate answers a get, a device read, a fill and a reply on a reading taken now.
    fn gates(&self) -> [Result<Token, Denial>; 4] {
        let token = self.token();
        [
            Operation::Get,
            Operation::Read,
            Operation::Fill,
            Operation::Reply {
                lineage: token.lineage,
            },
        ]
        .map(|operation| self.volume.admit_authority(operation, Some(token)))
    }

    fn state(&self) -> State {
        self.volume.authority_state()
    }
}

/// The finding's cure at the gate. Inside the wait the load runs to `Live` under the Report window while the
/// machine stays `Recovering`, which admits no get, no device read, no fill and no reply. A wait of the window
/// alone, which counts on the displaced owner's clock, would open at `SINCE + WINDOW`; a wait that let fills
/// through would admit the third gate; a compare with the tick's own start would open at the tick past the
/// close; and a compare turned to `<=` would hold the reads at the close itself.
#[test]
fn a_displacing_tenure_loads_inside_its_wait_and_opens_reads_at_its_close_on_the_deadline_sample() {
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, Some(Some(SINCE)), Some(CROSSED));
    tenure.load();
    assert_eq!(
        (tenure.volume.readiness(), tenure.state()),
        (Readiness::Live, State::Recovering),
        "the load ran to `Live`, and the machine stays `Recovering`"
    );
    assert!(
        tenure
            .volume
            .metadata_authorized(MetadataKind::CheckpointRoot),
        "a root command of the load is admitted inside the wait"
    );
    assert_eq!(tenure.volume.window_wait_left(), Some(CLOSE - CROSSED));
    let closed = [Err(Denial::NotServing(State::Recovering)); 4];
    assert_eq!(tenure.gates(), closed, "at the crossing");
    for now in [SINCE + WINDOW, SINCE + WINDOW + 1, CLOSE - 1] {
        tenure.at(now);
        assert_eq!(
            (tenure.state(), tenure.gates()),
            (State::Recovering, closed),
            "at {now}"
        );
    }
    let mut out = Vec::with_capacity(16);
    let _ = tenure.volume.poll_storage(CLOSE + 1_000_000, &mut out);
    assert_eq!(
        (tenure.state(), tenure.gates()),
        (State::Recovering, closed),
        "a tick whose own start lies past the close opens nothing under a serving clock below it"
    );
    tenure.at(CLOSE);
    let token = tenure.token();
    assert_eq!(
        (
            tenure.state(),
            tenure.gates(),
            tenure.volume.window_wait_left()
        ),
        (State::Serving, [Ok(token); 4], None),
        "at the close"
    );
}

/// A tenure that displaced nobody records no close: its machine serves in the tick that reaches `Live`.
#[test]
fn a_tenure_that_displaced_nobody_opens_reads_with_its_load() {
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, None, Some(CROSSED));
    tenure.load();
    ticks(&mut tenure.volume, &tenure.control, 1);
    let token = tenure.token();
    assert_eq!(
        (
            tenure.state(),
            tenure.gates(),
            tenure.volume.authority.closed_until
        ),
        (State::Serving, [Ok(token); 4], None)
    );
}

/// With no reading behind the preempt the gate counts from its own: a failed sample leaves the crossing and the
/// pending value for a later tick, and the reading that crosses starts the count, so the close never lies below
/// the preempt's completion.
#[test]
fn a_gate_with_no_reading_behind_the_preempt_counts_from_its_own_and_defers_while_it_has_none() {
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, Some(None), None);
    ticks(&mut tenure.volume, &tenure.control, 8);
    assert_eq!(
        (
            tenure.state(),
            tenure.volume.authority.pending_fence.is_some(),
            tenure.volume.authority.closed_until,
            tenure.control.admissions()
        ),
        (State::PreBoundary, true, None, 0),
        "no crossing, no close and no medium admission without a reading"
    );
    tenure.clock.now.set(Some(CROSSED));
    ticks(&mut tenure.volume, &tenure.control, 2);
    assert_eq!(
        (tenure.state(), tenure.volume.authority.closed_until),
        (State::Recovering, Some(CROSSED + WAIT)),
        "the count starts at the reading that crossed"
    );
}

/// A Report that stays out across the close renews nothing: the machine enters `Serving` with its window ended,
/// every gate refuses `WindowExpired`, and the first answer waits for the next Report the device answers.
#[test]
fn a_report_that_stays_out_across_the_close_opens_reads_under_no_window() {
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, Some(Some(SINCE)), Some(CROSSED));
    tenure.load();
    tenure.registry.borrow_mut().budget = Some(0);
    tenure.at(CLOSE + WINDOW);
    assert_eq!(
        (tenure.state(), tenure.gates()),
        (State::Serving, [Err(Denial::WindowExpired); 4]),
        "behind the close, with the last window ended and no Report answered"
    );
    tenure.registry.borrow_mut().budget = None;
    tenure.at(CLOSE + WINDOW + 1_000);
    assert_eq!(
        tenure.gates(),
        [Ok(tenure.token()); 4],
        "behind the next Report"
    );
}

/// A failed clock read inside the wait moves no close, and a detected suspend ends the tenure as it ends any
/// `Recovering` one: the close is read on the serving clock's samples alone.
#[test]
fn a_clock_fault_inside_the_wait_keeps_its_close_and_a_suspend_withdraws_the_tenure() {
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, Some(Some(SINCE)), Some(CROSSED));
    tenure.load();
    tenure.clock.now.set(None);
    ticks(&mut tenure.volume, &tenure.control, 2);
    tenure.at(CLOSE - 1);
    assert_eq!(
        (tenure.state(), tenure.volume.authority.closed_until),
        (State::Recovering, Some(CLOSE)),
        "behind a failed read"
    );
    tenure.clock.now.set(None);
    tenure.clock.suspended.set(true);
    ticks(&mut tenure.volume, &tenure.control, 2);
    assert_eq!(
        (tenure.state(), tenure.volume.authority_withdrawal()),
        (State::Withdrawn, Some(Cause::Suspend))
    );
    tenure.at(CLOSE + 1);
    assert_eq!(
        tenure.gates(),
        [Err(Denial::NotServing(State::Withdrawn)); 4]
    );
}

/// A tenure that should withdraw does so ahead of its close. Inside the wait the reservation table loses the
/// own pair, as a later preempt leaves it, and the Report that shows it withdraws the tenure at a reading below
/// the close: the machine judges its Reports while it is `Recovering`, as it does while it serves. The deadline
/// sample that reaches the close then opens nothing.
#[test]
fn a_tenure_whose_report_shows_its_pair_holds_no_more_withdraws_inside_its_wait_ahead_of_its_close()
{
    let (storage, arena) = (storage_with(|_| {}), arena());
    let mut tenure = attached(&storage, &arena, Some(Some(SINCE)), Some(CROSSED));
    tenure.load();
    assert_eq!(tenure.state(), State::Recovering, "inside the wait");
    {
        let mut registry = tenure.registry.borrow_mut();
        registry.entries.clear();
        registry.rtype = 0;
    }
    let mut now = CROSSED;
    while tenure.state() == State::Recovering && now + 100 < CLOSE {
        now += 100;
        tenure.at(now);
    }
    assert!(
        now < CLOSE,
        "the Report was judged below the close, at {now}"
    );
    assert_eq!(
        (tenure.state(), tenure.volume.window_wait_left()),
        (State::Withdrawn, None),
        "the withdrawal: {:?}",
        tenure.volume.authority_withdrawal()
    );
    tenure.at(CLOSE);
    assert_eq!(
        tenure.gates(),
        [Err(Denial::NotServing(State::Withdrawn)); 4],
        "the close opens nothing"
    );
}
