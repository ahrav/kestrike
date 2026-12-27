//! "the gate pass admits the driver's medium commands exactly once, after that Report and
//! before the first medium command, and a gate that is refused, whose completions are withheld, that loses
//! its authority or device, or that never runs admits nothing, while a gate that passes under a withdrawn
//! storage admits once with no medium command following".
//!
//! Every test attaches a volume over the reserving driver of `gate_fixture` on fresh simulated media and
//! reads the driver's admission log. The driver appends one entry for each admission the volume grants:
//! the reservation commands logged when the admission came, and whether a medium command had already been
//! submitted. The gate's own commands are Register, Acquire and Report, so an admission after the gate's
//! Report and before the first medium command is the entry (3, false).
//!
//! Each run decides what it saw into a `Seen`, and the test asserts on that value. An assertion whose
//! message starts with "premise" checks that the run reached the state the property speaks of; every
//! other assertion judges the property.

use super::super::device::sim::SimControl;
use super::super::device::{DeviceStatus, RefusalReason, ReservationCommand};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::fixture_format;
use super::gate_fixture::{
    Control, Reserving, arena, attach_reserving, foreign, gate_log, medium, own, storage, ticks,
};
use super::{GateRefusal, GateStep, ServingAuthority};
use crate::failover::evidence::Registrant;
use crate::failover::serving::{Cause, Event};

/// The one admission of a gate that passed through its three commands: three reservation commands logged,
/// no medium command before it.
const AFTER_THE_REPORT: [(usize, bool); 1] = [(3, false)];

/// The volume over the reserving driver.
type Gated<'s, 'a> = super::Volume<'s, 'a, TestPlatform, Reserving>;

/// What one run showed when it was read.
#[derive(Debug)]
struct Seen {
    /// The driver's admission log.
    admissions: Vec<(usize, bool)>,
    /// Every reservation command the driver logged.
    log: Vec<ReservationCommand>,
    /// Medium commands the simulated device accepted or refused.
    captured: usize,
    /// Medium commands submitted to the reserving driver.
    submitted: usize,
    outcome: MetadataOutcome,
    readiness: State,
    lost: bool,
}

impl Seen {
    /// Whether no medium command reached the driver or the device.
    fn no_medium(&self) -> bool {
        self.captured == 0 && self.submitted == 0
    }
}

fn seen(volume: &Gated<'_, '_>, control: &SimControl, registry: &Control) -> Seen {
    let registry = registry.borrow();
    Seen {
        admissions: registry.admissions.clone(),
        log: registry.log.clone(),
        captured: medium(control),
        submitted: registry.medium,
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        lost: volume.is_lost(),
    }
}

/// Attaches under `authority`, lets `plant` set the registry, ticks the volume `rounds` times and reads it.
fn gate_run(authority: ServingAuthority, plant: impl FnOnce(&Control), rounds: usize) -> Seen {
    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    plant(&registry);
    ticks(&mut volume, &control, rounds);
    seen(&volume, &control, &registry)
}

/// A gate whose Register, Acquire and Report all complete admits once, with the three gate commands logged
/// and no medium command before it; the probes of the root slots follow. After the format and the open the
/// log still holds that one entry.
#[test]
fn a_passing_gate_admits_once_after_its_report_and_before_the_first_medium_command() {
    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    ticks(&mut volume, &control, 32);
    let passed = seen(&volume, &control, &registry);
    let formatted = volume.format_from(fixture_format).is_ok();
    ticks(&mut volume, &control, 32);
    let opened = seen(&volume, &control, &registry);
    drop(volume);

    assert_eq!(
        passed.log[..3],
        gate_log(),
        "premise: the gate issued Register, Acquire and Report: {passed:?}"
    );
    assert_eq!(
        (passed.outcome, passed.readiness),
        (MetadataOutcome::Unformatted, State::Loading),
        "premise: the gate passed and the bootstrap read the fresh media: {passed:?}"
    );
    assert!(
        passed.captured > 0 && passed.submitted > 0,
        "premise: medium commands followed the gate: {passed:?}"
    );
    assert_eq!(
        passed.admissions, AFTER_THE_REPORT,
        "the gate pass admits exactly once, after the Report and before the first medium command: {passed:?}"
    );
    assert!(
        formatted && opened.outcome == MetadataOutcome::Open && opened.captured > passed.captured,
        "premise: the volume formatted and opened with more medium commands: {opened:?}"
    );
    assert_eq!(
        opened.admissions, AFTER_THE_REPORT,
        "the format and the open admit nothing more: {opened:?}"
    );
}

/// A gate whose completions stop after 0, 1 or 2 of its commands waits with an empty admission log and no
/// medium command, however long the volume ticks.
#[test]
fn a_gate_whose_completions_are_withheld_admits_nothing() {
    for delivered in 0..3 {
        let waiting = gate_run(
            ServingAuthority::fixture(),
            |registry| registry.borrow_mut().budget = Some(delivered),
            32,
        );
        assert_eq!(
            waiting.log,
            gate_log()[..=delivered],
            "premise: {delivered} completions delivered, the next gate command outstanding: {waiting:?}"
        );
        assert_eq!(
            (waiting.outcome, waiting.readiness),
            (MetadataOutcome::Bootstrapping, State::Detached),
            "premise: the gate waits after {delivered} completions: {waiting:?}"
        );
        assert!(
            waiting.admissions.is_empty() && waiting.no_medium(),
            "a gate whose completions are withheld after {delivered} admits nothing: {waiting:?}"
        );
    }
}

/// How one refused gate is planted, and the refusal it ends with.
struct Refused {
    name: &'static str,
    plant: fn(&Control),
    refusal: GateRefusal,
}

fn foreign_row(holder: bool) -> Registrant {
    Registrant {
        cntlid: 20,
        holder,
        pair: foreign(),
    }
}

/// A gate that is refused ends the attach `Unfenced` with an empty admission log and no medium command:
/// a Report that shows a foreign holder or a foreign registrant, a Report that fails, an Acquire that
/// conflicts with a prior holder, and a Register whose submit the driver refuses.
#[test]
fn a_refused_gate_admits_nothing() {
    let cases = [
        Refused {
            name: "the Report shows a foreign holder",
            plant: |registry| registry.borrow_mut().after_acquire = Some(foreign_row(true)),
            refusal: GateRefusal::ForeignHolder,
        },
        Refused {
            name: "the Report shows a foreign registrant",
            plant: |registry| registry.borrow_mut().after_acquire = Some(foreign_row(false)),
            refusal: GateRefusal::ForeignRegistrant,
        },
        Refused {
            name: "the Report completes with a failure",
            plant: |registry| {
                registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x6 << 1));
            },
            refusal: GateRefusal::CommandFailed(GateStep::Report),
        },
        Refused {
            name: "the Acquire conflicts with a prior holder",
            plant: |registry| {
                let mut registry = registry.borrow_mut();
                registry.entries.push(foreign_row(true));
                registry.rtype = 2;
            },
            refusal: GateRefusal::CommandFailed(GateStep::Acquire),
        },
        Refused {
            name: "the driver refuses the Register's submit",
            plant: |registry| registry.borrow_mut().refuse = Some(RefusalReason::InvalidRange),
            refusal: GateRefusal::CommandFailed(GateStep::Register),
        },
    ];
    for case in cases {
        let ended = gate_run(ServingAuthority::fixture(), case.plant, 32);
        assert_eq!(
            ended.outcome,
            MetadataOutcome::Unfenced(case.refusal),
            "premise: {}: the gate is refused: {ended:?}",
            case.name
        );
        assert!(
            ended.admissions.is_empty() && ended.no_medium(),
            "{}: a refused gate admits nothing: {ended:?}",
            case.name
        );
    }
}

/// A gate whose serving machine expires, withdraws or closes while the Register, the Acquire or the Report
/// is outstanding ends `Unfenced(AuthorityLost)` with an empty admission log and no medium command, also
/// once the outstanding command and a sole own-holder Report are delivered.
#[test]
fn a_gate_that_loses_its_authority_admits_nothing() {
    for delivered in 0..3 {
        for event in [
            Event::Expire { now: 0 },
            Event::Withdraw(Cause::Planned),
            Event::Close,
        ] {
            let arena = arena();
            let storage = storage();
            let (mut volume, control, registry) =
                attach_reserving(&storage, &arena, ServingAuthority::fixture());
            registry.borrow_mut().budget = Some(delivered);
            ticks(&mut volume, &control, 8);
            let before = seen(&volume, &control, &registry);
            let _ = volume.authority_event(event);
            registry.borrow_mut().budget = None;
            ticks(&mut volume, &control, 8);
            let ended = seen(&volume, &control, &registry);
            drop(volume);

            let case = format!("{delivered} completions delivered, then {event:?}");
            assert_eq!(
                (before.outcome, before.log.as_slice()),
                (MetadataOutcome::Bootstrapping, &gate_log()[..=delivered]),
                "premise: {case}: the gate was waiting when the authority went: {before:?}"
            );
            assert_eq!(
                (ended.outcome, ended.log.as_slice()),
                (
                    MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
                    &gate_log()[..=delivered]
                ),
                "premise: {case}: the gate ended for its authority and issued nothing more: {ended:?}"
            );
            assert!(
                before.admissions.is_empty() && before.no_medium(),
                "{case}: the waiting gate admitted nothing: {before:?}"
            );
            assert!(
                ended.admissions.is_empty() && ended.no_medium(),
                "{case}: a gate that loses its authority admits nothing: {ended:?}"
            );
        }
    }
}

/// A gate whose driver refuses a gate submit for the device's loss loses the volume with an empty admission
/// log and no medium command: at the Register, and at the Report once the Register and the Acquire
/// completed.
#[test]
fn a_gate_that_loses_its_device_admits_nothing() {
    let at_register = gate_run(
        ServingAuthority::fixture(),
        |registry| registry.borrow_mut().refuse = Some(RefusalReason::DeviceGone),
        8,
    );
    assert!(
        at_register.lost && at_register.log.is_empty(),
        "premise: the Register's submit lost the volume: {at_register:?}"
    );
    assert!(
        at_register.admissions.is_empty() && at_register.no_medium(),
        "a gate that loses its device at the Register admits nothing: {at_register:?}"
    );

    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    registry.borrow_mut().budget = Some(1);
    ticks(&mut volume, &control, 8);
    let before = seen(&volume, &control, &registry);
    {
        let mut registry = registry.borrow_mut();
        registry.refuse = Some(RefusalReason::DeviceGone);
        registry.budget = None;
    }
    ticks(&mut volume, &control, 8);
    let at_report = seen(&volume, &control, &registry);
    drop(volume);

    assert_eq!(
        (before.lost, before.log.as_slice()),
        (false, &gate_log()[..2]),
        "premise: the Acquire is outstanding and the device is there: {before:?}"
    );
    assert_eq!(
        (at_report.lost, at_report.log.as_slice()),
        (true, &gate_log()[..2]),
        "premise: the Acquire completed and the Report's submit lost the volume: {at_report:?}"
    );
    assert!(
        at_report.admissions.is_empty() && at_report.no_medium(),
        "a gate that loses its device at the Report admits nothing: {at_report:?}"
    );
}

/// A gate that never runs admits nothing: a standby's authority holds no token and carries no fencing
/// boundary, so the volume issues no gate command, and the admission log stays empty with no medium command.
#[test]
fn a_gate_that_never_runs_admits_nothing() {
    let standby = gate_run(ServingAuthority::fixture_standby(), |_| {}, 32);
    assert!(
        standby.log.is_empty() && standby.outcome == MetadataOutcome::Bootstrapping,
        "premise: the gate issued no command and the attach waits: {standby:?}"
    );
    assert!(
        standby.admissions.is_empty() && standby.no_medium(),
        "a gate that never runs admits nothing: {standby:?}"
    );
}

/// A gate whose Report passes after `Storage::withdraw` withdrew readiness admits once, after the Report,
/// and no medium command follows: the readiness word stays `Withheld`.
#[test]
fn a_gate_that_passes_under_a_withdrawn_storage_admits_once_with_no_medium_command_following() {
    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    registry.borrow_mut().budget = Some(2);
    ticks(&mut volume, &control, 8);
    let before = seen(&volume, &control, &registry);
    let _ = storage.withdraw();
    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 32);
    let after = seen(&volume, &control, &registry);
    drop(volume);

    assert_eq!(
        (before.log.as_slice(), before.readiness),
        (&gate_log()[..], State::Detached),
        "premise: the Report is outstanding when the storage withdraws: {before:?}"
    );
    assert!(
        before.admissions.is_empty() && before.no_medium(),
        "the gate admits nothing before its Report: {before:?}"
    );
    assert_eq!(
        (after.outcome, after.readiness),
        (MetadataOutcome::Bootstrapping, State::Withheld),
        "premise: the storage stays withdrawn and the bootstrap stopped: {after:?}"
    );
    assert_eq!(
        after.admissions, AFTER_THE_REPORT,
        "a gate that passes under a withdrawn storage admits once: {after:?}"
    );
    assert!(
        after.no_medium(),
        "no medium command follows the admission under a withdrawn storage: {after:?}"
    );
}

/// An authority that carries a fencing boundary passes the gate with no gate command: one admission, with
/// no reservation command logged and no medium command before it, and the readiness word moves to
/// `Loading`. The fixture's machine holds no token, so the only reservation command it issues afterwards is
/// its own Report.
#[test]
fn an_authority_that_carries_a_fencing_boundary_admits_once_with_no_reservation_command_logged() {
    let held_by_own = |registry: &Control| {
        let mut registry = registry.borrow_mut();
        registry.rtype = 2;
        registry.entries.push(Registrant {
            cntlid: 10,
            holder: true,
            pair: own(),
        });
    };
    let crossed = gate_run(ServingAuthority::fixture_pre_boundary(), held_by_own, 32);
    assert!(
        crossed
            .log
            .iter()
            .all(|command| matches!(command, ReservationCommand::Report { .. })),
        "premise: the gate issued no Register and no Acquire: {crossed:?}"
    );
    assert_eq!(
        crossed.readiness,
        State::Loading,
        "premise: the gate passed under the carried boundary: {crossed:?}"
    );
    assert_eq!(
        crossed.admissions,
        [(0, false)],
        "the carried boundary admits exactly once, before any reservation or medium command: {crossed:?}"
    );
}
