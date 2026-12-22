//! A retired slot is not returned or claimed again while a reader interval that began before
//! its retirement is open. The oracle's rule for it is `RULE` below, which `oracle/custody.rs`
//! judges on a slot take.
//!
//! Both tests run one history on an eight-slot heap storage. Publications fill it until a
//! reservation is refused, so a later publication can claim only a slot that was returned. Key
//! 1's object is invalidated, which retires its slot. Certification and service run four times
//! (`evict_tests::drain`), publications are attempted until one is refused, certification and
//! service run again, and publications are attempted again until one is refused.
//!
//! - With the interval: a registration enters an interval (`Registration::enter`) before the
//!   invalidation and exits it after the first round of attempts. The slot must stay `Retired`
//!   at its incarnation while the interval is open, the first round must claim no slot, the
//!   slot must be `Free` after the exit and the next drain, and the second round must claim it
//!   under its next incarnation.
//!
//! - Without the interval: the same steps with no reader. The first drain returns the slot and
//!   the first round claims it. This is the control: it shows that the open interval is what
//!   keeps the slot in the first test.
//!
//! Each test also judges the slot's rows with `oracle::check`. The rows are recorded from what
//! the test observes: the slot is held by storage under key 1's publication, moves into grace
//! at the retirement, and its publication's visibility ends when the test finds the slot `Free`
//! with no interval open. A slot found `Free` while the interval is open left grace with no
//! visibility end, so the test records a plain return from grace, and a publication that then
//! claims the slot is the rule's reuse. The oracle admits two keys a history, so the rows name
//! the slot's first publication and the publication that claims the slot again, and leave out
//! the slots the test does not judge.
//!
//! The history's result is decided into a value, a panic of production code included, and the
//! tests assert on it afterwards. The storage is leaked: its destructor does not run under a
//! failed test.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::attempt_tests::invalidate;
use super::evict_tests::{drain, generous, ready};
use super::lookup_tests::{body, key};
use super::oracle_custody_tests::{allocation, identity, slot};
use super::owner::Storage;
use super::publish_tests::TRIES;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use crate::oracle::{
    Custodian, KeyId, Label, Obligation, Outcome, Recorder, VisibilityCause, check,
};

/// The oracle's rule for a slot taken again too early.
const RULE: &str = "a slot was reused before its publication's visibility ended";

/// Slots of the storage.
const SLOTS: u8 = 8;

/// Metadata bytes of every object the history publishes.
const METADATA: u32 = 4;

/// The oracle's name for key 1's publication, the first to hold the judged slot.
const FIRST: (KeyId, Label) = (KeyId(0), Label(1));

/// The oracle's name for the publication that claims the judged slot again.
const SECOND: (KeyId, Label) = (KeyId(1), Label(2));

/// What one run of the history showed.
#[derive(Debug)]
struct Seen {
    /// The slots the filling publications took, in key order from key 1. The first is the judged slot.
    filled: Vec<(u32, u64)>,
    /// Whether a reader interval was open from before the invalidation.
    entered: bool,
    /// The judged slot right after the invalidation.
    retired: (SlotState, u32),
    /// The judged slot after the first drain, the interval, if any, still open.
    during: (SlotState, u32),
    /// The slots publications took after the first drain.
    beside: Vec<(u32, u64)>,
    /// The judged slot after the exit and the second drain.
    after: (SlotState, u32),
    /// The slots publications took after the second drain.
    later: Vec<(u32, u64)>,
    /// The oracle's violation over the judged slot's rows, if it found one.
    violated: Option<(Obligation, &'static str)>,
    /// Whether the oracle passed the rows and counted a custody activation.
    custody_passed: bool,
}

impl Seen {
    /// The judged slot at the incarnation key 1's publication held it under.
    fn at(&self) -> (u32, u64) {
        self.filled[0]
    }

    #[unit_fixture]
    /// The judged slot in `state` at that incarnation.
    fn slot_in(&self, state: SlotState) -> (SlotState, u32) {
        (state, self.at().1 as u32)
    }

    #[unit_fixture]
    /// The judged slot under its next incarnation, as the only claim a round made.
    fn reclaimed(&self) -> Vec<(u32, u64)> {
        vec![(self.at().0, self.at().1 + 1)]
    }
}

/// Publishes key `n`'s object when storage grants it a slot and returns the slot; `None` when the
/// reservation is refused.
fn attempt(storage: &Storage<TestPlatform>, n: u8) -> Option<(u32, u64)> {
    let object = body(n);
    let mut allocation = storage
        .reserve(Some(METADATA as usize), Some(object.len()), &mut generous())
        .ok()?;
    allocation.mark_written();
    let completed = allocation
        .complete(key(n), u64::MAX, &mut generous())
        .expect("the written reservation completes");
    let published = completed
        .publish(TRIES, &mut generous())
        .expect("the completed record publishes");
    Some(identity(published))
}

/// Publishes under the keys from `*next` on until storage refuses a slot, within twice the storage's
/// slots, and returns the slots taken.
fn fill(storage: &Storage<TestPlatform>, next: &mut u8) -> Vec<(u32, u64)> {
    let mut taken = Vec::new();
    for _ in 0..2 * SLOTS {
        let Some(claimed) = attempt(storage, *next) else {
            break;
        };
        taken.push(claimed);
        *next += 1;
    }
    taken
}

/// Records key `n`'s publication as `owner`'s, with the slot `taken` held by storage under it. The
/// heap storage has no device session, so the content's identity names session zero.
fn record_publication(rec: &mut Recorder, (id, label): (KeyId, Label), n: u8, taken: (u32, u64)) {
    let len = body(n).len() as u64;
    rec.published(id, label, METADATA, len, (0, allocation(taken)));
    rec.hold(slot(taken), Custodian::Storage, (id, label));
}

/// Records each claim of the judged slot's index in `claims`, the slots a round took under the keys
/// from `first` on, as the second publication.
fn record_claims(rec: &mut Recorder, at: (u32, u64), first: u8, claims: &[(u32, u64)]) {
    for (n, &claim) in (first..).zip(claims) {
        if claim.0 == at.0 {
            record_publication(rec, SECOND, n, claim);
        }
    }
}

fn state(storage: &Storage<TestPlatform>, at: (u32, u64)) -> (SlotState, u32) {
    storage
        .slot_state(SlotIndex(at.0 as usize))
        .expect("the slot is in the pool")
}

/// Runs the history; with `interval`, a reader interval is open from before the invalidation until
/// after the first round of publications.
fn history(interval: bool) -> Seen {
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(ready(usize::from(SLOTS))));
    let mut rec = Recorder::new(1);
    let mut next = 1;
    let filled = fill(storage, &mut next);
    let at = filled[0];
    let free = (SlotState::Free, at.1 as u32);
    record_publication(&mut rec, FIRST, 1, at);

    let mut reader = storage.register().expect("a reader registers");
    let protected = interval.then(|| reader.enter().expect("the reader enters an interval"));
    let entered = protected.is_some();

    invalidate(storage, &key(1)).expect("key 1 invalidates");
    rec.invalidate(FIRST.0, Outcome::Acknowledged);
    rec.release(slot(at), Custodian::Storage);
    rec.take(slot(at), Custodian::Grace, None);
    let retired = state(storage, at);

    drain(storage);
    let during = state(storage, at);
    // The slot's grace custody ends when the test sees the slot `Free`: with no interval open that is
    // the end of its publication's visibility, and with one open it is a return that ended nothing.
    let mut in_grace = true;
    if during == free {
        if entered {
            rec.release(slot(at), Custodian::Grace);
        } else {
            rec.end_visibility(slot(at), Custodian::Grace, FIRST, VisibilityCause::GraceEnd);
        }
        in_grace = false;
    }
    let round = next;
    let beside = fill(storage, &mut next);
    record_claims(&mut rec, at, round, &beside);

    if let Some(protected) = protected {
        protected.exit();
    }
    drain(storage);
    let after = state(storage, at);
    if in_grace && after == free {
        rec.end_visibility(slot(at), Custodian::Grace, FIRST, VisibilityCause::GraceEnd);
    }
    let round = next;
    let later = fill(storage, &mut next);
    record_claims(&mut rec, at, round, &later);

    let verdict = check(&rec.finish());
    Seen {
        filled,
        entered,
        retired,
        during,
        beside,
        after,
        later,
        violated: verdict.violated(),
        custody_passed: verdict.satisfies(&[Obligation::Custody]),
    }
}

/// The history's result, or `None` when production code panicked in it.
fn run(interval: bool) -> Option<Seen> {
    catch_unwind(AssertUnwindSafe(|| history(interval))).ok()
}

#[unit_fixture]
/// The premises both tests share: the filling publications took every slot of the storage once, so
/// the fill ended at a refusal, and the invalidation retired key 1's slot at its incarnation.
fn premises(seen: &Seen) {
    let mut slots: Vec<u32> = seen.filled.iter().map(|taken| taken.0).collect();
    slots.sort_unstable();
    slots.dedup();
    assert!(
        slots.len() == seen.filled.len() && slots.len() == usize::from(SLOTS),
        "the publications fill the storage until a reservation is refused: {seen:?}"
    );
    assert_eq!(
        seen.retired,
        seen.slot_in(SlotState::Retired),
        "the invalidation retires the slot at its incarnation: {seen:?}"
    );
}

#[test]
fn a_slot_retired_under_an_open_interval_is_returned_only_after_the_interval_exits() {
    let seen = run(true).expect("the history ran without a panic");
    premises(&seen);
    assert!(seen.entered, "the reader's interval was open: {seen:?}");
    assert_ne!(
        seen.violated,
        Some((Obligation::Custody, RULE)),
        "the oracle names a reuse of the slot under the open interval: {seen:?}"
    );
    assert_eq!(
        seen.during,
        seen.slot_in(SlotState::Retired),
        "the slot stays retired at its incarnation while the interval is open: {seen:?}"
    );
    assert_eq!(
        seen.beside,
        Vec::new(),
        "no publication claims a slot while the interval is open: {seen:?}"
    );
    assert_eq!(
        seen.after,
        seen.slot_in(SlotState::Free),
        "after the exit, certification and service return the slot: {seen:?}"
    );
    assert_eq!(
        seen.later,
        seen.reclaimed(),
        "the next publication claims the returned slot under its next incarnation: {seen:?}"
    );
    assert_eq!(
        seen.violated, None,
        "the slot's rows pass the oracle: {seen:?}"
    );
    assert!(
        seen.custody_passed,
        "the oracle judged custody and passed: {seen:?}"
    );
}

#[test]
fn a_slot_retired_with_no_interval_open_is_returned_by_the_next_drain() {
    let seen = run(false).expect("the history ran without a panic");
    premises(&seen);
    assert!(!seen.entered, "no reader interval was open: {seen:?}");
    assert_eq!(
        seen.during,
        seen.slot_in(SlotState::Free),
        "the first drain returns the slot: {seen:?}"
    );
    assert_eq!(
        seen.beside,
        seen.reclaimed(),
        "the next publication claims the returned slot under its next incarnation: {seen:?}"
    );
    assert_eq!(
        seen.violated, None,
        "the slot's rows pass the oracle: {seen:?}"
    );
    assert!(
        seen.custody_passed,
        "the oracle judged custody and passed: {seen:?}"
    );
}
