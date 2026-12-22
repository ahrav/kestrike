//! The attach gate measures both deadlines on the serving clock: a Register and an Acquire wait up to the driver limits' `preempt_timeout`, and the Report waits up to the Report deadline.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::sim::SimControl;
use super::super::device::{BufferArena, DeviceStatus, ReservationCommand, ReservationLimits};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::test_platform::TestPlatform;
use super::authority::AuthorityRefusal;
use super::gate_fixture::{
    Control, OwnerClock, Reserving, Strategy, arena, gate_log, medium, reserving, storage, ticks,
};
use super::metadata::Phase;
use super::{GateRefusal, GateStep};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::failover::serving::{Cause, Denial, State as Serving};
use crate::storage::{ReserveError, Storage};

/// The serving clock's reading at the attach.
const START: u64 = 10;
/// The Report deadline of [`limits`], in serving-clock microseconds.
const REPORT: u64 = 100;
/// The `preempt_timeout` of [`limits`], more than two Report deadlines.
const PREEMPT: u64 = 250;

fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, REPORT, PREEMPT).unwrap()
}

/// A volume in its attach gate over a reserving driver that delivered its budget of reservation completions.
struct Gate<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    volume: super::Volume<'s, 'a, TestPlatform, Reserving>,
    control: SimControl,
    registry: Control,
    time: Rc<Cell<u64>>,
}

/// What one observation of the gate reads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    outcome: MetadataOutcome,
    /// The step whose command the gate holds outstanding.
    pending: Option<GateStep>,
    readiness: State,
    refusal: Option<AuthorityRefusal>,
    fills: Option<ReserveError>,
    log: Vec<ReservationCommand>,
    medium: usize,
}

impl Seen {
    #[unit_fixture]
    /// The gate waits on `step`'s command: the outcome `Bootstrapping`, the readiness `Detached`, fills refused `Bootstrapping`, the machine before its boundary, the log ending at that command and no medium command.
    fn waiting(step: GateStep) -> Self {
        Self {
            outcome: MetadataOutcome::Bootstrapping,
            pending: Some(step),
            readiness: State::Detached,
            refusal: Some(AuthorityRefusal::Admission(Denial::NotServing(
                Serving::PreBoundary,
            ))),
            fills: Some(ReserveError::Bootstrapping),
            log: gate_log()[..=step as usize].to_vec(),
            medium: 0,
        }
    }

    /// The attach ended `outcome` under `refusal` with no command outstanding at the gate: the readiness `Withheld`, fills refused `Closed`, the log still ending at `step`'s command and no medium command.
    fn ended(step: GateStep, outcome: GateRefusal, refusal: AuthorityRefusal) -> Self {
        Self {
            outcome: MetadataOutcome::Unfenced(outcome),
            pending: None,
            readiness: State::Withheld,
            refusal: Some(refusal),
            fills: Some(ReserveError::Closed),
            log: gate_log()[..=step as usize].to_vec(),
            medium: 0,
        }
    }
}

impl<'s, 'a> Gate<'s, 'a> {
    fn attach(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        delivered: usize,
    ) -> Self {
        let mut gate = Self::unticked(storage, arena, delivered, limits());
        ticks(&mut gate.volume, &gate.control, 8);
        gate
    }

    /// The driver delivers the first `delivered` reservation completions and holds the rest.
    fn unticked(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        delivered: usize,
        limits: ReservationLimits,
    ) -> Self {
        use super::super::volume_fixture::{BUFFER, DEPTH, TICK, device_with};
        let (disk, control) = device_with(7, BUFFER);
        let (disk, registry) = reserving(disk);
        let mut volume = super::Volume::attach(
            storage,
            arena,
            disk.with_limits(limits),
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture_limits(limits),
            DEPTH,
            TICK,
            &mut super::super::ledger::EngineBudget::new(1 << 25),
        )
        .map_err(|(error, _)| error)
        .expect("attach");
        let time = Rc::new(Cell::new(START));
        volume.set_serving_clock(Box::new(OwnerClock {
            strategy: Strategy::Honest {
                offset_us: 0,
                error_us: 0,
            },
            now: Rc::clone(&time),
        }));
        registry.borrow_mut().budget = Some(delivered);
        Self {
            storage,
            volume,
            control,
            registry,
            time,
        }
    }

    /// Sets the serving clock to `elapsed` microseconds past [`START`], ticks twice and reads the gate.
    fn at(&mut self, elapsed: u64) -> Seen {
        self.time.set(START + elapsed);
        ticks(&mut self.volume, &self.control, 2);
        self.seen()
    }

    /// `sampled` and `prepared` are the serving clock's offsets from [`START`], in microseconds, at the `poll_terminals` and the `poll_storage_prepared` of one owner turn.
    fn turn(&mut self, sampled: u64, prepared: u64) -> Seen {
        let mut out = Vec::with_capacity(16);
        self.control.tick(64);
        self.time.set(START + sampled);
        self.volume.poll_terminals(0, &out);
        self.time.set(START + prepared);
        let _ = self.volume.poll_storage_prepared(0, &mut out);
        self.seen()
    }

    fn seen(&self) -> Seen {
        Seen {
            outcome: self.volume.metadata_outcome(),
            pending: match self.volume.metadata.phase {
                Phase::Gate {
                    step,
                    pending: Some(_),
                } => Some(step),
                _ => None,
            },
            readiness: self.volume.readiness(),
            refusal: self.volume.authority_report().refusal,
            fills: self.storage.readiness.fill_refusal(),
            log: self.registry.borrow().log.clone(),
            medium: medium(&self.control),
        }
    }
}

#[unit_fixture]
/// With `step`'s command outstanding, the gate waits through `preempt_timeout`, which outlasts two Report deadlines, and the first tick whose deadline sample lies past it ends the attach `Unfenced(CommandFailed(step))` under a machine still before its boundary. The command's late completion then changes nothing and no gate command follows.
fn ends_past_the_preempt_timeout(step: GateStep) {
    let (storage, arena) = (storage(), arena());
    let mut gate = Gate::attach(&storage, &arena, step as usize);
    assert_eq!(gate.at(0), Seen::waiting(step), "the driver holds {step:?}");
    assert_eq!(gate.at(PREEMPT), Seen::waiting(step), "at the deadline");
    let ended = Seen::ended(
        step,
        GateRefusal::CommandFailed(step),
        AuthorityRefusal::Admission(Denial::NotServing(Serving::PreBoundary)),
    );
    assert_eq!(gate.at(PREEMPT + 1), ended, "past the deadline");
    gate.registry.borrow_mut().budget = None;
    assert_eq!(gate.at(PREEMPT + 2), ended, "after the late completion");
}

#[test]
fn a_register_outstanding_past_the_preempt_timeout_ends_the_attach() {
    ends_past_the_preempt_timeout(GateStep::Register);
}

#[test]
fn an_acquire_outstanding_past_the_preempt_timeout_ends_the_attach() {
    ends_past_the_preempt_timeout(GateStep::Acquire);
}

/// The tick past the Register's deadline applies the Register's completion before its metadata step judges the deadline, so the gate advances. The Acquire's wait starts at its own submit.
#[test]
fn a_register_completed_in_the_tick_past_its_deadline_advances_the_gate() {
    let (storage, arena) = (storage(), arena());
    let mut gate = Gate::attach(&storage, &arena, 0);
    assert_eq!(gate.at(PREEMPT), Seen::waiting(GateStep::Register));
    gate.registry.borrow_mut().budget = Some(1);
    assert_eq!(gate.at(PREEMPT + 1), Seen::waiting(GateStep::Acquire));
    assert_eq!(gate.at(2 * PREEMPT + 1), Seen::waiting(GateStep::Acquire));
    assert_eq!(
        gate.at(2 * PREEMPT + 2).outcome,
        MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Acquire)),
    );
}

#[unit_fixture]
/// `poll_terminals` samples deadlines `PREEMPT` microseconds before `poll_storage_prepared` submits the command for `step`. The serving-clock reading at submission starts the `preempt_timeout` interval.
fn waits_from_a_submit_late_in_its_turn(mut gate: Gate<'_, '_>, step: GateStep) {
    assert_eq!(
        gate.turn(0, PREEMPT),
        Seen::waiting(step),
        "submitted {PREEMPT} µs after the turn's deadline sample"
    );
    assert_eq!(
        gate.at(2 * PREEMPT),
        Seen::waiting(step),
        "at the deadline from the submit"
    );
    assert_eq!(
        gate.at(2 * PREEMPT + 1),
        Seen::ended(
            step,
            GateRefusal::CommandFailed(step),
            AuthorityRefusal::Admission(Denial::NotServing(Serving::PreBoundary)),
        ),
        "past the deadline from the submit"
    );
}

#[test]
fn a_register_submitted_late_in_its_turn_waits_the_preempt_timeout_from_its_submit() {
    let (storage, arena) = (storage(), arena());
    let gate = Gate::unticked(&storage, &arena, 0, limits());
    waits_from_a_submit_late_in_its_turn(gate, GateStep::Register);
}

/// The turn's `poll_terminals` applies the Register's completion, so its `poll_storage_prepared` submits the Acquire.
#[test]
fn an_acquire_submitted_late_in_its_turn_waits_the_preempt_timeout_from_its_submit() {
    let (storage, arena) = (storage(), arena());
    let gate = Gate::attach(&storage, &arena, 0);
    gate.registry.borrow_mut().budget = Some(1);
    waits_from_a_submit_late_in_its_turn(gate, GateStep::Acquire);
}

/// The next deadline pass records the clock fault and ends the attach before the gate sends a command.
#[test]
fn a_submit_reading_below_the_deadline_sample_defers_the_register() {
    let (storage, arena) = (storage(), arena());
    let mut gate = Gate::unticked(&storage, &arena, 0, limits());
    let deferred = gate.turn(1, 0);
    assert_eq!(
        (deferred.outcome, deferred.pending, deferred.log),
        (MetadataOutcome::Bootstrapping, None, Vec::new()),
        "the turn sampled its deadlines 1 µs above the submit's reading"
    );
    let ended = gate.at(0);
    assert_eq!(
        (ended.outcome, ended.refusal, ended.log, ended.medium),
        (
            MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
            Some(AuthorityRefusal::Clock),
            Vec::new(),
            0,
        ),
    );
}

/// The gate's Report keeps the Report deadline, shorter than `preempt_timeout`: the first tick past it ends the attach `Unfenced(AuthorityLost)` with the refusal `ReportTimeout`.
#[test]
fn a_report_outstanding_past_the_report_deadline_ends_the_attach_authority_lost() {
    let (storage, arena) = (storage(), arena());
    let mut gate = Gate::attach(&storage, &arena, 2);
    assert_eq!(gate.at(REPORT), Seen::waiting(GateStep::Report));
    assert_eq!(
        gate.at(REPORT + 1),
        Seen::ended(
            GateStep::Report,
            GateRefusal::AuthorityLost,
            AuthorityRefusal::ReportTimeout,
        ),
    );
}

/// With `preempt_timeout` set to `REPORT / 2`, the gate waits for Report through `REPORT` and ends the attach at `REPORT + 1` with `AuthorityLost` due to `ReportTimeout`.
#[test]
fn a_report_outstanding_past_a_shorter_preempt_timeout_waits_the_report_deadline() {
    let (storage, arena) = (storage(), arena());
    let limits = ReservationLimits::new(8, 2, REPORT, REPORT / 2).unwrap();
    let mut gate = Gate::unticked(&storage, &arena, 2, limits);
    ticks(&mut gate.volume, &gate.control, 8);
    assert_eq!(
        gate.at(REPORT / 2 + 1),
        Seen::waiting(GateStep::Report),
        "past the `preempt_timeout`"
    );
    assert_eq!(
        gate.at(REPORT),
        Seen::waiting(GateStep::Report),
        "at the Report deadline"
    );
    assert_eq!(
        gate.at(REPORT + 1),
        Seen::ended(
            GateStep::Report,
            GateRefusal::AuthorityLost,
            AuthorityRefusal::ReportTimeout,
        ),
        "past the Report deadline"
    );
}

#[unit_fixture]
/// When `overdue` is true, the driver completes `step`'s command with `status` after the gate has reported that the attach ended. The tuple's final flag records whether the serving machine requested a flip.
fn completed_with(
    step: GateStep,
    status: DeviceStatus,
    overdue: bool,
) -> (Seen, Serving, Option<Cause>, bool) {
    let (storage, arena) = (storage(), arena());
    let mut gate = Gate::attach(&storage, &arena, step as usize);
    let mut elapsed = 0;
    if overdue {
        elapsed = PREEMPT + 1;
        let ended = Seen::ended(
            step,
            GateRefusal::CommandFailed(step),
            AuthorityRefusal::Admission(Denial::NotServing(Serving::PreBoundary)),
        );
        assert_eq!(gate.at(elapsed), ended, "past the deadline");
    }
    {
        let mut registry = gate.registry.borrow_mut();
        registry.mutation_status = Some(status);
        registry.budget = None;
    }
    gate.at(elapsed + 1);
    let seen = gate.at(elapsed + 2);
    let report = gate.volume.authority_report();
    (seen, report.state, report.withdrawal, report.flip.is_some())
}

/// For `GateStep::Register` and `GateStep::Acquire`, `RESERVATION_CONFLICT` and `PREEMPT_ABORTED` withdraw the serving machine even after the deadline has ended the attach.
#[test]
fn a_deposing_completion_past_the_deadline_reads_as_one_inside_it() {
    for step in [GateStep::Register, GateStep::Acquire] {
        for code in [RESERVATION_CONFLICT, PREEMPT_ABORTED] {
            let status = DeviceStatus::Nvme(code << 1);
            let inside = completed_with(step, status, false);
            assert_eq!(
                (&inside.0.outcome, inside.0.medium, inside.1),
                (
                    &MetadataOutcome::Unfenced(GateRefusal::CommandFailed(step)),
                    0,
                    Serving::Withdrawn,
                ),
                "{step:?} completed with {code:#x} inside the deadline"
            );
            assert_eq!(
                completed_with(step, status, true),
                inside,
                "{step:?} completed with {code:#x} past the deadline"
            );
        }
    }
}
