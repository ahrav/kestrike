//! The expiry sweep's candidate is removed by exact identity after the gate is released, routed from its stored
//! fingerprint, without the eviction commit's association check: an expired incumbent can never be served, so a
//! current replacement attempt stays intact and its later publication is a vacant insert.
//!
//! The scenario publishes key 1 with a deadline of 10 seconds, begins a replacement attempt for key 1, moves the
//! clock to 20 seconds and runs `expire_step`. It then lets the attempt reserve, receive its bytes and publish
//! with a deadline of 100 seconds, and looks key 1 up. It reads:
//!
//! 1. the sweep's commit, which must be `Evicted` and name the incumbent's identity;
//! 2. the incumbent's slot after the sweep, which must be `Retired` at the incumbent's incarnation, and the
//!    same again after the attempt published: the publication found no mapping to end;
//! 3. the attempt's fill record after the sweep, which must be occupied, not departed and not revoked;
//! 4. the bytes the attempt's lease and a later lookup of key 1 read, which must be the attempt's.
//!
//! The sibling runs the same steps with the incumbent unexpired (a deadline of 100 seconds) and `evict_step` in
//! place of the sweep. The eviction commit keeps its association check: the commit is `Replacing`, the incumbent
//! stays resident and served, and the attempt stays current. Its publication then ends the incumbent's mapping,
//! which is the replacement the expired case must not be.
//!
//! Each run records what it sees into a value and drops every fixture before the test asserts, so a failure
//! unwinds through no fixture.

use super::admission::Decision;
use super::attempt_tests::{begin, live, records};
use super::evict::Commit;
use super::evict_tests::{generous, ready};
use super::lookup_tests::{body, key, lookup, publish, ticks};
use super::publish_tests::{RETRIES, TRIES};
use super::tables::{SlotIndex, SlotState};
use super::volume_fixture;
use super::{AllocationId, FillPublishError};

/// One second on the engine's nanosecond timeline.
const SECOND: u64 = 1_000_000_000;

/// The replacement's deadline, past every sample of a run.
const LATER: u64 = 100 * SECOND;

/// Which step meets the incumbent while the replacement attempt is current.
#[derive(Clone, Copy)]
enum Step {
    /// The incumbent's deadline passed and the expiry sweep runs.
    Expire,
    /// The incumbent is unexpired and the eviction step runs.
    Evict,
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    incumbent: AllocationId,
    /// The step's commit.
    commit: Option<Commit>,
    /// The incumbent's slot after the step, and after the attempt published.
    slot: [Option<(SlotState, u32)>; 2],
    /// Whether the attempt's fill record was current and not revoked after the step.
    attempt_live: bool,
    /// The identity a lookup of the key returned after the step and before the publication, if it hit.
    served: Option<AllocationId>,
    /// The bytes the replacement wrote, those its lease read back and those a later lookup of the key read.
    payload: Vec<u8>,
    published: Vec<u8>,
    looked_up: Vec<u8>,
    /// The identity the later lookup returned.
    replacement: AllocationId,
}

fn run(step: Step) -> Seen {
    let storage = ready(8);
    let deadline = match step {
        Step::Expire => 10 * SECOND,
        Step::Evict => LATER,
    };
    let incumbent = publish(&storage, key(1), deadline, &body(1));
    let slot = SlotIndex(incumbent.slot_index());
    let attempt = begin(&storage, &key(1)).unwrap();
    let serial = attempt.serial();
    ticks(&storage, &[Some(20 * SECOND)]);
    let commit = match step {
        Step::Expire => storage.expire_step(&mut generous()).unwrap().commit,
        Step::Evict => {
            (storage.evict_step(&mut generous(), |_, _| true))
                .unwrap()
                .commit
        }
    };
    let after_step = storage.slot_state(slot);
    let attempt_live = records(&storage).contains(&live(serial));
    let mut reader = storage.register().unwrap();
    ticks(&storage, &[Some(20 * SECOND)]);
    let served = (lookup(&mut reader, &key(1), RETRIES).ok()).map(|lease| lease.id());

    let Decision::Admit(admitted) = storage.decide_admission(Some(4), Some(20)) else {
        panic!("premise: admission refused the replacement");
    };
    let buffers = volume_fixture::arena();
    let (mut volume, control) = volume_fixture::attach(&storage, &buffers);
    let mut fill = attempt
        .reserve_storage(admitted, Some(4), Some(20), TRIES, &mut generous())
        .expect("premise: the attempt reserves");
    let payload: Vec<u8> = key(1)[..4].iter().copied().chain([3; 20]).collect();
    volume_fixture::receive_all(&mut fill, &mut volume, &control, &payload, 64);
    volume_fixture::settle(&mut volume, &control);
    ticks(&storage, &[Some(21 * SECOND)]);
    let published: Result<_, FillPublishError> =
        fill.publish(&mut volume, LATER, TRIES, &mut generous());
    let lease = published.expect("premise: the attempt publishes");
    let published = volume_fixture::read_back(&mut volume, &control, &lease).bytes;
    drop(lease);
    let after_publication = storage.slot_state(slot);
    ticks(&storage, &[Some(21 * SECOND)]);
    let lease = lookup(&mut reader, &key(1), RETRIES).expect("premise: the replacement is served");
    let looked_up = volume_fixture::read_back(&mut volume, &control, &lease).bytes;
    let replacement = lease.id();
    drop(lease);
    Seen {
        incumbent,
        commit,
        slot: [after_step, after_publication],
        attempt_live,
        served,
        payload,
        published,
        looked_up,
        replacement,
    }
}

/// The replacement's publication and the later lookup both read the replacement's bytes, under an identity
/// other than the incumbent's.
fn replacement_is_served(seen: &Seen) {
    assert_eq!(
        (&seen.published, &seen.looked_up),
        (&seen.payload, &seen.payload),
        "the attempt's publication is not what the key serves: {seen:?}"
    );
    assert_ne!(seen.replacement, seen.incumbent, "{seen:?}");
}

/// The sweep removes the expired incumbent although a replacement attempt for its key is current, leaves the
/// attempt current and unrevoked, and the attempt's publication finds the incumbent's slot already retired.
#[test]
fn expiry_removes_the_incumbent_and_leaves_its_replacement_attempt_current() {
    let seen = run(Step::Expire);
    assert!(
        matches!(seen.commit, Some(Commit::Evicted { victim, .. }) if victim == seen.incumbent),
        "the sweep did not remove the expired incumbent by its identity: {seen:?}"
    );
    assert_eq!(
        seen.slot[0],
        Some((SlotState::Retired, seen.incumbent.incarnation())),
        "the expired incumbent's slot is not retired at the incumbent's incarnation after the sweep: {seen:?}"
    );
    assert!(
        seen.attempt_live,
        "the sweep ended or revoked the replacement attempt: {seen:?}"
    );
    assert_eq!(seen.served, None, "an expired incumbent is never served");
    replacement_is_served(&seen);
    // The slot was retired before the publication (above), and the publication left it as it was.
    assert_eq!(
        seen.slot[1], seen.slot[0],
        "the attempt's publication was not a vacant insert: it changed the incumbent's slot: {seen:?}"
    );
}

/// The sibling: an unexpired incumbent with the same attempt current. The eviction step refuses its candidate as
/// `Replacing`, the incumbent stays resident and served, the attempt stays current, and the attempt's
/// publication is the step that retires the incumbent.
#[test]
fn eviction_refuses_an_unexpired_incumbent_whose_key_has_a_current_attempt() {
    let seen = run(Step::Evict);
    assert_eq!(seen.commit, Some(Commit::Replacing), "{seen:?}");
    assert_eq!(
        seen.slot[0],
        Some((SlotState::Resident, seen.incumbent.incarnation())),
        "the incumbent stays resident at its incarnation: {seen:?}"
    );
    assert!(seen.attempt_live, "the attempt stays current: {seen:?}");
    assert_eq!(seen.served, Some(seen.incumbent), "{seen:?}");
    replacement_is_served(&seen);
    assert_ne!(
        seen.slot[1].map(|(state, _)| state),
        Some(SlotState::Resident),
        "the replacement ends the incumbent's mapping: {seen:?}"
    );
}
