//! A disk with an attach authority withholds every read and write at the one data-submit
//! boundary, the startup canary included, until the volume's gate pass admits medium commands
//! over the arena range the reservation gate verified; admission before that gate opens
//! nothing.
//!
//! Every test builds a fresh scripted driver (`SpdkDisk::<Scripted>`) over a ready arena
//! registration. The attach authority is built in memory from a fresh local record, and the
//! gate value is `Fenced::assumed_for` the authority's pair. A run brings the driver to one
//! step, submits a read and a write of 4 KiB at the volume's start, runs the startup canary,
//! and records each answer, the calls the scripted native layer logged and the completions the
//! driver delivered. It asserts after the driver has stopped and detached.
//!
//! The closed steps are the attached driver, `Disk::admit_medium` before `enable_reservations`,
//! `enable_reservations` alone, and `enable_reservations` with a gate value for another pair.
//! One more closed step marks the arena range verified through the test seam `mark_verified`,
//! so the authority's gate is the only clause left between a read or write and the device. At
//! each closed step the driver must still withhold, the read, the write and the canary must
//! refuse `NotVerified`, and the native layer must have logged no call. After
//! `enable_reservations` and the gate pass the driver must no longer withhold, and the read and
//! the write must reach the device and complete.
//!
//! The last test is a driver that took no authority: its canary reads at once, and a read and a
//! write over the range the canary verified complete.

use std::time::Duration;

use super::disk::{CanaryError, SpdkDisk};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, limits};
use crate::bind::AttachAuthority;
use crate::failover::record::{Binding, LocalRecord};
use crate::native::{Environment, registration_tests};
use crate::storage::device::disk::{CommandToken, CompletionSink, DmaRange};
use crate::storage::gate_fixture::{foreign, own};
use crate::storage::{
    Classification, DeviceRange, Disk, Fenced, PoolKind, QuiesceStatus, RefusalReason,
};

/// The length of every command of these tests.
const LEN: u32 = 4096;

/// An attach authority for the fixture's own pair, built in memory: no state directory is written.
fn authority() -> AttachAuthority {
    let binding = Binding {
        instance: "i-0123456789abcdef0".into(),
        volume: "vol-0123456789abcdef0".into(),
        attachment: "attach-1".into(),
    };
    let pair = own();
    let record = LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes())).unwrap();
    AttachAuthority::of(
        record,
        crate::bind::mappings_tests::sample(None).nvme.unwrap(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The authority is installed and nothing else happened.
    Attached,
    /// `admit_medium` with the own gate value, before `enable_reservations`.
    AdmittedBeforeReservations,
    /// `enable_reservations` and no admission.
    ReservationsAlone,
    /// `enable_reservations`, then `admit_medium` with a gate value for another pair.
    ForeignGate,
    /// The test seam `mark_verified` installs a data range, with no admission.
    MarkedVerified,
    /// `enable_reservations`, then `admit_medium` with the own gate value: the volume's gate pass.
    GatePass,
    /// A driver that took no authority.
    NoAuthority,
}

/// The canary's outcome: it read, a submit refusal, or another error.
#[derive(Debug, PartialEq, Eq)]
enum Canary {
    Read,
    Refused(RefusalReason),
    Other,
}

#[derive(Debug)]
struct Seen {
    /// The authority installed is the pair the gate value names: the premise of the own gate value.
    own_pair: bool,
    withheld: bool,
    read: Result<(), RefusalReason>,
    write: Result<(), RefusalReason>,
    /// The canary's outcome, or `None` at the step that does not run it.
    canary: Option<Canary>,
    /// Every call the scripted native layer logged before the stop.
    calls: Vec<Call>,
    /// The class of each completion the driver delivered for the read and the write.
    completed: Vec<Classification>,
    /// The driver stopped and detached.
    detached: bool,
}

fn scenario(step: Step) -> Seen {
    SCRIPT.take();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    // Attached addresses are reserved process-wide, so each step, which runs once, attaches its own.
    let address = format!("scripted:authority-withholds-medium:{step:?}");
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(&address, limits(8), &mut registration);
    let gate = Fenced::assumed_for(own());
    if step != Step::NoAuthority {
        disk.set_authority(authority());
    }
    let own_pair = disk.own() == own();
    let first = arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = arena.acquire(PoolKind::ReadResponse).unwrap();
    let (read_memory, write_memory) = (first.range(LEN).unwrap(), second.range(LEN).unwrap());
    match step {
        Step::Attached | Step::NoAuthority => {}
        Step::AdmittedBeforeReservations => disk.admit_medium(&gate),
        Step::ReservationsAlone => disk.enable_reservations(&registration).unwrap(),
        Step::ForeignGate => {
            disk.enable_reservations(&registration).unwrap();
            disk.admit_medium(&Fenced::assumed_for(foreign()));
        }
        Step::MarkedVerified => disk.mark_verified(read_memory),
        Step::GatePass => {
            disk.enable_reservations(&registration).unwrap();
            disk.admit_medium(&gate);
        }
    }
    let withheld = disk.medium_withheld();

    let run_canary = |disk: &mut SpdkDisk<'_, Scripted>| {
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        match disk.canary(&registration, buffer, Duration::from_secs(1)) {
            Ok(_) => Canary::Read,
            Err(CanaryError::Refused(refusal)) => Canary::Refused(refusal.reason),
            Err(_) => Canary::Other,
        }
    };
    let submit = |disk: &mut SpdkDisk<'_, Scripted>, write: bool, token: u64, memory: DmaRange| {
        let device = DeviceRange::new(0, memory.byte_len()).unwrap();
        // SAFETY: a refused command keeps the exclusive buffer with the caller, and an admitted one holds it until
        // its terminal is picked below; both buffers live to the end of this function.
        let answer = unsafe {
            if write {
                disk.submit_write(CommandToken::from_raw(token), device, memory)
            } else {
                disk.submit_read(CommandToken::from_raw(token), device, memory)
            }
        };
        answer.map_err(|refusal| refusal.reason)
    };
    // The driver without an authority has no data range until its canary read, so its canary comes first. The
    // other steps run the canary last, because it runs only with no command accepted; the gate pass skips it.
    let mut canary = None;
    if step == Step::NoAuthority {
        canary = Some(run_canary(&mut disk));
    }
    let read = submit(&mut disk, false, 41, read_memory);
    let write = submit(&mut disk, true, 42, write_memory);
    let accepted = usize::from(read.is_ok()) + usize::from(write.is_ok());
    if step != Step::NoAuthority && step != Step::GatePass {
        canary = Some(run_canary(&mut disk));
    }
    let mut done = Vec::with_capacity(2);
    for _ in 0..16 {
        if done.len() == accepted {
            break;
        }
        disk.pick_completions(&mut CompletionSink::new(&mut done, 2));
    }
    let calls = calls();
    let completed = done.iter().map(|done| done.status.classify(LEN)).collect();

    let mut stopped = false;
    for _ in 0..4 {
        if disk.quiesce() == QuiesceStatus::Stopped {
            stopped = true;
            break;
        }
    }
    let detached = stopped
        && disk
            .stop_proof()
            .is_some_and(|proof| registration.device_stopped(proof).is_ok())
        && disk
            .detach(&registration_tests::undone(registration))
            .is_ok();
    Seen {
        own_pair,
        withheld,
        read,
        write,
        canary,
        calls,
        completed,
        detached,
    }
}

/// The clauses of a closed step: the driver withholds, the read, the write and the canary refuse `NotVerified`,
/// and no call reached the scripted native layer.
fn closed(step: Step) {
    let seen = scenario(step);
    assert!(
        seen.own_pair,
        "premise: the authority's pair is the gate value's, {step:?} {seen:?}"
    );
    assert!(seen.withheld, "{step:?}: the authority withholds, {seen:?}");
    assert_eq!(
        (seen.read, seen.write),
        (
            Err(RefusalReason::NotVerified),
            Err(RefusalReason::NotVerified)
        ),
        "{step:?}: a read and a write refuse NotVerified, {seen:?}"
    );
    assert_eq!(
        seen.canary,
        Some(Canary::Refused(RefusalReason::NotVerified)),
        "{step:?}: the canary under an authority refuses NotVerified, {seen:?}"
    );
    assert_eq!(
        seen.calls,
        [],
        "{step:?}: no refused command reaches the device, {seen:?}"
    );
    assert_eq!(seen.completed, [], "{step:?}: {seen:?}");
    assert!(
        seen.detached,
        "{step:?}: the driver stopped and detached, {seen:?}"
    );
}

#[unit_fixture]
/// How many submits the scripted native layer logged.
fn submits(seen: &Seen) -> usize {
    seen.calls
        .iter()
        .filter(|call| **call == Call::Submit)
        .count()
}

#[test]
fn the_attached_authority_driver_refuses_the_canary_a_read_and_a_write_with_no_device_call() {
    closed(Step::Attached);
}

#[test]
fn an_admission_before_the_reservation_gate_opens_nothing() {
    closed(Step::AdmittedBeforeReservations);
}

#[test]
fn the_reservation_gate_alone_and_a_gate_value_for_another_pair_open_nothing() {
    closed(Step::ReservationsAlone);
    closed(Step::ForeignGate);
}

#[test]
fn an_authority_withholds_a_read_and_a_write_over_a_range_already_marked_verified() {
    closed(Step::MarkedVerified);
}

#[test]
fn after_the_reservation_gate_and_the_gate_pass_a_read_and_a_write_reach_the_device_and_complete() {
    let seen = scenario(Step::GatePass);
    assert!(
        seen.own_pair,
        "premise: the authority's pair is the gate value's, {seen:?}"
    );
    assert!(!seen.withheld, "the gate pass admits, {seen:?}");
    assert_eq!((seen.read, seen.write), (Ok(()), Ok(())), "{seen:?}");
    assert_eq!(
        submits(&seen),
        2,
        "the admitted read and write reach the device, {seen:?}"
    );
    assert_eq!(seen.completed, [Classification::Success; 2], "{seen:?}");
    assert!(seen.detached, "{seen:?}");
}

#[test]
fn sibling_a_driver_without_an_authority_reads_its_canary_at_once() {
    let seen = scenario(Step::NoAuthority);
    assert!(!seen.withheld, "{seen:?}");
    assert_eq!(seen.canary, Some(Canary::Read), "{seen:?}");
    assert_eq!((seen.read, seen.write), (Ok(()), Ok(())), "{seen:?}");
    assert_eq!(
        submits(&seen),
        3,
        "the canary, the read and the write reach the device, {seen:?}"
    );
    assert_eq!(seen.completed, [Classification::Success; 2], "{seen:?}");
    assert!(seen.detached, "{seen:?}");
}
