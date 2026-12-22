//! From the module documentation of `storage::batch`: repeated keys acquire
//! distinct rights, never a shared lease. A later element's refusal never touches an earlier element's lease;
//! close or invalidation may land between elements and the elements after it see it as the scalar path does.
//!
//! The scenario runs `Registration::lookup_batch` on an indexed, heap-backed storage with published objects,
//! three ways. (1) One key fills the whole batch: every slot holds a lease, the object's reference count rises
//! by the batch width, and each dropped lease returns exactly one reference and one credit. (2) Admission
//! closes while the batch waits before its second element: the call still returns `Ok(())`, the first
//! element's lease is held and reads its payload, and every later slot holds the `Closed` a scalar lookup
//! returns in that state. (3) The second key is invalidated while the batch waits before its second element:
//! that slot alone holds the `Missing` a scalar lookup returns in that state, and the slots before and after
//! it are hits. The sibling runs the same three-key batch with a pause before the second element during which
//! nothing happens, and every slot is a hit, so the refusals of (2) and (3) come from the close and the
//! invalidation and not from the pause.
//!
//! The pause is the hook `storage::lookup::INTERPOSE` at `Pause::Element`, which `lookup_batch` reaches before
//! each element. The hook lets the first element pass and re-arms itself, then holds the batch's thread on
//! two barriers while a second thread closes or invalidates, so the change is complete before the second
//! element starts.
//!
//! Each test computes its observations into plain values, drops its fixtures, and only then asserts, so a
//! failed check ends in libtest's `FAILED` line.

use super::batch::{BatchError, BatchSlot};
use super::batch_tests::{arm, key, publish, ready};
use super::budget::WorkBudget;
use super::lookup::LookupError;
use super::lookup_tests::{hit_key, paused_with, place_record};
use super::owner::Storage;
use super::publish_tests::{BATCH_MAX, RETRIES, TRIES, budget, refs};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena};
use super::{Registration, RetireOutcome};

/// A deadline 100 seconds into the engine's nanosecond timeline, past every clock sample a test supplies.
const DEADLINE: u64 = 100 * 1_000_000_000;

/// The three distinct keys of the batches that are paused between elements.
const KEYS: [u8; 3] = [0x51, 0x52, 0x53];

/// What one result slot holds after a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The call left the slot as the caller passed it.
    Empty,
    /// A lease, with the first byte of the key its object carries.
    Hit(u8),
    Refused(LookupError),
}

#[unit_fixture]
fn body(n: u8) -> Vec<u8> {
    vec![n; 20 + usize::from(n % 7)]
}

#[unit_fixture]
/// Room for a whole batch of hits.
fn generous() -> WorkBudget {
    WorkBudget::new(1024)
}

#[unit_fixture]
fn empty<'s>(n: usize) -> Vec<BatchSlot<'s, TestPlatform>> {
    std::iter::repeat_with(|| None).take(n).collect()
}

#[unit_fixture]
fn slots(outputs: &[BatchSlot<'_, TestPlatform>]) -> Vec<Slot> {
    outputs
        .iter()
        .map(|slot| match slot {
            None => Slot::Empty,
            Some(Ok(lease)) => Slot::Hit(hit_key(lease)[0]),
            Some(Err(error)) => Slot::Refused(*error),
        })
        .collect()
}

fn reserved(storage: &Storage<TestPlatform>) -> usize {
    storage.lease_report().unwrap().reserved
}

#[unit_fixture]
/// Runs the batch of [`KEYS`] on `reader`, paused before its second element while `action` runs to its end
/// on another thread, and returns what the call returned.
fn batch_paused_before_second<'s>(
    storage: &'s Storage<TestPlatform>,
    reader: &mut Registration<'s, TestPlatform>,
    outputs: &mut [BatchSlot<'s, TestPlatform>],
    action: impl FnOnce(&Storage<TestPlatform>) + Send,
) -> Result<(), BatchError> {
    let keys = KEYS.map(key);
    paused_with(
        storage,
        |start, done| arm(start, done, 1),
        action,
        || reader.lookup_batch(&keys, outputs, RETRIES, &mut generous()),
    )
}

#[unit_fixture]
/// The outcome of a scalar lookup of each of [`KEYS`] on `reader` in its storage's present state; a hit's
/// lease is dropped at once.
fn scalar(reader: &mut Registration<'_, TestPlatform>) -> Vec<Slot> {
    KEYS.iter()
        .map(|&n| match reader.lookup(&key(n), RETRIES, &mut budget()) {
            Ok(lease) => Slot::Hit(hit_key(&lease)[0]),
            Err(error) => Slot::Refused(error),
        })
        .collect()
}

/// What the repeated-key batch showed.
#[derive(Debug, PartialEq, Eq)]
struct Repeated {
    call: Result<(), BatchError>,
    slots: Vec<Slot>,
    /// References to the object and credits reserved, with every lease of the batch held.
    held: (usize, usize),
    /// After each lease dropped, last slot first: whether it read the placed payload, then the references
    /// and the credits that remained.
    dropped: Vec<(bool, usize, usize)>,
}

#[test]
fn a_repeated_key_takes_one_lease_and_one_right_for_each_element() {
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let id = publish(&storage, key(0x31), DEADLINE, &body(0x31));
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = place_record(&storage, &dev, key(0x31), id, &body(0x31));
    let mut reader = storage.register().unwrap();
    let before = (refs(&storage, id), reserved(&storage));
    let keys = [key(0x31); BATCH_MAX];
    let mut outputs = empty(BATCH_MAX);
    let call = reader.lookup_batch(&keys, &mut outputs, RETRIES, &mut generous());
    let filled = slots(&outputs);
    let held = (refs(&storage, id), reserved(&storage));
    let mut dropped = Vec::new();
    while let Some(slot) = outputs.pop() {
        let read = match slot {
            Some(Ok(lease)) => dev.read(&lease) == payload,
            _ => false,
        };
        dropped.push((read, refs(&storage, id), reserved(&storage)));
    }
    let seen = Repeated {
        call,
        slots: filled,
        held,
        dropped,
    };
    drop(outputs);
    drop(reader);
    drop(dev);
    drop(buffers);
    drop(storage);

    // The index's own reference and no credit before the batch.
    assert_eq!(before, (1, 0));
    assert_eq!(
        seen,
        Repeated {
            call: Ok(()),
            slots: vec![Slot::Hit(0x31); BATCH_MAX],
            held: (1 + BATCH_MAX, BATCH_MAX),
            dropped: (0..BATCH_MAX)
                .rev()
                .map(|left| (true, 1 + left, left))
                .collect(),
        }
    );
}

/// What a batch paused before its second element showed.
#[derive(Debug, PartialEq, Eq)]
struct Paused {
    call: Result<(), BatchError>,
    slots: Vec<Slot>,
    /// Whether the first slot's lease read the payload placed for the first key, after the batch returned.
    first_reads: bool,
    /// Credits reserved while the batch's results are held, and after they are dropped.
    reserved: (usize, usize),
    /// A scalar lookup of each key after the batch, in the state the pause left.
    scalar: Vec<Slot>,
}

#[unit_fixture]
/// Publishes [`KEYS`], runs their batch paused before the second element while `action` runs, and reads
/// what the batch left.
fn paused_batch(action: impl FnOnce(&Storage<TestPlatform>) + Send) -> Paused {
    let storage = ready();
    storage.platform.ticks(&[Some(1)]);
    let ids = KEYS.map(|n| publish(&storage, key(n), DEADLINE, &body(n)));
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = place_record(&storage, &dev, key(KEYS[0]), ids[0], &body(KEYS[0]));
    let mut reader = storage.register().unwrap();
    let mut outputs = empty(KEYS.len());
    let call = batch_paused_before_second(&storage, &mut reader, &mut outputs, action);
    let filled = slots(&outputs);
    let first_reads = match &outputs[0] {
        Some(Ok(lease)) => dev.read(lease) == payload,
        _ => false,
    };
    let held = reserved(&storage);
    drop(outputs);
    let released = reserved(&storage);
    let scalar = scalar(&mut reader);
    drop(reader);
    drop(dev);
    drop(buffers);
    drop(storage);
    Paused {
        call,
        slots: filled,
        first_reads,
        reserved: (held, released),
        scalar,
    }
}

#[test]
fn a_close_between_elements_leaves_the_call_ok_and_refuses_only_the_later_elements() {
    let seen = paused_batch(Storage::close);
    let closed = Slot::Refused(LookupError::Closed);
    assert_eq!(
        seen,
        Paused {
            call: Ok(()),
            slots: vec![Slot::Hit(KEYS[0]), closed, closed],
            first_reads: true,
            reserved: (1, 0),
            scalar: vec![closed; 3],
        }
    );
}

#[test]
fn an_invalidation_between_elements_misses_only_that_keys_later_element() {
    let seen = paused_batch(|storage| {
        let invalidated = storage
            .invalidate(&key(KEYS[1]), TRIES, &mut budget())
            .unwrap();
        assert_eq!(
            invalidated.removed.map(|(_, outcome)| outcome),
            Some(RetireOutcome::Recorded)
        );
    });
    let missing = Slot::Refused(LookupError::Missing);
    assert_eq!(
        seen,
        Paused {
            call: Ok(()),
            slots: vec![Slot::Hit(KEYS[0]), missing, Slot::Hit(KEYS[2])],
            first_reads: true,
            reserved: (2, 0),
            scalar: vec![Slot::Hit(KEYS[0]), missing, Slot::Hit(KEYS[2])],
        }
    );
}

#[test]
fn a_pause_between_elements_with_no_change_leaves_every_element_a_hit() {
    let seen = paused_batch(|_| {});
    let hits: Vec<Slot> = KEYS.iter().map(|&n| Slot::Hit(n)).collect();
    assert_eq!(
        seen,
        Paused {
            call: Ok(()),
            slots: hits.clone(),
            first_reads: true,
            reserved: (3, 0),
            scalar: hits,
        }
    );
}
