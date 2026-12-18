//! `poll_helpers` adopts the attempt's terminals; a slot job's panic fails the slot decode, and any other
//! panic, a conversion's here, closes the attempt with no write.
//!
//! Every test runs a sourced warm attach over the media and the shard record a predecessor tenure
//! left. Tenure A publishes and captures COUNT objects and is lost without quiesce
//! (`storage::warm_sim::tenure_a_with`, `shard_store`). The named standby takes the volume over by
//! `Takeover::run`, and the authority that takeover reached carries the warm source of the attach
//! (`ServingAuthority::restarted`, `attach_successor`). The recovery helpers run inline, so no tick
//! depends on thread timing, and the tick loop is bounded: an attempt still bootstrapping at the bound
//! is a failed check, not a hang.
//!
//! - `a_panicking_conversion_job_closes_the_attempt_and_writes_nothing`: every conversion job panics
//!   (the plant `warm::PANIC`). The attempt must end `MetadataFailed` with readiness `Closed` inside
//!   the tick bound, the device accepted no write, no slot is resident and the media are byte for byte
//!   as the predecessor left them. This is the arm of `poll_helpers` that contains a panic outside a
//!   slot read.
//! - `a_panicking_slot_job_fails_the_decode_and_writes_nothing`: every slot decode job panics (the
//!   plant `helpers::PANIC`). The attempt must end `MetadataFailed` with readiness `Withheld`, with the
//!   same four facts.
//! - `the_same_media_load_warm_and_serve_without_a_plant`: the control. The same steps with no plant,
//!   over media a planted attempt of each kind already ran on: the load opens, every captured object is
//!   resident, the volume reaches `Live` and a read of a restored object delivers its exact bytes. So
//!   the planted attempts' outcomes come from the panics, and they left the media loadable.
//!
//! Each test decides what it saw into plain values, lets its fixtures go, and asserts last.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, fence_page_zero, stored_c, takeover_of,
};
use crate::storage::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use crate::storage::store_tests::client as store_client;
use crate::storage::warm_sim::{
    TenureA, attach_successor, object_key, shard_store, storage, tenure_a_with,
};
use crate::storage::{
    INLINE_RECOVERY, MetadataOutcome, Operation, ReadEvent, ReadStatus, Readiness,
    ServingAuthority, WorkBudget,
};

/// The objects tenure A publishes and captures.
const COUNT: u8 = 6;
/// The restored object the control reads.
const READ: u8 = 4;
/// The ticks an attempt gets to leave its bootstrap, and a read to end.
const TICKS: usize = 256;

/// Which helper jobs panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    /// Every slot decode job, through `helpers::PANIC`.
    SlotJob,
    /// Every conversion job, through `warm::PANIC`.
    Conversion,
}

impl Plant {
    fn set(self, on: bool) {
        match self {
            Self::None => {}
            Self::SlotJob => super::helpers::PANIC.with(|panic| panic.set(on)),
            Self::Conversion => super::warm::PANIC.with(|panic| panic.set(on)),
        }
    }
}

/// The payload tenure A gives object `n`: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

/// What one attach showed, in plain values.
#[derive(Debug)]
struct Seen {
    /// The attempt was still bootstrapping after `TICKS` ticks.
    bootstrapping: bool,
    outcome: MetadataOutcome,
    /// The readiness the bootstrap left, before any replay.
    readiness: Readiness,
    /// Writes the device accepted.
    writes: usize,
    /// Slots the storage holds resident; `None` when the pool is not live.
    resident: Option<usize>,
    /// Whether the media equal the bytes the predecessor left.
    media_kept: bool,
    /// For a read after the load: the readiness after replay, the read's outcome and its bytes.
    read: Option<(Readiness, Option<ReadStatus>, Vec<u8>)>,
}

/// The named standby's takeover of the shard record `a` left, its sourced warm attach of `a`'s media
/// with `plant` set for the whole bootstrap, and, when `read` names an object and the load opened,
/// the replay to `Live` and one read of that object.
fn attached(a: &TenureA, plant: Plant, read: Option<u8>) -> Seen {
    let before = a.media.borrow().clone();
    let records = shard_store(a.named, false);
    fence_page_zero(&records);
    let reservation = a_holds_c_registered();
    // The premises: the production takeover succeeds and names A's checkpoint as the warm source.
    let mut card = Card::new(c_pair(), &reservation);
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut store_client(&records), &stored_c(), &mut card)
        .expect("the named standby's takeover");
    assert!(taken.warm().is_some(), "the record names the checkpoint");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);

    let storage = storage(1);
    let buffers = arena_with(16, 9);
    let inline = INLINE_RECOVERY.with(|inline| inline.replace(true));
    plant.set(true);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    let mut events: Vec<ReadEvent<'_>> = Vec::with_capacity(16);
    for _ in 0..TICKS {
        if !volume.readiness().initializing() {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut events);
        events.clear();
    }
    plant.set(false);
    INLINE_RECOVERY.with(|flag| flag.set(inline));

    let bootstrapping = volume.readiness().initializing();
    let outcome = volume.metadata_outcome();
    let readiness = volume.readiness();
    let writes = control.accepted(Operation::Write);
    let mut facts = Vec::new();
    let resident = (storage.slot_facts_into(&mut facts).ok())
        .map(|()| facts.iter().filter(|fact| fact.resident).count());
    let media_kept = a.media.borrow()[..] == before[..];

    let mut seen_read = None;
    if let Some(n) = read.filter(|_| outcome == MetadataOutcome::Open) {
        if volume.begin_replay(storage.feed_contract(), 0) == Ok(Readiness::Replaying) {
            let _ = volume.complete_replay();
        }
        let live = volume.readiness();
        let (mut status, mut bytes) = (None, Vec::new());
        if let Ok(mut reader) = storage.register() {
            let started = volume.read_key(
                &mut reader,
                &object_key(n),
                4,
                &mut WorkBudget::new(1 << 20),
                u64::MAX,
            );
            if started.is_ok() {
                for _ in 0..TICKS {
                    control.tick(64);
                    let _ = volume.poll_storage(0, &mut events);
                    for event in events.drain(..) {
                        match event {
                            ReadEvent::Chunk { chunk, .. } => {
                                bytes.extend_from_slice(chunk.bytes())
                            }
                            ReadEvent::Done { status: ended, .. } => status = Some(ended),
                        }
                    }
                    if status.is_some() {
                        break;
                    }
                }
            }
        }
        seen_read = Some((live, status, bytes));
    }

    // Let the fixtures go.
    drop(events);
    drop(volume);
    drop(control);
    drop(buffers);
    drop(storage);
    Seen {
        bootstrapping,
        outcome,
        readiness,
        writes,
        resident,
        media_kept,
        read: seen_read,
    }
}

/// Asserts what must hold of an attempt whose helper job panicked: it ended `MetadataFailed`
/// inside the tick bound with admission closed at `readiness`, and nothing was written or installed.
fn assert_contained(seen: &Seen, readiness: Readiness) {
    assert!(
        !seen.bootstrapping,
        "the attempt is still bootstrapping after {TICKS} ticks: {seen:?}"
    );
    assert_eq!(
        (seen.outcome, seen.readiness),
        (MetadataOutcome::MetadataFailed, readiness),
        "a helper job's panic ends the attempt MetadataFailed with admission closed: {seen:?}"
    );
    assert_eq!(seen.writes, 0, "the device took no write");
    assert_eq!(seen.resident, Some(0), "no entry is resident");
    assert!(
        seen.media_kept,
        "the media are as the predecessor left them"
    );
}

#[test]
fn a_panicking_conversion_job_closes_the_attempt_and_writes_nothing() {
    let a = tenure_a_with(COUNT, content);
    let seen = attached(&a, Plant::Conversion, None);
    drop(a);

    assert_contained(&seen, Readiness::Closed);
}

#[test]
fn a_panicking_slot_job_fails_the_decode_and_writes_nothing() {
    let a = tenure_a_with(COUNT, content);
    let seen = attached(&a, Plant::SlotJob, None);
    drop(a);

    assert_contained(&seen, Readiness::Withheld);
}

#[test]
fn the_same_media_load_warm_and_serve_without_a_plant() {
    let a = tenure_a_with(COUNT, content);
    // A planted attempt of each kind runs first, so the relaunch reads media they were attached to.
    let slot_job = attached(&a, Plant::SlotJob, None);
    let conversion = attached(&a, Plant::Conversion, None);
    let seen = attached(&a, Plant::None, Some(READ));
    drop(a);

    assert!(
        slot_job.media_kept && conversion.media_kept,
        "the planted attempts kept the media"
    );
    assert!(
        !seen.bootstrapping,
        "the relaunch left its bootstrap: {seen:?}"
    );
    assert_eq!(
        seen.outcome,
        MetadataOutcome::Open,
        "the relaunch loads warm: {seen:?}"
    );
    assert_eq!(seen.writes, 0, "a warm attach writes nothing");
    assert_eq!(
        seen.resident,
        Some(usize::from(COUNT)),
        "every captured object is resident"
    );
    assert!(
        seen.media_kept,
        "the media are as the predecessor left them"
    );
    let (live, status, bytes) = seen.read.expect("the relaunch read a restored object");
    assert_eq!(live, Readiness::Live, "the relaunch reached Live");
    assert_eq!(
        status,
        Some(ReadStatus::Complete),
        "the read of a restored object completes"
    );
    assert_eq!(
        bytes,
        content(READ),
        "the restored object serves its exact bytes"
    );
}
