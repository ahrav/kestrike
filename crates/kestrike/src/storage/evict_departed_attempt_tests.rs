//! The eviction commit beside a fill attempt of the victim's key, before and after the attempt's owner
//! departs.
//!
//! The eviction commit ends `Replacing` when the shard's fill table associates a current, undeparted
//! attempt with a key of the victim's fingerprint, and that removal changed nothing, the attempt
//! included. The bound is "whose owner has not departed": a departed attempt's record, still occupied
//! because a follower is joined to it or because fill service has not run, refuses nothing.
//!
//! Each test runs one history over a storage with one resident, the incumbent of `key(1)`, and one fill
//! attempt of the same key:
//!
//!   1. the attempt begins, and one eviction step runs while its owner has not departed;
//!   2. the owner departs without publishing; a history with a follower joined then runs one fill service
//!      pass, which retains the departed record for the follower, and a history without one runs none;
//!   3. one more eviction step runs.
//!
//! `history` records what each step returned and what the fill table, the incumbent's slot, a lookup and
//! a joined follower showed, into a `Seen`. It asserts nothing on the behavior under test. The fixtures end
//! when `history` returns, and the test then checks the `Seen`: first the premises, whose messages start
//! with "premise", then the two results, that step 1 ends `Replacing` with the table unchanged and the
//! incumbent resident and served, and that step 3 evicts the incumbent and leaves the fill table as the
//! departure left it, after which a follower observes how the fill ended. `judge` runs each history
//! twice, with and without the lookup between the two steps, which sets the incumbent's visited hint.
//!
//! Two tests run no departure. `a_live_fill_keeps_refusing_the_eviction_of_its_incumbent` is the sibling:
//! with the fill still live the second step also ends `Replacing`, so the eviction in the histories above
//! follows from the departure. The last test is the control with no fill at all: the same eviction step
//! evicts the incumbent.

use super::attempt_tests::{begin, records, service};
use super::evict::Commit;
use super::evict_tests::generous;
use super::fill::Record;
use super::lookup_tests::lookup;
use super::owner::Storage;
use super::publication_tests::{publish, ready_with, reserved};
use super::publish_tests::{TRIES, budget, key};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with};
use super::{AllocationId, FillEnd, FillFailure, LookupError, Observed, SlotIndex, SlotState};

/// A per-fill follower limit no test reaches.
const FOLLOWERS: u64 = u64::MAX;

/// How the attempt's owner departs without publishing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Departure {
    /// The attempt is aborted before it reserved storage.
    AttemptAborted,
    /// The fill reserved storage and is then aborted.
    FillAborted,
    /// The fill reserved storage and then fails with a device error.
    FillFailed,
}

/// What keeps the departed attempt's record occupied at step 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// A follower joined the fill before its owner departed and is still joined: the one fill service pass
    /// that follows the departure retains the record for it.
    Follower,
    /// Fill service has not run since the owner departed.
    Unserviced,
}

/// What one history showed, in the order it happened.
#[derive(Debug)]
struct Seen {
    /// The allocation published for `key(1)` before the attempt began.
    incumbent: AllocationId,
    /// The fill table before the attempt began.
    before: Vec<Record>,
    /// The fill table while the attempt is current, before step 1.
    current: Vec<Record>,
    /// The commit of step 1, the eviction step beside the current attempt.
    beside: Option<Commit>,
    /// The fill table after step 1.
    unchanged: Vec<Record>,
    /// The incumbent's slot state before step 1, after step 1 and after step 3.
    states: [Option<SlotState>; 3],
    /// What a lookup of `key(1)` returned after step 1; `None` in a history that makes no lookup there.
    served: Option<Result<AllocationId, LookupError>>,
    /// The fill table after the owner departed and, in a history with a follower, after the service pass.
    departed: Vec<Record>,
    /// The commit of step 3, the eviction step after the departure.
    after: Option<Commit>,
    /// The fill table after step 3.
    settled: Vec<Record>,
    /// What a lookup of `key(1)` returned after step 3.
    gone: Result<AllocationId, LookupError>,
    /// What the follower observed after step 3 and that lookup; `None` without a follower.
    observed: Option<Result<Observed, String>>,
}

fn step(storage: &Storage<TestPlatform>) -> Option<Commit> {
    storage
        .evict_step(&mut generous(), |_, _| true)
        .ok()
        .and_then(|report| report.commit)
}

fn found(storage: &Storage<TestPlatform>, n: u8) -> Result<AllocationId, LookupError> {
    let mut reader = storage.register().unwrap();
    lookup(&mut reader, &key(n), TRIES).map(|lease| lease.id())
}

/// The state of the slot `id` names.
fn state(storage: &Storage<TestPlatform>, id: AllocationId) -> Option<SlotState> {
    storage
        .slot_state(SlotIndex(id.slot_index()))
        .map(|(state, _)| state)
}

/// One shard of four fill records, lease limit 16 and eight rights per object, as storage/join_tests.rs builds it.
fn ready() -> Storage<TestPlatform> {
    ready_with(4, 16, 8)
}

/// Runs the history. `lookup_between` makes the lookup of `key(1)` between the two steps.
fn history(departure: Departure, kept: Kept, lookup_between: bool) -> Seen {
    let storage = ready();
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let incumbent = publish(&storage, &mut dev, &k, &[1; 20]).unwrap().id();
    let before = records(&storage);
    let depart: Box<dyn FnOnce() + '_> = match departure {
        Departure::AttemptAborted => {
            let attempt = begin(&storage, &k).unwrap();
            Box::new(move || attempt.abort())
        }
        Departure::FillAborted => {
            let fill = reserved(&storage, &k, &[2; 20]).unwrap();
            Box::new(move || fill.abort())
        }
        Departure::FillFailed => {
            let fill = reserved(&storage, &k, &[2; 20]).unwrap();
            Box::new(move || fill.fail(FillFailure::DeviceError))
        }
    };
    let follower = (kept == Kept::Follower).then(|| {
        storage
            .join_fill(&k, FOLLOWERS, TRIES, &mut budget())
            .unwrap()
    });
    let current = records(&storage);
    let resident = state(&storage, incumbent);
    let beside = step(&storage);
    let unchanged = records(&storage);
    let held = state(&storage, incumbent);
    let served = lookup_between.then(|| found(&storage, 1));
    depart();
    if kept == Kept::Follower {
        service(&storage);
    }
    let departed = records(&storage);
    let after = step(&storage);
    let settled = records(&storage);
    let evicted = state(&storage, incumbent);
    let gone = found(&storage, 1);
    let observed = follower.as_ref().map(|follower| {
        follower
            .observe(TRIES, &mut budget())
            .map_err(|error| format!("{error:?}"))
    });
    drop(follower);
    drop(dev);
    drop(buffers);
    drop(storage);
    Seen {
        incumbent,
        before,
        current,
        beside,
        unchanged,
        states: [resident, held, evicted],
        served,
        departed,
        after,
        settled,
        gone,
        observed,
    }
}

#[unit_fixture]
fn undeparted(records: &[Record]) -> usize {
    let current = |record: &&Record| {
        matches!(
            record,
            Record::Occupied {
                departed: false,
                revoked: false,
                ..
            }
        )
    };
    records.iter().filter(current).count()
}

#[unit_fixture]
/// Occupied records whose owner departed and that no invalidation or publication revoked.
fn left_behind(records: &[Record]) -> usize {
    let left = |record: &&Record| {
        matches!(
            record,
            Record::Occupied {
                departed: true,
                revoked: false,
                ..
            }
        )
    };
    records.iter().filter(left).count()
}

#[unit_fixture]
fn judge(departure: Departure, kept: Kept) {
    for lookup_between in [true, false] {
        judge_history(departure, kept, lookup_between);
    }
}

#[unit_fixture]
fn judge_history(departure: Departure, kept: Kept, lookup_between: bool) {
    let seen = history(departure, kept, lookup_between);
    assert_eq!(
        (undeparted(&seen.before), left_behind(&seen.before)),
        (0, 0),
        "premise, no attempt is associated with a key before the attempt begins: {seen:?}"
    );
    assert_eq!(
        (undeparted(&seen.current), left_behind(&seen.current)),
        (1, 0),
        "premise, the attempt is current and its owner has not departed: {seen:?}"
    );
    assert_eq!(
        seen.states[0],
        Some(SlotState::Resident),
        "premise, the incumbent is resident before the first step: {seen:?}"
    );
    assert_eq!(
        (undeparted(&seen.departed), left_behind(&seen.departed)),
        (0, 1),
        "premise, the owner departed and its record is still occupied and associated: {seen:?}"
    );
    assert_eq!(
        (seen.beside, &seen.unchanged, seen.states[1], seen.served),
        (
            Some(Commit::Replacing),
            &seen.current,
            Some(SlotState::Resident),
            lookup_between.then_some(Ok(seen.incumbent))
        ),
        "beside a current, undeparted attempt the commit is Replacing, the fill table is unchanged, the \
         incumbent stays resident and a lookup serves it: {seen:?}"
    );
    assert!(
        matches!(seen.after, Some(Commit::Evicted { victim, .. }) if victim == seen.incumbent),
        "a departed attempt's record refuses nothing, the next step evicts the incumbent: {seen:?}"
    );
    assert_eq!(
        seen.settled, seen.departed,
        "the evicting commit leaves the fill table as the departure left it: {seen:?}"
    );
    assert_ne!(
        seen.states[2],
        Some(SlotState::Resident),
        "the evicted incumbent is no longer resident: {seen:?}"
    );
    assert_eq!(
        seen.gone,
        Err(LookupError::Missing),
        "the evicted incumbent is no longer served: {seen:?}"
    );
    let ended = match departure {
        Departure::FillFailed => FillEnd::Failed(FillFailure::DeviceError),
        Departure::FillAborted | Departure::AttemptAborted => FillEnd::Missing,
    };
    assert_eq!(
        seen.observed,
        (kept == Kept::Follower).then_some(Ok(Observed::Ended(ended))),
        "a follower, still joined through the eviction, then observes how the fill ended: {seen:?}"
    );
}

#[test]
fn a_failed_fill_a_follower_keeps_occupied_refuses_nothing() {
    judge(Departure::FillFailed, Kept::Follower);
}

#[test]
fn an_aborted_fill_a_follower_keeps_occupied_refuses_nothing() {
    judge(Departure::FillAborted, Kept::Follower);
}

#[test]
fn a_failed_fill_before_fill_service_refuses_nothing() {
    judge(Departure::FillFailed, Kept::Unserviced);
}

#[test]
fn an_aborted_fill_before_fill_service_refuses_nothing() {
    judge(Departure::FillAborted, Kept::Unserviced);
}

#[test]
fn an_aborted_attempt_before_fill_service_refuses_nothing() {
    judge(Departure::AttemptAborted, Kept::Unserviced);
}

/// The sibling without the departure, with and without a follower: the fill stays live over two steps.
/// Both end `Replacing` with the incumbent resident, a lookup still serves it, and a follower observes the
/// failure that ends the fill afterwards.
#[test]
fn a_live_fill_keeps_refusing_the_eviction_of_its_incumbent() {
    for joined in [true, false] {
        let label = if joined {
            "a live fill with a follower"
        } else {
            "a live fill with no follower"
        };
        let storage = ready();
        let buffers = arena_with(4, 5);
        let mut dev = Device::new(&storage, &buffers);
        let k = key(1);
        let incumbent = publish(&storage, &mut dev, &k, &[1; 20]).unwrap().id();
        let fill = reserved(&storage, &k, &[2; 20]).unwrap();
        let follower = joined.then(|| {
            storage
                .join_fill(&k, FOLLOWERS, TRIES, &mut budget())
                .unwrap()
        });
        let before = state(&storage, incumbent);
        let live = (step(&storage), state(&storage, incumbent));
        let next = (step(&storage), state(&storage, incumbent));
        let served = found(&storage, 1);
        // The fill ends here, so a follower observes one failure.
        fill.fail(FillFailure::DeviceError);
        let observed = follower.as_ref().map(|follower| {
            follower
                .observe(TRIES, &mut budget())
                .map_err(|error| format!("{error:?}"))
        });
        drop(follower);
        drop(dev);
        drop(buffers);
        drop(storage);
        assert_eq!(
            before,
            Some(SlotState::Resident),
            "{label}, premise: the incumbent is resident before the first step"
        );
        assert_eq!(
            live,
            (Some(Commit::Replacing), Some(SlotState::Resident)),
            "{label}, premise: a fill that can still publish refuses the eviction as Replacing and the \
             incumbent stays resident"
        );
        assert_eq!(
            next,
            (Some(Commit::Replacing), Some(SlotState::Resident)),
            "{label}: with no departure the next step refuses again and the incumbent stays resident"
        );
        assert_eq!(
            served,
            Ok(incumbent),
            "{label}: a lookup still finds the incumbent"
        );
        assert_eq!(
            observed,
            joined.then_some(Ok(Observed::Ended(FillEnd::Failed(
                FillFailure::DeviceError
            )))),
            "{label}: the follower observes the failure that ended the run"
        );
    }
}

/// The control without a fill: the same eviction step over the same resident evicts it.
#[test]
fn with_no_fill_the_step_evicts_the_incumbent() {
    let storage = ready();
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let incumbent = publish(&storage, &mut dev, &key(1), &[1; 20]).unwrap().id();
    let table = records(&storage);
    let commit = step(&storage);
    let gone = found(&storage, 1);
    drop(dev);
    drop(buffers);
    drop(storage);
    assert_eq!(
        (undeparted(&table), left_behind(&table)),
        (0, 0),
        "premise, no attempt is associated with a key: {table:?}"
    );
    assert!(
        matches!(commit, Some(Commit::Evicted { victim, .. }) if victim == incumbent),
        "with no attempt the step evicts the incumbent: {commit:?}"
    );
    assert_eq!(gone, Err(LookupError::Missing));
}
