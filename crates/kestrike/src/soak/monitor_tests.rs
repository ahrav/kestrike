use std::num::NonZeroU8;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::*;
use crate::storage::owner_fixture::{
    Device, SimControl, SimDisk, TestPlatform, arena_on, heap_storage_on, last_read,
};
use crate::storage::{BufferArena, CommandToken, ControlRefusal};

const B_READ: Duration = Duration::from_micros(100);
const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5eed,
    keys: NonZeroU8::new(4).unwrap(),
    body_cap: 100,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    patience: B_READ,
};

pub(super) type SimSoak<'s, 'a> = Soak<'s, 'a, TestPlatform, SimDisk, Vec<u8>>;

pub(super) fn fixture() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (
        heap_storage_on(512 << 10, 64 << 10),
        arena_on(TestPlatform::heap(4096), 16, 8),
    )
}

fn soak<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (SimSoak<'s, 'a>, SimControl) {
    soak_of(storage, arena, 2)
}

fn soak_of<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    published: u8,
) -> (SimSoak<'s, 'a>, SimControl) {
    let Device { volume, control } = Device::new(storage, arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(
        storage,
        volume,
        reader,
        SoakConfig {
            patience: Duration::from_secs(10),
            ..CONFIG
        },
        Vec::new(),
    );
    soak.device = Some(control.clone());
    soak.clock = Some(super::stepped::Stepped::still(10));
    for n in 0..published {
        soak.fill(n).unwrap();
        for _ in 0..100 {
            control.tick(64);
            let mut events = Vec::with_capacity(8);
            soak.volume.poll_storage(10, &mut events);
            assert!(events.is_empty());
            soak.advance();
            if soak.published[n as usize].is_some() {
                break;
            }
        }
        assert!(soak.published[n as usize].is_some());
    }
    soak.witness_serving();
    soak.config.patience = B_READ;
    assert_eq!(soak.failure(), None);
    (soak, control)
}

fn held(soak: &mut SimSoak<'_, '_>, control: &SimControl, n: u8) -> CommandToken {
    soak.read(n).unwrap();
    let token = last_read(control).unwrap();
    control.try_hold(token).unwrap();
    let read = soak.reads.last().unwrap();
    assert_eq!(read.admitted_at, 10);
    assert_eq!(read.deadline, 110);
    token
}

fn monitored(soak: &SimSoak<'_, '_>) -> (Option<SoakFailure>, (u64, u64, u64)) {
    (soak.failure(), (soak.cancelled, soak.stalled, soak.missing))
}

fn closed(soak: SimSoak<'_, '_>, failure: Option<SoakFailure>) -> Option<SoakFailure> {
    let ended = soak.close();
    assert_eq!(ended.failure, failure);
    ended.failure
}

fn unsolicited_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let token = held(&mut soak, &control, 0);
    let read = &soak.reads[0];
    let (run, id, op) = (read.run, read.id, read.op);
    assert_eq!(read.cancellation, None);
    assert_eq!(soak.volume.cancel_read(op), Ok(()));
    soak.poll();
    assert_eq!(
        monitored(&soak),
        (Some(SoakFailure::Cancelled { run, id, op }), (1, 0, 0))
    );
    assert!(soak.reads.is_empty());
    assert_eq!(control.pending(), 1);
    assert_eq!(control.try_hold(token), Ok(()));
    assert_eq!(soak.volume.table_report().abandoned, 1);
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::Cancelled { run, id, op }));
    ended.failure
}

fn requested_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let token = held(&mut soak, &control, 0);
    let op = soak.reads[0].op;
    soak.cancel(0);
    assert_eq!(soak.reads[0].cancellation, Some(Ok(())));
    assert_eq!(soak.reads[0].op, op);
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(monitored(&soak), (None, (0, 0, 0)));
    assert_eq!(control.pending(), 1);
    assert_eq!(control.try_hold(token), Ok(()));
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    ended.failure
}

fn other_read_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let first = held(&mut soak, &control, 0);
    let second = held(&mut soak, &control, 1);
    let (run, id, op) = (soak.reads[0].run, soak.reads[0].id, soak.reads[0].op);
    assert_ne!(soak.reads[1].id, id);
    assert_ne!(soak.reads[1].op, op);
    soak.cancel(1);
    assert_eq!(soak.reads[1].cancellation, Some(Ok(())));
    assert_eq!(soak.reads[0].cancellation, None);
    assert_eq!(soak.volume.cancel_read(op), Ok(()));
    soak.poll();
    assert!(soak.reads.is_empty());
    let cancelled = Some(SoakFailure::Cancelled { run, id, op });
    assert_eq!(monitored(&soak), (cancelled, (1, 0, 0)));
    control.release(first);
    control.release(second);
    soak.config.patience = Duration::from_secs(1);
    closed(soak, cancelled)
}

fn stalled_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let token = held(&mut soak, &control, 0);
    let (run, id, op) = (soak.reads[0].run, soak.reads[0].id, soak.reads[0].op);
    soak.read(1).unwrap();
    let other_id = soak.reads[1].id;
    soak.clock = Some(super::stepped::Stepped::still(109));
    soak.poll();
    assert!(soak.reads.iter().all(|read| read.id != other_id));
    assert_eq!(monitored(&soak), (None, (0, 0, 0)));
    soak.clock = Some(super::stepped::Stepped::still(110));
    soak.poll();
    assert_eq!(
        monitored(&soak),
        (
            Some(SoakFailure::Stalled {
                run,
                id,
                op,
                deadline: 110
            }),
            (0, 1, 0)
        )
    );
    assert_eq!(soak.reads[0].id, id);
    assert_eq!(soak.reads[0].cancellation, None);
    assert!(soak.reads[0].stalled);
    assert_eq!(control.pending(), 1);
    assert_eq!(control.try_hold(token), Ok(()));
    assert_eq!(soak.volume.table_report().pending, 1);
    soak.poll();
    assert_eq!(soak.stalled, 1);
    soak.cancel(0);
    soak.poll();
    assert_eq!(control.pending(), 1);
    assert_eq!(control.try_hold(token), Ok(()));
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Stalled {
            run,
            id,
            op,
            deadline: 110
        })
    );
    assert!(
        String::from_utf8(ended.receipt)
            .unwrap()
            .contains("\"stalled\": 1")
    );
    ended.failure
}

fn other_key_case() -> Option<SoakFailure> {
    let storage = heap_storage_on(5 * crate::storage::IO_UNIT, 100);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut soak, _) = soak(&storage, &arena);
    let target = soak.published[1].unwrap();
    soak.poll();
    assert_eq!(storage.maintain_totals().evicted, 1);
    assert!(matches!(
        soak.reader.lookup(&key(0), TRIES, &mut budget()),
        Err(LookupError::Missing)
    ));
    assert_eq!(
        soak.reader
            .lookup(&key(1), TRIES, &mut budget())
            .unwrap()
            .id(),
        target.allocation
    );
    let target_resident = soak.published[1].unwrap().resident;
    let other_resident = soak.published[0].unwrap().resident;
    storage.invalidate(&key(1), TRIES, &mut budget()).unwrap();
    assert!(matches!(
        soak.reader.lookup(&key(1), TRIES, &mut budget()),
        Err(LookupError::Missing)
    ));
    assert!(soak.lookup(1).is_none());
    let missing = Some(SoakFailure::Missing {
        key: 1,
        generation: target.generation,
    });
    assert_eq!(monitored(&soak), (missing, (0, 0, 1)));
    assert!(target_resident);
    assert!(!other_resident);
    assert!(soak.published[1].is_none());
    closed(soak, missing)
}

fn target_eviction_case() -> Option<SoakFailure> {
    let storage = heap_storage_on(5 * crate::storage::IO_UNIT, 100);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut soak, _) = soak(&storage, &arena);
    let other = soak.published[1].unwrap();
    soak.poll();
    assert_eq!(storage.maintain_totals().evicted, 1);
    let other_resident = soak.published[1].unwrap().resident;
    assert_eq!(
        soak.reader
            .lookup(&key(1), TRIES, &mut budget())
            .unwrap()
            .id(),
        other.allocation
    );
    let target_resident = soak.published[0].unwrap().resident;
    assert!(matches!(
        soak.reader.lookup(&key(0), TRIES, &mut budget()),
        Err(LookupError::Missing)
    ));
    assert!(soak.lookup(0).is_none());
    assert_eq!(monitored(&soak), (None, (0, 0, 0)));
    assert!(!target_resident);
    assert!(other_resident);
    closed(soak, None)
}

fn own_invalidation_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, _) = soak(&storage, &arena);
    soak.invalidate(0).unwrap();
    assert!(soak.published[0].is_none());
    assert!(soak.lookup(0).is_none());
    assert_eq!(monitored(&soak), (None, (0, 0, 0)));
    closed(soak, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    Passed,
    Cancelled,
    Stalled,
    Missing,
    Interrupted,
}

fn category(observed: Option<SoakFailure>) -> Category {
    match observed {
        None => Category::Passed,
        Some(SoakFailure::Cancelled { .. }) => Category::Cancelled,
        Some(SoakFailure::Stalled { .. }) => Category::Stalled,
        Some(SoakFailure::Missing { .. }) => Category::Missing,
        Some(SoakFailure::Interrupted) => Category::Interrupted,
        failure => panic!("unexpected monitor outcome: {failure:?}"),
    }
}

struct Case {
    name: &'static str,
    deadline: Duration,
    run: fn() -> Option<SoakFailure>,
}

const CASE_DEADLINE: Duration = Duration::from_secs(10);
const REQUIRED: [(&str, Category); 15] = [
    ("cancel/requested", Category::Passed),
    ("cancel/unsolicited", Category::Cancelled),
    ("cancel/other-read", Category::Cancelled),
    ("deadline/held-with-progress", Category::Stalled),
    ("missing/other-key", Category::Missing),
    ("missing/target-eviction", Category::Passed),
    ("missing/own-invalidation", Category::Passed),
    ("cancel/complete-after-refusal", Category::Passed),
    ("cancel/reused-read-slot", Category::Cancelled),
    ("deadline/terminal-tie-and-saturation", Category::Passed),
    ("deadline/close-before-cancel", Category::Stalled),
    ("missing/old-incarnation", Category::Missing),
    ("receipt/first-failure", Category::Interrupted),
    ("deadline/requested-withheld-terminal", Category::Stalled),
    ("cancel/refused-after-decision", Category::Cancelled),
];
const CASES: [Case; 15] = [
    Case {
        name: "cancel/requested",
        deadline: CASE_DEADLINE,
        run: requested_case,
    },
    Case {
        name: "cancel/unsolicited",
        deadline: CASE_DEADLINE,
        run: unsolicited_case,
    },
    Case {
        name: "cancel/other-read",
        deadline: CASE_DEADLINE,
        run: other_read_case,
    },
    Case {
        name: "deadline/held-with-progress",
        deadline: CASE_DEADLINE,
        run: stalled_case,
    },
    Case {
        name: "missing/other-key",
        deadline: CASE_DEADLINE,
        run: other_key_case,
    },
    Case {
        name: "missing/target-eviction",
        deadline: CASE_DEADLINE,
        run: target_eviction_case,
    },
    Case {
        name: "missing/own-invalidation",
        deadline: CASE_DEADLINE,
        run: own_invalidation_case,
    },
    Case {
        name: "cancel/complete-after-refusal",
        deadline: CASE_DEADLINE,
        run: cancellation_intent_precedes_control_and_refused_control_keeps_terminal_pending_case,
    },
    Case {
        name: "cancel/reused-read-slot",
        deadline: CASE_DEADLINE,
        run: reused_read_slot_requires_its_own_cancellation_intent_case,
    },
    Case {
        name: "deadline/terminal-tie-and-saturation",
        deadline: CASE_DEADLINE,
        run: terminal_wins_deadline_tie_and_deadline_saturates_case,
    },
    Case {
        name: "deadline/close-before-cancel",
        deadline: CASE_DEADLINE,
        run: close_sweeps_all_overdue_identities_before_cancellation_case,
    },
    Case {
        name: "missing/old-incarnation",
        deadline: CASE_DEADLINE,
        run: old_incarnation_eviction_keeps_republished_generation_obligated_case,
    },
    Case {
        name: "receipt/first-failure",
        deadline: CASE_DEADLINE,
        run: earlier_failure_survives_while_all_monitor_categories_count_case,
    },
    Case {
        name: "deadline/requested-withheld-terminal",
        deadline: CASE_DEADLINE,
        run: requested_cancel_withheld_terminal_case,
    },
    Case {
        name: "cancel/refused-after-decision",
        deadline: CASE_DEADLINE,
        run: refused_cancel_cannot_authorize_a_cancelled_terminal_case,
    },
];

fn witness(case: &Case) -> Option<SoakFailure> {
    let (done, finished) = mpsc::channel();
    let run = case.run;
    let worker = thread::spawn(move || {
        let observed = run();
        let _ = done.send(observed);
    });
    match finished.recv_timeout(case.deadline) {
        Ok(observed) => {
            worker.join().unwrap();
            observed
        }
        Err(RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
        Err(RecvTimeoutError::Timeout) => panic!(
            "{} gave no witness within {:?}: missing evidence",
            case.name, case.deadline
        ),
    }
}

fn run_case(name: &str) -> Option<SoakFailure> {
    let case = CASES.iter().find(|case| case.name == name).unwrap();
    witness(case)
}

#[test]
fn every_frozen_monitor_case_has_an_identity_witness_and_read_bound() {
    assert_eq!(CONFIG.patience, B_READ);
    assert!(CONFIG.patience > Duration::ZERO);
    let mut witnessed = Vec::new();
    for case in &CASES {
        let observed = category(witness(case));
        assert!(!witnessed.iter().any(|&(name, _)| name == case.name));
        assert!(
            REQUIRED.contains(&(case.name, observed)),
            "{} observed {observed:?}",
            case.name
        );
        witnessed.push((case.name, observed));
    }
    assert!(REQUIRED.iter().all(|required| witnessed.contains(required)));
}

#[test]
fn unsolicited_cancelled_fails_before_device_custody_releases() {
    run_case("cancel/unsolicited");
}
#[test]
fn cancellation_of_another_read_cannot_authorize_a_terminal() {
    run_case("cancel/other-read");
}
#[test]
fn requested_cancellation_has_exact_identity_and_control_result() {
    run_case("cancel/requested");
}
#[test]
fn another_completion_leaves_held_reads_deadline_live() {
    run_case("deadline/held-with-progress");
}
#[test]
fn another_keys_eviction_cannot_authorize_missing() {
    run_case("missing/other-key");
}
#[test]
fn matching_removal_and_own_invalidation_authorize_missing() {
    run_case("missing/target-eviction");
    run_case("missing/own-invalidation");
}

fn terminal_wins_deadline_tie_and_deadline_saturates_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    soak.read(0).unwrap();
    soak.clock = Some(super::stepped::Stepped::still(110));
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(soak.stalled, 0);
    assert_eq!(soak.failure(), None);
    soak.clock = Some(super::stepped::Stepped::still(u64::MAX - 20));
    soak.read(1).unwrap();
    let op = soak.reads[0].op;
    let token = last_read(&control).unwrap();
    control.try_hold(token).unwrap();
    assert_eq!(soak.reads[0].admitted_at, u64::MAX - 20);
    assert_eq!(soak.reads[0].deadline, u64::MAX);
    soak.clock = Some(super::stepped::Stepped::still(u64::MAX - 1));
    soak.poll();
    assert_eq!(soak.stalled, 0);
    assert_eq!(soak.failure(), None);
    assert_eq!(soak.reads.len(), 1);
    assert_eq!(soak.reads[0].op, op);
    assert_eq!(control.try_hold(token), Ok(()));
    control.release(token);
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(soak.settled, 4);
    assert_eq!(soak.failure(), None);
    assert_eq!(soak.stalled, 0);
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    ended.failure
}

fn old_incarnation_eviction_keeps_republished_generation_obligated_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, _) = soak(&storage, &arena);
    let old = soak.published[0].unwrap();
    soak.invalidate(0).unwrap();
    soak.config.patience = Duration::from_secs(1);
    soak.fill(0).unwrap();
    for _ in 0..100 {
        soak.poll();
        if soak.published[0].is_some() {
            break;
        }
    }
    let current = soak.published[0].unwrap();
    assert_ne!(old.generation, current.generation);
    assert_ne!(old.allocation, current.allocation);
    soak.removed(RemovedMember {
        fingerprint: soak.fingerprints[0] ^ 1,
        allocation: current.allocation,
    });
    assert!(soak.published[0].unwrap().resident);
    let stale_same_slot = crate::storage::AllocationId::new(
        crate::storage::SlotIndex(current.allocation.slot_index()),
        current.allocation.incarnation() - 1,
    );
    assert_eq!(
        stale_same_slot.slot_index(),
        current.allocation.slot_index()
    );
    assert_ne!(stale_same_slot, current.allocation);
    soak.removed(RemovedMember {
        fingerprint: soak.fingerprints[0],
        allocation: stale_same_slot,
    });
    assert!(soak.published[0].unwrap().resident);
    soak.removed(RemovedMember {
        fingerprint: soak.fingerprints[0],
        allocation: old.allocation,
    });
    assert!(soak.published[0].unwrap().resident);
    let other = soak.published[1].unwrap();
    assert_ne!(other.allocation, current.allocation);
    soak.removed(RemovedMember {
        fingerprint: soak.fingerprints[0],
        allocation: other.allocation,
    });
    assert!(soak.published[0].unwrap().resident);
    storage.invalidate(&key(0), TRIES, &mut budget()).unwrap();
    assert!(soak.lookup(0).is_none());
    let missing = Some(SoakFailure::Missing {
        key: 0,
        generation: current.generation,
    });
    assert_eq!(monitored(&soak), (missing, (0, 0, 1)));
    closed(soak, missing)
}

fn earlier_failure_survives_while_all_monitor_categories_count_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    soak.fail(SoakFailure::Interrupted);
    let token = held(&mut soak, &control, 0);
    soak.clock = Some(super::stepped::Stepped::still(110));
    soak.poll();
    let op = soak.reads[0].op;
    soak.volume.cancel_read(op).unwrap();
    soak.poll();
    storage.invalidate(&key(1), TRIES, &mut budget()).unwrap();
    soak.lookup(1);
    assert_eq!((soak.cancelled, soak.stalled, soak.missing), (1, 1, 1));
    assert_eq!(soak.failure(), Some(SoakFailure::Interrupted));
    soak.checkpoint();
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::Interrupted));
    for line in String::from_utf8(ended.receipt).unwrap().lines() {
        for category in ["cancelled", "stalled", "missing"] {
            assert!(line.contains(&format!("\"{category}\": 1")), "{line}");
        }
    }
    ended.failure
}

thread_local! {
    static INTENT: std::cell::Cell<Option<(u64, u64, ReadOp)>> = const { std::cell::Cell::new(None) };
}

fn observe_intent(read: &Read) {
    assert_eq!(
        INTENT.with(std::cell::Cell::get),
        Some((read.run, read.id, read.op))
    );
    assert_eq!(read.cancellation, None);
}

fn cancellation_intent_precedes_control_and_refused_control_keeps_terminal_pending_case()
-> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    soak.read(0).unwrap();
    let read = &soak.reads[0];
    INTENT.with(|intent| intent.set(Some((read.run, read.id, read.op))));
    soak.observe_cancel = Some(observe_intent);
    control.tick(64);
    let mut events = Vec::with_capacity(8);
    soak.volume.poll_storage(10, &mut events);
    assert!(events.iter().any(|event| matches!(
        event,
        ReadEvent::Done {
            status: ReadStatus::Complete,
            ..
        }
    )));
    soak.cancel(0);
    assert_eq!(soak.reads[0].cancellation, Some(Err(ControlRefusal::Stale)));
    assert_eq!(soak.reads.len(), 1);
    assert_eq!(soak.settled, 2);
    for event in events {
        match event {
            ReadEvent::Chunk { chunk, .. } => soak.reads[0].bytes.extend_from_slice(chunk.bytes()),
            ReadEvent::Done { op, status, .. } => soak.done(op, status),
        }
    }
    assert!(soak.reads.is_empty());
    assert_eq!(soak.failure(), None);
    soak.close().failure
}

fn close_sweeps_all_overdue_identities_before_cancellation_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let first = held(&mut soak, &control, 0);
    let second = held(&mut soak, &control, 1);
    let (run, id, op) = (soak.reads[0].run, soak.reads[0].id, soak.reads[0].op);
    soak.clock = Some(super::stepped::Stepped::by(110, 1_000));
    soak.observe_cancel = Some(|read| {
        assert!(read.stalled);
        assert_eq!(read.cancellation, None);
    });
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Stalled {
            run,
            id,
            op,
            deadline: 110
        })
    );
    assert!(
        String::from_utf8(ended.receipt)
            .unwrap()
            .contains("\"stalled\": 2")
    );
    control.release(first);
    control.release(second);
    ended.failure
}

fn reused_read_slot_requires_its_own_cancellation_intent_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    soak.read(0).unwrap();
    let (old, old_id) = (soak.reads[0].op, soak.reads[0].id);
    soak.cancel(0);
    assert_eq!(soak.reads[0].cancellation, Some(Ok(())));
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(soak.failure(), None);
    let token = held(&mut soak, &control, 0);
    let read = &soak.reads[0];
    let (run, id, op) = (read.run, read.id, read.op);
    assert_ne!(id, old_id);
    assert_eq!(op.slot, old.slot);
    assert_ne!(op.generation, old.generation);
    assert_eq!(read.cancellation, None);
    soak.volume.cancel_read(op).unwrap();
    soak.poll();
    assert!(soak.reads.is_empty());
    let cancelled = Some(SoakFailure::Cancelled { run, id, op });
    assert_eq!(monitored(&soak), (cancelled, (1, 0, 0)));
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    closed(soak, cancelled)
}

#[test]
fn cancellation_intent_precedes_control_and_refused_control_keeps_terminal_pending() {
    run_case("cancel/complete-after-refusal");
}

#[test]
fn reused_read_slot_requires_its_own_cancellation_intent() {
    run_case("cancel/reused-read-slot");
}

#[test]
fn terminal_wins_deadline_tie_and_deadline_saturates() {
    run_case("deadline/terminal-tie-and-saturation");
}

#[test]
fn close_sweeps_all_overdue_identities_before_cancellation() {
    run_case("deadline/close-before-cancel");
}

#[test]
fn old_incarnation_eviction_keeps_republished_generation_obligated() {
    run_case("missing/old-incarnation");
}

#[test]
fn earlier_failure_survives_while_all_monitor_categories_count() {
    run_case("receipt/first-failure");
}

fn requested_cancel_withheld_terminal_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let token = held(&mut soak, &control, 0);
    let (run, id, op) = (soak.reads[0].run, soak.reads[0].id, soak.reads[0].op);
    soak.cancel(0);
    assert_eq!(soak.reads[0].cancellation, Some(Ok(())));
    assert!(!soak.reads[0].stalled);
    soak.events = Vec::new();
    soak.clock = Some(super::stepped::Stepped::still(110));
    soak.poll();
    assert_eq!(
        soak.failure(),
        Some(SoakFailure::Stalled {
            run,
            id,
            op,
            deadline: 110
        })
    );
    assert_eq!(soak.stalled, 1);
    assert_eq!(soak.reads.len(), 1);
    assert_eq!(soak.reads[0].op, op);
    assert!(soak.reads[0].stalled);
    assert_eq!(control.try_hold(token), Ok(()));
    assert_eq!(control.pending(), 1);
    soak.events = Vec::with_capacity(8);
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(soak.cancelled, 0);
    assert_eq!(soak.stalled, 1);
    assert_eq!(control.try_hold(token), Ok(()));
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Stalled {
            run,
            id,
            op,
            deadline: 110
        })
    );
    ended.failure
}

// A cancellation decided before the soak's own request reaches the volume
// belongs to another caller. The refused request keeps the read until its
// terminal, and that Cancelled terminal is unauthorized.
fn refused_cancel_cannot_authorize_a_cancelled_terminal_case() -> Option<SoakFailure> {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena);
    let token = held(&mut soak, &control, 0);
    let read = &soak.reads[0];
    let (run, id, op) = (read.run, read.id, read.op);
    INTENT.with(|intent| intent.set(Some((run, id, op))));
    soak.observe_cancel = Some(observe_intent);
    soak.volume.cancel_read(op).unwrap();
    soak.cancel(0);
    assert_eq!(soak.reads[0].cancellation, Some(Err(ControlRefusal::Stale)));
    assert_eq!(soak.reads.len(), 1);
    assert_eq!(soak.settled, 2);
    soak.poll();
    assert!(soak.reads.is_empty());
    assert_eq!(soak.settled, 3);
    assert_eq!(
        monitored(&soak),
        (Some(SoakFailure::Cancelled { run, id, op }), (1, 0, 0))
    );
    assert_eq!(control.try_hold(token), Ok(()));
    control.release(token);
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::Cancelled { run, id, op }));
    ended.failure
}

#[test]
fn requested_cancellation_keeps_deadline_live_until_observed_terminal() {
    run_case("deadline/requested-withheld-terminal");
}

#[test]
fn refused_control_cannot_authorize_a_cancelled_terminal() {
    run_case("cancel/refused-after-decision");
}

fn read_back_soak<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    published: u8,
) -> (SimSoak<'s, 'a>, SimControl) {
    let (mut soak, control) = soak_of(storage, arena, published);
    soak.config.patience = Duration::from_secs(10);
    soak.collect(None, false);
    assert!(
        soak.witnesses.served && soak.failure().is_none(),
        "premise: the volume served and the run recorded no failure"
    );
    (soak, control)
}

fn read_tokens(control: &SimControl) -> Vec<CommandToken> {
    use crate::storage::Operation;
    use crate::storage::device::sim::Event;
    let submitted = |event: &Event| match event {
        Event::Submitted(token, Operation::Read) => Some(*token),
        _ => None,
    };
    control.events().iter().filter_map(submitted).collect()
}

#[test]
fn a_read_of_an_earlier_generation_that_ends_inside_the_close_credits_no_read_back_of_its_key() {
    for replaced in [false, true] {
        let (storage, arena) = fixture();
        let (mut soak, control) = read_back_soak(&storage, &arena, 2);
        let mut tokens = Vec::new();
        for _ in 0..64 {
            let live = soak.reads.len();
            let _ = soak.read(0);
            if soak.reads.len() == live {
                break;
            }
            let token = last_read(&control).unwrap();
            control.try_hold(token).unwrap();
            tokens.push(token);
        }
        let live = soak.reads.len();
        let _ = soak.read(0);
        assert!(
            live > 0 && soak.reads.len() == live && soak.failure().is_none(),
            "premise: reads of key 0 are live, and the soak admits no further read"
        );
        if replaced {
            soak.misremember(0, 1, 0);
        }
        let generation = soak.published[0].as_ref().unwrap().generation;
        for token in tokens {
            control.release(token);
        }
        let ended = soak.close();
        let expected = replaced.then_some(SoakFailure::Bytes { key: 0, generation });
        assert_eq!(
            ended.failure, expected,
            "replaced {replaced}: the reads of the earlier generation end whole inside the close, and the \
             read-back judges key 0 by a read of the generation the ledger holds"
        );
    }
}

#[test]
fn the_read_back_submits_no_read_behind_the_failure_it_records() {
    use crate::storage::Operation;
    let submitted = |failing: bool| {
        let (storage, arena) = fixture();
        let (mut soak, control) = read_back_soak(&storage, &arena, 2);
        if failing {
            soak.misremember(0, 1, 0);
        }
        let before = control.accepted(Operation::Read);
        let ended = soak.close();
        (
            ended.failure.is_some(),
            control.accepted(Operation::Read) - before,
        )
    };
    let (clean, failed) = (submitted(false), submitted(true));
    assert_eq!(
        (clean.0, failed.0),
        (false, true),
        "premise: the first close passes, and the second fails at its read of key 0"
    );
    assert_eq!(
        failed.1, clean.1,
        "the failing close submits the reads of the passing one, and none behind its failure"
    );
    let (storage, arena) = fixture();
    let (soak, control) = read_back_soak(&storage, &arena, 2);
    let generation = soak.published[0].as_ref().map(|held| held.generation);
    storage
        .invalidate(&super::key(0), super::TRIES, &mut super::budget())
        .unwrap();
    let before = control.accepted(Operation::Read);
    let ended = soak.close();
    let missing = generation.map(|generation| SoakFailure::Missing { key: 0, generation });
    assert_eq!(
        (ended.failure, control.accepted(Operation::Read) - before),
        (missing, 0),
        "(the failure the read of key 0 records at its lookup, the reads the close submits behind it)"
    );
}

#[test]
fn the_close_reads_back_each_record_it_holds_while_an_open_fill_takes_the_storage_s_last_slot() {
    use crate::storage::owner_fixture::{heap_storage_limited_on, write_tokens};
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 4);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let reader = storage.register().unwrap();
    let config = SoakConfig {
        keys: NonZeroU8::new(8).unwrap(),
        patience: Duration::from_secs(2),
        ..CONFIG
    };
    let mut soak = Soak::new(&storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    for n in 0..7 {
        soak.fill(n).unwrap();
        for _ in 0..2_000 {
            if soak.published[usize::from(n)].is_some() {
                break;
            }
            soak.poll();
        }
    }
    let resident = |held: &&Publication| held.resident;
    let held = soak.published.iter().flatten().filter(resident).count();
    let written = write_tokens(&control).len();
    soak.fill(7).unwrap();
    soak.advance();
    let writes: Vec<CommandToken> = write_tokens(&control).into_iter().skip(written).collect();
    for write in &writes {
        control.try_hold(*write).unwrap();
    }
    assert!(
        held == 7 && !writes.is_empty() && soak.filling.is_some() && soak.witnesses.served,
        "premise: seven records held, and an open fill whose write the device holds: {held} {writes:?}"
    );
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure ahead of the close"
    );
    let before = read_tokens(&control).len();
    let (device, held_writes) = (control.clone(), writes.clone());
    super::AT_READ_BACK.with_borrow_mut(|hook| {
        *hook = Some(Box::new(move || {
            if read_tokens(&device).len() - before == 7 {
                for write in &held_writes {
                    let _ = device.try_hold(*write).map(|()| device.release(*write));
                }
            }
        }));
    });
    let ended = soak.close();
    super::AT_READ_BACK.with_borrow_mut(|hook| *hook = None);
    let submitted = read_tokens(&control).len() - before;
    assert_eq!(
        (submitted, ended.failure),
        (7, None),
        "(the reads the close submitted, its failure): one read for each of the seven records held at \
         its entry, behind which the fill's write ends"
    );
}

#[test]
fn a_read_back_read_admitted_late_ends_stalled_at_the_read_back_s_one_deadline() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::storage::owner_fixture::heap_storage_limited_on;
    let patience = Duration::from_secs(5);
    let late = Duration::from_secs(2);
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 2);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let reader = storage.register().unwrap();
    let config = SoakConfig {
        keys: NonZeroU8::new(5).unwrap(),
        patience,
        ..CONFIG
    };
    let mut soak = Soak::new(&storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    for n in 0..5 {
        soak.fill(n).unwrap();
        for _ in 0..2_000 {
            if soak.published[usize::from(n)].is_some() {
                break;
            }
            soak.poll();
        }
    }
    let held = soak.published.iter().flatten().count();
    assert!(
        held == 5 && soak.witnesses.served && soak.failure().is_none(),
        "premise: five records held, the volume served and no failure ahead of the close: {held}"
    );
    let known = read_tokens(&control);
    let reads = Rc::new(RefCell::new(Vec::<CommandToken>::new()));
    let waited = Rc::new(std::cell::Cell::new(None));
    let (device, seen, held_for) = (control.clone(), Rc::clone(&reads), Rc::clone(&waited));
    super::AT_READ_BACK.with_borrow_mut(|hook| {
        *hook = Some(Box::new(move || {
            let mut seen = seen.borrow_mut();
            let first = seen.len() < 4;
            for token in read_tokens(&device) {
                if !known.contains(&token) && !seen.contains(&token) {
                    device.try_hold(token).unwrap();
                    seen.push(token);
                }
            }
            if first && seen.len() == 4 {
                let waiting = std::time::Instant::now();
                std::thread::sleep(late);
                held_for.set(Some(waiting.elapsed()));
                for token in seen.iter() {
                    device.release(*token);
                }
            }
        }));
    });
    let (device, held) = (control.clone(), Rc::clone(&reads));
    super::AT_FLUSH.set(Some(Box::new(move || {
        for token in held.borrow().iter() {
            device.release(*token);
        }
        false
    })));
    let entry = soak.now();
    let ended = soak.close();
    super::AT_READ_BACK.with_borrow_mut(|hook| *hook = None);
    super::AT_FLUSH.take();
    assert_eq!(
        reads.borrow().len(),
        5,
        "premise: four reads first, which the volume's four read operations admit, and the fifth behind \
         their end"
    );
    assert!(
        waited.get().is_some_and(|waited| waited >= late),
        "premise: the device holds the first four reads alone for {late:?} or more, and the fifth read's \
         admission follows their release: {:?}",
        waited.get()
    );
    let micros = |time: Duration| u64::try_from(time.as_micros()).unwrap();
    let within = entry + micros(patience) + micros(late) / 2;
    assert!(
        matches!(ended.failure, Some(SoakFailure::Stalled { deadline, .. }) if deadline < within),
        "the fifth read, admitted {late:?} behind the first submit and held by the device, ends at the \
         patience counted from that first submit, and a deadline counted from its own admission lies \
         past {within}: {:?}",
        ended.failure
    );
}

#[test]
fn a_registrant_line_prints_the_host_id_s_bytes_in_order_and_the_key_and_stands_beside_two_refusals_alone()
 {
    use crate::failover::evidence::Pair;
    use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
    use crate::storage::{GateRefusal, GateStep};
    let pair = |host, epoch| Pair {
        exhid: Exhid::new(host).unwrap(),
        key: Key::new(Epoch::new(epoch).unwrap(), Incarnation::new(9).unwrap()),
    };
    let first = pair(
        *b"\x01\x23\x45\x67\x89\xab\xcd\xef\xfe\xdc\xba\x98\x76\x54\x32\x10",
        3,
    );
    let second = pair([0x5a; 16], 4);
    let line = |refusal: &str, host: &str, key: &str| {
        format!(
            "kestrike-soak: the serving authority's last Report beside {refusal} lists another registrant: host ID {host}, key {key}"
        )
    };
    let lines = |outcome, seen: &[Pair]| super::registrant_lines(outcome, seen.iter().copied());
    for (refusal, name) in [
        (GateRefusal::ForeignRegistrant, "ForeignRegistrant"),
        (
            GateRefusal::CommandFailed(GateStep::Acquire),
            "CommandFailed(Acquire)",
        ),
    ] {
        let outcome = MetadataOutcome::Unfenced(refusal);
        assert_eq!(
            lines(outcome, &[first, second]),
            Some(format!(
                "{}\n{}",
                line(
                    name,
                    "0123456789abcdeffedcba9876543210",
                    "0x0000000300000009"
                ),
                line(
                    name,
                    "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
                    "0x0000000400000009"
                )
            ))
        );
        assert_eq!(lines(outcome, &[]), None, "{name}");
    }
    for outcome in [
        MetadataOutcome::Unfenced(GateRefusal::ForeignHolder),
        MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Register)),
        MetadataOutcome::FormatMismatch,
    ] {
        assert_eq!(lines(outcome, &[first]), None, "{outcome:?}");
    }
}

/// Publishes key `n` with a body whose length falls in `lens`, drawn as every fill draws it: the window's chooser
/// is replaced by the first whose length draw falls there.
fn publish_sized<D: crate::storage::Disk>(
    soak: &mut Soak<'_, '_, TestPlatform, D, Vec<u8>>,
    n: u8,
    lens: std::ops::RangeInclusive<usize>,
) {
    let cap = *lens.end() as u64;
    let drawn = |seed: &u64| {
        let draw = super::window_chooser(*seed, 0).bounded(super::LENGTH, 0, cap);
        draw.is_ok_and(|draw| lens.contains(&(1 + draw as usize)))
    };
    let seed = (0..4096)
        .find(drawn)
        .expect("premise: a seed whose first length falls in the range");
    soak.config.body_cap = *lens.end();
    soak.chooser = super::window_chooser(seed, 0);
    soak.fill(n).unwrap();
    for _ in 0..2_000 {
        if soak.published[usize::from(n)].is_some() {
            break;
        }
        soak.poll();
    }
    let len = soak.published[usize::from(n)].as_ref().map(|held| held.len);
    assert!(
        len.is_some_and(|len| lens.contains(&len)),
        "premise: key {n} is published with a body in {lens:?}: {len:?}, {:?}",
        soak.failure()
    );
}

/// What the poll at a read's deadline leaves of a read of key 0 whose body falls in `lens`. The device holds the
/// read's first command until that poll, which reads the clock at the read's deadline, so the poll takes the
/// first buffer, grants the read's next command and submits it. Returns the reads the ledger holds, the reads it
/// marked Stalled, the run's failure, the failure that names this read at its deadline, and the read commands
/// the device accepted for it.
fn left_at_the_deadline_of_a_read_of(
    lens: std::ops::RangeInclusive<usize>,
) -> (usize, u64, Option<SoakFailure>, SoakFailure, usize) {
    use crate::storage::Operation;
    let (storage, arena) = fixture();
    let (mut soak, control) = soak_of(&storage, &arena, 0);
    publish_sized(&mut soak, 0, lens);
    let before = control.accepted(Operation::Read);
    let token = held(&mut soak, &control, 0);
    let read = &soak.reads[0];
    let stalled = SoakFailure::Stalled {
        run: read.run,
        id: read.id,
        op: read.op,
        deadline: read.deadline,
    };
    control.release(token);
    soak.clock = Some(super::stepped::Stepped::by(read.deadline, 1));
    soak.poll();
    let left = (
        soak.reads.len(),
        soak.stalled,
        soak.failure(),
        stalled,
        control.accepted(Operation::Read) - before,
    );
    let ended = soak.close();
    assert_eq!(ended.failure, left.2, "the close keeps the poll's verdict");
    left
}

/// A read of several commands that is not whole at its deadline ends Stalled. The read takes four commands, and
/// the poll at its deadline takes its first buffer and submits its second command: the read stands with three
/// commands to come and no verdict, and the sweep marks it. A soak that credits every read of its ledger at a
/// deadline ends with no failure.
#[test]
fn a_read_of_four_commands_whose_first_buffer_comes_at_its_deadline_ends_stalled() {
    let (reads, marked, failure, stalled, commands) =
        left_at_the_deadline_of_a_read_of(60_000..=64_000);
    assert!(
        commands >= 2,
        "premise: the poll took the first buffer and submitted a further command: {commands}"
    );
    assert_eq!((reads, marked, failure), (1, 1, Some(stalled)));
}

/// A read that one more turn of the volume would finish is not whole at its deadline and ends Stalled. The read
/// takes two commands, and the poll at its deadline takes its first buffer and submits its second and last
/// command, whose completion the device posts at its next tick. A soak that polls the volume again ahead of its
/// sweep ticks the device, takes that completion and credits device work that began behind the deadline.
#[test]
fn a_read_whose_last_command_the_poll_at_its_deadline_submits_ends_stalled() {
    let (reads, marked, failure, stalled, commands) =
        left_at_the_deadline_of_a_read_of(20_000..=21_000);
    assert_eq!(
        commands, 2,
        "premise: the read takes two commands, and the poll submitted the second"
    );
    assert_eq!((reads, marked, failure), (1, 1, Some(stalled)));
}

/// A take submits no command of a read whose check passes. A read of four commands keeps a grant while its first
/// command is out, and that command's completion stands posted. Across one take the first buffer's bytes reach
/// the read, the device accepts
/// no command, the table holds one command fewer and none new, and the read's handle stands among the grants held
/// back; the grant given behind the take then submits the read's second command. A take that serves the reads
/// with a submit quota spends the kept grant in the pass that verifies the buffer, and a take that grants at the
/// chunk submits there: each shows as a command the device accepted across the take.
#[test]
fn a_take_submits_no_command_of_a_read_whose_first_buffer_it_verifies() {
    use crate::storage::{Grant, Operation};
    let (storage, arena) = fixture();
    let (mut soak, control) = soak_of(&storage, &arena, 0);
    publish_sized(&mut soak, 0, 60_000..=64_000);
    let token = held(&mut soak, &control, 0);
    let op = soak.reads[0].op;
    assert_eq!(
        soak.volume.grant_read(op),
        Ok(Grant::Added),
        "premise: the read keeps a grant while its first command is out"
    );
    control.release(token);
    control.post(token);
    let accepted = control.accepted(Operation::Read);
    let pending = soak.volume.table_report().pending;
    let mut ungranted = Vec::new();
    assert!(
        soak.take(10, &mut ungranted),
        "premise: the take applied the first command's terminal"
    );
    assert_eq!(
        (
            control.accepted(Operation::Read) - accepted,
            soak.volume.table_report().pending,
            ungranted.as_slice(),
            soak.reads[0].bytes.is_empty(),
        ),
        (0, pending - 1, &[op][..], false),
        "(the commands the device accepted across the take, the commands the table holds, the grants held back, \
         whether the read has no bytes)"
    );
    assert_eq!(soak.volume.grant_read(op), Ok(Grant::Merged));
    assert_eq!(
        control.accepted(Operation::Read) - accepted,
        1,
        "the grant given behind the take submits the read's second command"
    );
    // The close's read-back measures the patience on the machine's clock.
    soak.config.patience = Duration::from_secs(1);
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

type ReservingSoak<'s, 'a> =
    Soak<'s, 'a, TestPlatform, crate::storage::gate_fixture::Reserving, Vec<u8>>;

/// A live soak over a reserving driver on the fixture's small shape, 16 KiB buffers under a table of eight
/// commands, whose volume folds at most `validate_bytes` bytes of arrived reads in a tick. Its clock steps by one
/// at each reading.
fn reserving_soak<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    validate_bytes: usize,
) -> (ReservingSoak<'s, 'a>, SimControl) {
    let (soak, control, _registry) = reserving_soak_registered(storage, arena, validate_bytes);
    (soak, control)
}

/// [`reserving_soak`] with the reserving driver's registry, which counts what each ring of a pick released.
fn reserving_soak_registered<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    validate_bytes: usize,
) -> (
    ReservingSoak<'s, 'a>,
    SimControl,
    crate::storage::gate_fixture::Control,
) {
    use crate::storage::{gate_fixture, volume_fixture};
    let tick = crate::storage::TickConfig {
        validate_bytes,
        ..volume_fixture::TICK
    };
    let authority = crate::storage::ServingAuthority::fixture();
    let (volume, control, registry) =
        gate_fixture::attach_reserving_ticked(storage, arena, authority, tick);
    let reader = storage.register().unwrap();
    let config = SoakConfig {
        patience: Duration::from_secs(10),
        ..CONFIG
    };
    let mut soak = Soak::new(storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    soak.clock = Some(super::stepped::Stepped::by(0, 1));
    for _ in 0..200 {
        if soak.live {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.live && soak.failure().is_none(),
        "premise: the soak's volume is live: {:?}",
        soak.failure()
    );
    (soak, control, registry)
}

/// Starts a read of key `n` and holds its first command at the device.
fn held_first(soak: &mut ReservingSoak<'_, '_>, control: &SimControl, n: u8) -> CommandToken {
    let last = last_read(control);
    soak.read(n).unwrap();
    let token = last_read(control).filter(|token| Some(*token) != last);
    let token = token.expect("premise: the read's first command reached the device");
    control.try_hold(token).unwrap();
    token
}

/// Lifts the cap on the reserving double's picks where a case ends, by its return or by a failed assertion.
struct Uncapped;

impl Drop for Uncapped {
    fn drop(&mut self) {
        crate::storage::gate_fixture::PICK_CAP.set(None);
    }
}

thread_local! {
    /// `WATCHED` pairs a device with its accepted-read threshold.
    static WATCHED: std::cell::RefCell<Option<(SimControl, usize)>> =
        const { std::cell::RefCell::new(None) };
}

fn accepted_the_watched_reads() -> bool {
    use crate::storage::Operation;
    WATCHED.with_borrow(|watched| {
        (watched.as_ref())
            .is_some_and(|(control, reads)| control.accepted(Operation::Read) >= *reads)
    })
}

/// `captured_reads` preserves device acceptance order.
fn captured_reads(control: &SimControl) -> Vec<(CommandToken, crate::storage::DeviceRange)> {
    use crate::storage::Operation;
    use crate::storage::device::sim::Captured;
    let capture = control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every command"
    );
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } => Some((token, device)),
            _ => None,
        })
        .collect()
}

/// A grant the soak held back through a deadline's collection is given behind the judgment only where the ledger
/// still holds the read and the read did not end Stalled. Two reads of two commands each have their first
/// command's completion posted, the first read due and the second not; a third read of one command is posted
/// ahead of both, and each pick hands over one completion, so the two first buffers arrive in takes and both
/// grants are held. Behind the judgment the second read's next command is submitted and the Stalled read's is
/// not: the device accepted four read commands, three first commands and one second. A soak that gives every
/// grant it held submits a command for a read it just ended Stalled, a fifth.
/// The test distinguishes the reads by the end offsets of their first commands.
/// The test expects the fourth command's start offset to match the later read's first end offset.
/// That offset rejects a soak that gives the held grant to the Stalled read alone.
/// The test expects the trace to mark the reading behind the poll as the first with four read commands accepted.
/// That mark rejects a soak whose take grants the later read at the chunk.
#[test]
fn a_grant_held_through_a_deadline_s_collection_goes_to_the_read_that_is_not_due_and_not_to_the_stalled_one()
 {
    use super::stepped::{Stepped, Trace};
    use crate::storage::Operation;
    let _uncapped = Uncapped;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control) = reserving_soak(
        &storage,
        &arena,
        crate::storage::volume_fixture::TICK.validate_bytes,
    );
    publish_sized(&mut soak, 0, 20_000..=21_000);
    publish_sized(&mut soak, 2, 20_000..=21_000);
    publish_sized(&mut soak, 1, 1..=100);
    let before = control.accepted(Operation::Read);
    control.clear_capture();
    let ahead = held_first(&mut soak, &control, 1);
    let due = held_first(&mut soak, &control, 0);
    let first = &soak.reads[1];
    let (deadline, stalled) = (
        first.deadline,
        SoakFailure::Stalled {
            run: first.run,
            id: first.id,
            op: first.op,
            deadline: first.deadline,
        },
    );
    // The second read of two commands is admitted well behind the first, so its deadline stands behind every
    // reading of the collection at the first read's deadline.
    soak.clock = Some(Stepped::by(soak.now() + 10_000, 1));
    let later = held_first(&mut soak, &control, 2);
    assert!(
        soak.reads[2].deadline >= deadline + 10_000,
        "premise: the second read of two commands is due well behind the first"
    );
    let firsts = captured_reads(&control);
    assert_eq!(
        firsts.iter().map(|(token, _)| *token).collect::<Vec<_>>(),
        [ahead, due, later],
        "premise: the capture holds the three first commands in the order of their reads"
    );
    let (read_on_due, read_on_later) = (firsts[1].1.end(), firsts[2].1.end());
    assert_ne!(
        read_on_due, read_on_later,
        "premise: the two reads of two commands read different ranges of the device"
    );
    for token in [ahead, later, due] {
        control.release(token);
        control.post(token);
    }
    let trace = Trace::of(accepted_the_watched_reads);
    WATCHED.set(Some((control.clone(), before + 4)));
    soak.clock = Some(Stepped::by(deadline, 1).traced(&trace));
    crate::storage::gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    crate::storage::gate_fixture::PICK_CAP.set(None);
    let judged = trace.last();
    let behind = soak.now();
    WATCHED.set(None);
    assert_eq!(
        (
            soak.reads.len(),
            soak.stalled,
            soak.failure(),
            control.accepted(Operation::Read) - before,
        ),
        (2, 1, Some(stalled), 4),
        "(the reads the ledger holds, the reads marked Stalled, the failure, the read commands the device accepted)"
    );
    let seconds: Vec<u64> = (captured_reads(&control)[3..].iter())
        .map(|(_, range)| range.start())
        .collect();
    assert_eq!(
        seconds,
        [read_on_later],
        "the one command behind the three first reads on where the first command of the read that is not due \
         ended; the due read's first ended at {read_on_due}"
    );
    assert_eq!(
        (behind, trace.marked()),
        (judged + 1, Some(behind)),
        "(the reading behind the poll, the first reading at which the device had accepted four read commands); \
         the collection judged at {judged}"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, Some(stalled));
}

/// No take of a deadline's collection releases a command the collection's poll wrote. A read of two commands
/// has its first command's completion posted as the clock reaches its deadline, with two reads of one command
/// posted behind it, and each pick of the driver hands over one completion. From there on the driver leaves
/// each submit unrung until a pick's ring, as the shipped queue pair does, and the device finishes what a ring
/// releases before the next pick. The poll that reads the clock at the deadline rings once, at its own pick,
/// where nothing stands written. It takes the first buffer and submits the read's second command, and that
/// command stands unrung at the device through the two takes that take the other reads, through the idle take
/// and through the judgment: the read ends Stalled, and the two reads behind it are credited. A soak whose
/// takes ring releases the command at its first take, takes its completion at its third and credits the read:
/// it ends with no read left and no failure, behind a ring that released one.
#[test]
fn a_command_the_poll_at_a_deadline_writes_stays_unrung_through_the_takes_and_its_read_ends_stalled()
 {
    let _uncapped = Uncapped;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry) = reserving_soak_registered(
        &storage,
        &arena,
        crate::storage::volume_fixture::TICK.validate_bytes,
    );
    publish_sized(&mut soak, 0, 20_000..=21_000);
    publish_sized(&mut soak, 1, 1..=100);
    let due = held_first(&mut soak, &control, 0);
    let read = &soak.reads[0];
    let (deadline, stalled) = (
        read.deadline,
        SoakFailure::Stalled {
            run: read.run,
            id: read.id,
            op: read.op,
            deadline: read.deadline,
        },
    );
    let behind = [(); 2].map(|()| held_first(&mut soak, &control, 1));
    for token in [due, behind[0], behind[1]] {
        control.release(token);
        control.post(token);
    }
    {
        let mut registry = registry.borrow_mut();
        registry.unrung = true;
        registry.completes_rung = true;
    }
    let picks = registry.borrow().rung.len();
    soak.clock = Some(super::stepped::Stepped::by(deadline, 1));
    crate::storage::gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    crate::storage::gate_fixture::PICK_CAP.set(None);
    let rung = registry.borrow().rung[picks..].to_vec();
    let unrung = control.unrung().len();
    {
        let mut registry = registry.borrow_mut();
        registry.unrung = false;
        registry.completes_rung = false;
    }
    assert_eq!(
        (rung, unrung, soak.reads.len(), soak.stalled, soak.failure()),
        (vec![0], 1, 1, 1, Some(stalled)),
        "(the commands each ring of the poll released, the commands that stand unrung behind it, the reads the \
         ledger holds, the reads marked Stalled, the failure)"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, Some(stalled));
}

/// With a submit quota of zero, the take writes the second read; the case sets its driver to leave each submit
/// unrung until a pick's ring, as the shipped queue pair does, and the next poll rings to release it.
/// A take that defers the second read to a poll leaves three read commands accepted behind the collection.
/// A take that rings behind the second read it wrote leaves that command rung behind the collection.
#[test]
fn a_second_read_that_a_take_writes_stays_unrung_through_the_takes_and_the_next_poll_releases_it() {
    use super::stepped::Stepped;
    use crate::storage::{Operation, ReadStatus};
    let _uncapped = Uncapped;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry) = reserving_soak_registered(
        &storage,
        &arena,
        crate::storage::volume_fixture::TICK.validate_bytes,
    );
    publish_sized(&mut soak, 0, 12_000..=13_000);
    publish_sized(&mut soak, 1, 1..=100);
    let before = control.accepted(Operation::Read);
    control.clear_capture();
    let leader = held_first(&mut soak, &control, 1);
    let wrong = held_first(&mut soak, &control, 0);
    let deadline = soak.reads[1].deadline;
    let range = captured_reads(&control)[1].1;
    assert!(
        range.byte_len() >= 1024,
        "premise: the command's range holds the sector the case damages"
    );
    // The record's header ends inside its first sector, and its first chunk covers the second.
    control.damage(range.start() + 512, 512);
    // The third read's deadline is at least 10,000 ticks after `deadline`, so the ledger holds a live read
    // through both takes.
    soak.clock = Some(Stepped::by(soak.now() + 10_000, 1));
    let live = held_first(&mut soak, &control, 1);
    assert!(
        soak.reads[2].deadline >= deadline + 10_000,
        "premise: the third read is due well behind the damaged one"
    );
    for token in [leader, wrong] {
        control.release(token);
        control.post(token);
    }
    {
        let mut registry = registry.borrow_mut();
        registry.unrung = true;
        registry.completes_rung = true;
    }
    let picks = registry.borrow().rung.len();
    soak.clock = Some(Stepped::by(deadline, 1));
    crate::storage::gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    crate::storage::gate_fixture::PICK_CAP.set(None);
    let takes = soak.now() - deadline - 1;
    let rung = registry.borrow().rung[picks..].to_vec();
    let written = captured_reads(&control)[3..].to_vec();
    let mismatch = SoakFailure::Read {
        key: 0,
        status: ReadStatus::ChunkMismatch { index: 0 },
    };
    assert_eq!(
        (
            control.accepted(Operation::Read) - before,
            written.iter().map(|(_, range)| *range).collect::<Vec<_>>(),
            control.unrung(),
            rung,
            takes,
        ),
        (
            4,
            vec![range],
            written.iter().map(|(token, _)| *token).collect(),
            vec![0],
            2,
        ),
        "(the read commands the device accepted, the ranges of those behind the three first, the commands that \
         stand unrung behind the poll, the commands each ring of the poll released, the takes): the take that \
         checks the damaged read and one idle take, within the bound of the table's occupied slots and one"
    );
    assert_eq!(
        (soak.reads.len(), soak.stalled, soak.failure()),
        (1, 0, Some(mismatch)),
        "(the reads the ledger holds, the reads marked Stalled, the failure): the take that checks the damaged \
         read ends it with its mismatch, so the judgment finds the third read alone, which is not due"
    );
    soak.poll();
    assert_eq!(
        (
            registry.borrow().rung[picks + 1..].to_vec(),
            control.unrung()
        ),
        (vec![1], Vec::new()),
        "(the commands each ring of the next poll released, the commands that stand unrung behind it)"
    );
    {
        let mut registry = registry.borrow_mut();
        registry.unrung = false;
        registry.completes_rung = false;
    }
    control.release(live);
    let ended = soak.close();
    assert_eq!(ended.failure, Some(mismatch));
}

thread_local! {
    /// The device a case's clock runs: its control half, the command it holds until then, and the count of read
    /// commands the device has accepted where it runs.
    static RUN: std::cell::RefCell<Option<(SimControl, CommandToken, usize)>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs the device of [`RUN`] at a reading of the case's clock, once: where the device has accepted its count of
/// read commands it ticks, which finishes each command it has that is neither held nor unrung, and then
/// finishes the command it held. It marks no reading.
fn device_runs() -> bool {
    use crate::storage::Operation;
    let run = RUN.with_borrow_mut(|run| {
        run.take_if(|(control, _, reads)| control.accepted(Operation::Read) == *reads)
    });
    if let Some((control, held, _)) = run {
        control.tick(64);
        control.release(held);
        control.post(held);
    }
    false
}

/// A second read that a take writes ends within the takes where the driver hands it to the device at its submit,
/// and its terminal spends one take of the bound. The driver leaves no submit unrung, as the simulated disk
/// accepts it, and each pick hands over one completion. Three reads of one command each are out: the first's
/// completion is posted, the next's is posted with its bytes corrupted, and the device holds the last's
/// command. The poll that reads the clock at the last deadline takes the first completion with its own pick,
/// so the table holds two commands behind it and the soak makes at most three takes. The first take takes the
/// corrupted completion: the read fails its check and leaves the ledger with that failure, and the take writes
/// its second read. At the clock's next reading the device ticks, which finishes that command, and then
/// finishes the command it held. The second take applies the second read's terminal, which the bound did not
/// count: the takes have then applied two terminals, as many as the table held commands behind the poll. The
/// third, the one further take of the bound, credits the last read: the poll ends with no read left, none
/// Stalled, the one failure and no command in the table. A soak that ends its taking once its takes applied as
/// many terminals as the table held commands behind the poll stops behind the second read's terminal and ends
/// the last read Stalled with its completion at the device.
#[test]
fn a_take_s_second_read_ends_within_the_takes_on_a_driver_that_does_not_defer_and_spends_the_further_take()
 {
    use super::stepped::{Stepped, Trace};
    use crate::storage::Operation;
    use crate::storage::device::sim::Fault;
    let _uncapped = Uncapped;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control) = reserving_soak(
        &storage,
        &arena,
        crate::storage::volume_fixture::TICK.validate_bytes,
    );
    publish_sized(&mut soak, 0, 1..=100);
    publish_sized(&mut soak, 1, 1..=100);
    let idle = soak.volume.table_report();
    let before = control.accepted(Operation::Read);
    let ahead = held_first(&mut soak, &control, 1);
    let failing = held_first(&mut soak, &control, 0);
    let behind = held_first(&mut soak, &control, 1);
    control.fault(failing, Fault::CorruptSuccess);
    for token in [ahead, failing] {
        control.release(token);
        control.post(token);
    }
    let table = soak.volume.table_report();
    assert_eq!(
        (
            idle.pending + idle.abandoned,
            table.pending + table.abandoned
        ),
        (0, 3),
        "premise: the table holds the three reads' commands and no other"
    );
    let due = (soak.reads.iter().map(|read| read.deadline).max()).expect("three reads");
    RUN.set(Some((control.clone(), behind, before + 4)));
    soak.clock = Some(Stepped::by(due, 1).traced(&Trace::of(device_runs)));
    crate::storage::gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    crate::storage::gate_fixture::PICK_CAP.set(None);
    let table = soak.volume.table_report();
    assert_eq!(
        (
            control.accepted(Operation::Read) - before,
            table.pending + table.abandoned,
            soak.reads.len(),
            soak.stalled,
        ),
        (4, 0, 0, 0),
        "(the read commands the device accepted, the commands the table holds behind the poll, the reads the \
         ledger holds, the reads marked Stalled)"
    );
    assert!(
        matches!(soak.failure(), Some(SoakFailure::Read { key: 0, .. })),
        "the one failure is the read whose bytes the device corrupted: {:?}",
        soak.failure()
    );
    let ended = soak.close();
    assert!(
        matches!(ended.failure, Some(SoakFailure::Read { key: 0, .. })),
        "{:?}",
        ended.failure
    );
}

/// A command that the poll of a deadline's collection writes ends within the takes where the driver hands it to
/// the device at its submit, and a take credits its read. The driver leaves no submit unrung, as the simulated
/// disk accepts it, and each pick hands over one completion. A read of two commands has its first command's
/// completion posted as the clock reaches its deadline, a read of one command is posted behind it, and the
/// device holds the command of a third read. The poll that reads the clock at the deadline takes the first
/// buffer with its own pick and submits the read's second and last command. The first take takes the posted
/// read. At the clock's next reading the device ticks, which finishes the command the poll wrote, and then
/// finishes the command it held. The takes behind that reading take both completions: the poll ends with no
/// read left, none Stalled and no failure, and the read that was due is credited by a take. A soak that judges
/// behind its first take ends that read Stalled, with the completion of the command its poll wrote at the device.
#[test]
fn a_command_the_poll_at_a_deadline_writes_ends_within_the_takes_on_a_driver_that_does_not_defer_and_a_take_credits_its_read()
 {
    use super::stepped::{Stepped, Trace};
    use crate::storage::Operation;
    let _uncapped = Uncapped;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control) = reserving_soak(
        &storage,
        &arena,
        crate::storage::volume_fixture::TICK.validate_bytes,
    );
    publish_sized(&mut soak, 0, 20_000..=21_000);
    publish_sized(&mut soak, 1, 1..=100);
    let before = control.accepted(Operation::Read);
    let due = held_first(&mut soak, &control, 0);
    let deadline = soak.reads[0].deadline;
    let posted = held_first(&mut soak, &control, 1);
    let behind = held_first(&mut soak, &control, 1);
    for token in [due, posted] {
        control.release(token);
        control.post(token);
    }
    assert_eq!(
        control.accepted(Operation::Read) - before,
        3,
        "premise: the device accepted the three reads' first commands and no other"
    );
    RUN.set(Some((control.clone(), behind, before + 4)));
    soak.clock = Some(Stepped::by(deadline, 1).traced(&Trace::of(device_runs)));
    crate::storage::gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    crate::storage::gate_fixture::PICK_CAP.set(None);
    assert_eq!(
        (
            control.accepted(Operation::Read) - before,
            RUN.with_borrow(Option::is_none),
            soak.reads.len(),
            soak.stalled,
            soak.failure(),
        ),
        (4, true, 0, 0, None),
        "(the read commands the device accepted, the second command of the read that was due among them, \
         whether the device ran behind that command's submit, the reads the ledger holds, the reads marked \
         Stalled, the failure)"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// Control: arrived bytes that wait for their check with no command out are checked by the collection's one take. The
/// volume folds 4,096 bytes of arrived reads in a tick, so an ordinary poll that applies the terminals of four
/// posted reads of about 12,000 bytes leaves their bytes unchecked and the table with no command of theirs. At
/// their deadline the table's occupied slots bound the takes at one, and that take checks every read to its end:
/// the poll ends with no read left and no failure. A soak whose takes number the occupied slots and no more
/// makes none here and ends the four Stalled with their bytes in hand.
#[test]
fn arrived_bytes_that_wait_for_their_check_with_no_command_out_are_checked_by_one_take() {
    const READS: usize = 4;
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control) = reserving_soak(&storage, &arena, 4096);
    publish_sized(&mut soak, 0, 12_000..=13_000);
    let idle = soak.volume.table_report();
    let tokens = [(); READS].map(|()| held_first(&mut soak, &control, 0));
    for token in tokens {
        control.release(token);
        control.post(token);
    }
    soak.poll();
    let table = soak.volume.table_report();
    assert_eq!(
        (
            soak.reads.len(),
            table.pending,
            table.abandoned,
            soak.failure()
        ),
        (READS, idle.pending, idle.abandoned, None),
        "premise: the poll applied the four terminals, and the four reads' bytes wait for their check"
    );
    let due = (soak.reads.iter().map(|read| read.deadline).max()).expect("four reads");
    soak.clock = Some(super::stepped::Stepped::by(due, 1));
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.stalled, soak.failure()),
        (0, 0, None),
        "each read whose bytes had arrived is checked and credited at its deadline"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// A take that sees a path error ends its read once and accepts the read's second read, which the next pick
/// writes and no take rings. The volume is of the kind `nvme` over the scripted driver, which holds an accepted
/// read until its next pick writes it, so the case reads the driver's calls on the I/O queue at each step. A
/// take reaps the first command's Data Transfer Error: the read's one failed outcome comes there and its second
/// read is accepted. The next take's pick writes the second read, and the takes make reaping polls alone. The
/// driver's ring then answers one entry behind one ordinary poll, and the script supplies the second read's
/// completion behind that ring: the case reads the driver's calls and sees no release at a device. A later take
/// applies that Data Transfer Error as one more failed read command with no second outcome, and the object
/// stays resident through the soak's maintenance.
#[test]
fn a_path_error_a_take_sees_on_scripted_nvme_ends_the_read_once_and_its_second_read_waits_for_a_ring()
 {
    use super::stepped::Stepped;
    use crate::bind::DeviceKind;
    use crate::native::{Environment, registration_tests};
    use crate::storage::device::{
        Call, calls, scripted_answers, scripted_finished, scripted_medium, scripted_silent_over,
    };
    use crate::storage::volume_fixture::{TICK, facts_for};
    use crate::storage::{Disk, PoolKind, ReadEvent, ReadStatus, ServingAuthority};
    const DATA_TRANSFER_ERROR: u16 = 0x04 << 1;
    let env = Environment::detached();
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let mut registration = registration_tests::ready(&env, &arena);
    let grant = (8, 256, 128 << 10);
    let mut disk =
        scripted_silent_over("scripted:soak-take-path-error", &mut registration, 0, grant);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(16_384).unwrap());
    drop(probe);
    let geometry = disk.geometry();
    disk.set_facts_as(
        DeviceKind::Nvme,
        facts_for(geometry.capacity, geometry.max_transfer),
    );
    scripted_medium();
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        8,
        TICK,
        &mut crate::storage::EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("premise: the volume attaches over the scripted driver");
    let reader = storage.register().unwrap();
    let config = SoakConfig {
        patience: Duration::from_secs(10),
        ..CONFIG
    };
    let mut soak = Soak::new(&storage, volume, reader, config, Vec::new());
    soak.clock = Some(Stepped::by(0, 1));
    for _ in 0..200 {
        if soak.live {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.live && soak.failure().is_none(),
        "premise: the soak's volume is live: {:?}",
        soak.failure()
    );
    publish_sized(&mut soak, 0, 1..=100);
    for _ in 0..8 {
        soak.poll();
    }
    let on_queue = |from: usize| -> Vec<Call> {
        (calls()[from..].iter().copied())
            .filter(|call| matches!(call, Call::Submit | Call::Poll | Call::Reap))
            .collect()
    };
    let rest = calls().len();
    soak.poll();
    assert_eq!(
        on_queue(rest),
        [],
        "premise: the volume is at rest, and a poll makes no call on the I/O queue"
    );
    let lease = soak
        .lookup(0)
        .expect("premise: the published key gives a lease");
    assert_eq!(
        soak.published[0].as_ref().map(|held| held.resident),
        Some(true),
        "premise: the object is resident"
    );
    let now = soak.now();
    let report = soak.volume.report();
    let (submitted, failed) = (report.reads_submitted, report.reads_failed);
    let mut mark = calls().len();
    let op = (soak.volume)
        .read(lease, u64::MAX)
        .expect("premise: the volume admits the read");
    let report = soak.volume.report();
    assert_eq!(
        (on_queue(mark), report.reads_submitted, report.reads_failed),
        (Vec::new(), submitted + 1, failed),
        "(the calls on the I/O queue, the read commands accepted, the read commands failed): the driver holds an \
         accepted read of the kind nvme, unwritten, until its next pick"
    );
    scripted_finished(&[0, 1, 0, 0, 0, 1]);
    scripted_answers(&[DATA_TRANSFER_ERROR, DATA_TRANSFER_ERROR], None);
    let mut events = Vec::with_capacity(8);
    mark = calls().len();
    soak.volume.poll_storage(now, &mut events);
    assert_eq!(
        (on_queue(mark), events.len()),
        (vec![Call::Submit, Call::Poll], 0),
        "(the calls on the I/O queue, the events): the poll writes the held read and rings it, and the device \
         has finished nothing"
    );
    mark = calls().len();
    let first = soak.volume.take_arrived(now, &mut events);
    let ended: Vec<_> = (events.drain(..))
        .map(|event| match event {
            ReadEvent::Done { op, status, .. } => Some((op, status)),
            ReadEvent::Chunk { .. } => None,
        })
        .collect();
    let report = soak.volume.report();
    assert_eq!(
        (
            on_queue(mark),
            ended,
            first.terminals,
            report.reads_submitted,
            report.reads_failed,
        ),
        (
            vec![Call::Reap],
            vec![Some((op, ReadStatus::DeviceError))],
            1,
            submitted + 2,
            failed + 1,
        ),
        "(the calls on the I/O queue, the outcomes, the terminals applied, the read commands accepted, the read \
         commands failed): the take reaps the path error, ends the read and accepts its second read, which the \
         driver holds unwritten; a take that defers the second read to a poll accepts one read command here, \
         and a take that polls through the ordinary pick makes Poll"
    );
    mark = calls().len();
    let idle = [(); 2].map(|()| {
        let taken = soak.volume.take_arrived(now, &mut events);
        (taken.terminals, taken.waiting, taken.reaped)
    });
    assert_eq!(
        (on_queue(mark), idle, events.len()),
        (
            vec![Call::Submit, Call::Reap, Call::Reap],
            [(0, false, 0); 2],
            0
        ),
        "(the calls on the I/O queue, what each take took, the events): the first take's pick writes the held \
         second read, and both takes reap and ring nothing"
    );
    mark = calls().len();
    let rung = soak.volume.ring();
    assert_eq!(
        (rung, on_queue(mark)),
        (1, vec![Call::Poll]),
        "(the entries the driver's ring answered, the calls on the I/O queue)"
    );
    mark = calls().len();
    let later = now + (4 << 20);
    let last = soak.volume.take_arrived(later, &mut events);
    let report = soak.volume.report();
    assert_eq!(
        (
            on_queue(mark),
            last.terminals,
            events.len(),
            report.reads_submitted,
            report.reads_failed,
        ),
        (vec![Call::Reap], 1, 0, submitted + 2, failed + 2),
        "(the calls on the I/O queue, the terminals applied, the events, the read commands accepted, the read \
         commands failed): the take applies the second read's path error, which is counted once and ends no \
         read a second time"
    );
    mark = calls().len();
    soak.volume.poll_storage(later, &mut events);
    let report = soak.volume.report();
    assert_eq!(
        (
            on_queue(mark),
            events.len(),
            report.reads_submitted,
            report.reads_failed,
        ),
        (Vec::new(), 0, submitted + 2, failed + 2),
        "(the calls on the I/O queue, the events, the read commands accepted, the read commands failed): the \
         poll behind the takes finds no command out"
    );
    soak.clock = Some(Stepped::by(later + 1, 1));
    for _ in 0..8 {
        soak.poll();
    }
    assert_eq!(
        (
            soak.published[0].as_ref().map(|held| held.resident),
            soak.failure(),
        ),
        (Some(true), None),
        "(whether the object is resident behind eight rounds of maintenance, the failure): the read's path \
         failure is recorded once, at its second read's terminal, four ticks behind its first command's, so \
         the place holds one mark and the object stays; a volume that records the path fault at both terminals \
         of the read evicts the object"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}
