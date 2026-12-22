//! A producer that sees an invalidation's revocation before it fails records no failure, so
//! its followers report the key missing; a failure recorded before the revocation keeps its cause.
//!
//! Every test runs on one thread over one shard: a producer reserves an upload-granted fill of a key, a
//! follower joins it, and the producer ends through `WritableFill::fail(cause)`. The tests differ only
//! in whether an invalidation of the key runs, and whether it runs before or after the `fail`.
//!
//! Each test decides what it saw into plain values while the storage is alive, lets the follower and
//! the storage go, and asserts last, so a failed check ends in the test's own result line.

use super::attempt_tests::{invalidate, service};
use super::publication_tests::{credits, ready_with, reserved};
use super::publish_tests::{TRIES, budget, key};
use super::{FillEnd, FillFailure, Observed};

/// The causes a producer hands to `fail`.
const CAUSES: [FillFailure; 5] = [
    FillFailure::DeviceError,
    FillFailure::TimedOut,
    FillFailure::Closed,
    FillFailure::OwnerUnavailable,
    FillFailure::StoragePressure,
];

/// When the key's invalidation runs, relative to the producer's `fail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Invalidated {
    /// Before the `fail`, while the producer is live.
    Before,
    /// Never.
    Never,
    /// After the `fail`, once the producer departed.
    After,
}

/// What one run saw.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// Whether the producer reserved its fill and the follower joined it.
    joined: bool,
    /// Whether the invalidation revoked a fill record; `None` when it did not run or was refused.
    revoked: Option<bool>,
    /// The follower's observation right before the `fail`; `None` for a refused observation.
    before: Option<Observed>,
    /// The follower's observation after the `fail`, and after the invalidation where that ran last.
    after: Option<Observed>,
    /// Fill records the service released once the follower detached, and the credits then outstanding.
    released: (usize, usize),
}

#[unit_fixture]
/// One run: the producer of a fill with one follower ends through `fail(cause)`, with the key's
/// invalidation placed as `invalidated` says.
fn follower_of_failed_producer(cause: FillFailure, invalidated: Invalidated) -> Seen {
    // One shard of four fill records, lease limit 16 and eight rights per object.
    let storage = ready_with(4, 16, 8);
    let k = key(1);
    let mut seen = Seen {
        joined: false,
        revoked: None,
        before: None,
        after: None,
        released: (0, 0),
    };
    let revocation = |seen: &mut Seen| {
        seen.revoked = invalidate(&storage, &k)
            .ok()
            .map(|invalidation| invalidation.revoked.is_some());
    };
    let fill = reserved(&storage, &k, &[1; 20]).ok();
    let follower = storage.join_fill(&k, u64::MAX, TRIES, &mut budget()).ok();
    if let (Some(fill), Some(follower)) = (fill, follower) {
        seen.joined = true;
        if invalidated == Invalidated::Before {
            revocation(&mut seen);
        }
        seen.before = follower.observe(TRIES, &mut budget()).ok();
        fill.fail(cause);
        if invalidated == Invalidated::After {
            revocation(&mut seen);
        }
        seen.after = follower.observe(TRIES, &mut budget()).ok();
        drop(follower);
        seen.released = (service(&storage).released, credits(&storage));
    }
    drop(storage);
    seen
}

/// The invalidation revokes the fill's record while the producer is live, and the
/// follower stays pending. The producer then fails with a cause: it saw the revocation, so it records no
/// failure, and the follower reports the key missing, never the cause.
#[test]
fn a_producer_revoked_before_it_fails_records_no_failure_and_its_follower_reports_missing() {
    for cause in CAUSES {
        let seen = follower_of_failed_producer(cause, Invalidated::Before);
        assert!(
            seen.joined,
            "premise: a follower joined the reserved fill: {seen:?}"
        );
        assert_eq!(
            seen.revoked,
            Some(true),
            "premise: the invalidation revoked the live fill's record: {seen:?}"
        );
        assert_eq!(
            seen.before,
            Some(Observed::Pending),
            "premise: a revoked producer that has not departed leaves its follower pending: {seen:?}"
        );
        assert_eq!(
            seen.after,
            Some(Observed::Ended(FillEnd::Missing)),
            "a producer revoked before `fail({cause:?})` records no failure, so its follower reports the key missing: {seen:?}"
        );
        assert_eq!(
            seen.released,
            (1, 0),
            "the detached follower's record is released and every credit returned: {seen:?}"
        );
    }
}

/// The control: the same steps without the invalidation. The same `fail(cause)` records the cause, and the
/// follower reports it.
#[test]
fn a_producer_that_fails_unrevoked_gives_its_follower_the_cause() {
    for cause in CAUSES {
        let seen = follower_of_failed_producer(cause, Invalidated::Never);
        assert_eq!(
            seen,
            Seen {
                joined: true,
                revoked: None,
                before: Some(Observed::Pending),
                after: Some(Observed::Ended(FillEnd::Failed(cause))),
                released: (1, 0),
            },
            "`fail({cause:?})` with no revocation reaches the follower as that failure"
        );
    }
}

/// A failure recorded before the revocation keeps its cause. The producer fails and departs first; its
/// record stays the key's association while the follower holds it, so the later invalidation revokes that
/// departed record, and the follower still reports the cause the producer recorded.
#[test]
fn a_failure_recorded_before_the_invalidation_keeps_its_cause() {
    for cause in CAUSES {
        let seen = follower_of_failed_producer(cause, Invalidated::After);
        assert_eq!(
            seen,
            Seen {
                joined: true,
                revoked: Some(true),
                before: Some(Observed::Pending),
                after: Some(Observed::Ended(FillEnd::Failed(cause))),
                released: (1, 0),
            },
            "a revocation after `fail({cause:?})` leaves the recorded failure as the follower's report"
        );
    }
}
