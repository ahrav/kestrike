//! The terminal a refused publication leaves its followers: none, so they report the key missing, for an
//! expiry or a supersession, and otherwise the failure the refusal names. A refusal for budget names
//! `Contended`.
//!
//! One key has a published incumbent. A fill of the same key is uploaded, a follower joins it with
//! `Storage::join_fill`, and `WritableFill::publish` of that fill is refused. The first test refuses
//! `BudgetExhausted` under an allowance of zero and under every larger allowance that still ends inside the
//! publication, then refuses `Expired`. After each refusal it reads the follower's end twice, through
//! `observe` and through `acquire`, and reads the incumbent through the index and through the volume. A
//! budget refusal must leave `Failed(Contended)`, an expiry must leave `Missing`, and neither may publish
//! anything or disturb the incumbent. The second test runs the same steps with an ample allowance and an
//! open deadline: the follower ends `Published` with the allocation the publisher's lease names.
//!
//! Each test observes into plain values, lets the followers, the leases and the device go, and asserts once.

use super::budget::WorkBudget;
use super::join_tests::FOLLOWERS;
use super::lookup_tests::{lookup, ticks};
use super::owner::Storage;
use super::publication_tests::{DEADLINE, SECOND, drain, filled, payload, publish, ready_with};
use super::publish_tests::{RETRIES, TRIES, budget, candidates, key};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with, read_back};
use super::{
    AllocationId, ExtentLease, FillEnd, FillFailure, FillPublishError, JoinedReadError,
    ObserveError, Observed, ReadStatus,
};
use crate::index::Key;

const INCUMBENT: [u8; 20] = [0xA; 20];
const CANDIDATE: [u8; 20] = [3; 20];
/// The largest allowance the sweep tries; the fixtures' own publications run under 1024 steps.
const AMPLE: usize = 1024;

/// What the test saw of one publication with a follower joined.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Followed {
    /// The follower joined the fill the test then published: the two serials are equal.
    joined_the_fill: bool,
    /// The follower's observation before the publication.
    before: Result<Observed, ObserveError>,
    /// The publication's refusal; `None` is a publication.
    refusal: Option<FillPublishError>,
    /// The follower's observation after the publication ended.
    end: Result<Observed, ObserveError>,
    /// Why the follower's acquisition leased nothing; `None` is a lease.
    acquisition: Option<JoinedReadError>,
    /// The allocations stored under the key after the publication ended.
    stored: Vec<AllocationId>,
    /// The allocation a lookup of the key leases, when it leases one.
    hit: Option<AllocationId>,
    /// A read of the incumbent's lease through the volume completed with the incumbent's payload.
    incumbent_reads_whole: bool,
}

#[unit_fixture]
/// What a refused publication must leave when its followers' terminal is `end` and `acquisition`.
fn refused_with(
    refusal: FillPublishError,
    end: FillEnd,
    acquisition: JoinedReadError,
    incumbent: AllocationId,
) -> Followed {
    Followed {
        joined_the_fill: true,
        before: Ok(Observed::Pending),
        refusal: Some(refusal),
        end: Ok(Observed::Ended(end)),
        acquisition: Some(acquisition),
        stored: vec![incumbent],
        hit: Some(incumbent),
        incumbent_reads_whole: true,
    }
}

#[unit_fixture]
/// Uploads a fill of `key`, joins a follower, publishes the fill with deadline `expires_at_ticks` under
/// `allowance`, and observes the follower and the incumbent. Returns the observation, the steps the
/// publication spent, and the publisher's lease when the fill published.
fn follow<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    key: &Key,
    incumbent: &ExtentLease<'s, TestPlatform>,
    expires_at_ticks: u64,
    allowance: usize,
) -> (Followed, usize, Option<ExtentLease<'s, TestPlatform>>) {
    let fill = filled(storage, dev, key, &CANDIDATE);
    let serial = fill.serial();
    let (joined_the_fill, before, follower) =
        match storage.join_fill(key, FOLLOWERS, TRIES, &mut budget()) {
            Ok(follower) => (
                follower.serial() == serial,
                follower.observe(TRIES, &mut budget()),
                Some(follower),
            ),
            Err(_) => (false, Err(ObserveError::Contended), None),
        };

    let mut allowed = WorkBudget::new(allowance);
    let published = fill.publish(&mut dev.volume, expires_at_ticks, TRIES, &mut allowed);
    let spent = allowance - allowed.remaining();
    let (refusal, lease) = match published {
        Ok(lease) => (None, Some(lease)),
        Err(refusal) => (Some(refusal), None),
    };

    // The incumbent's deadline is open, so the clock the questions below read is the first tick.
    ticks(storage, &[Some(1)]);
    let (end, acquisition) = match follower {
        Some(follower) => {
            let end = follower.observe(TRIES, &mut budget());
            let acquisition = match follower.acquire(TRIES, &mut budget()) {
                Ok(lease) => {
                    drop(lease);
                    None
                }
                Err((follower, refusal)) => {
                    drop(follower);
                    Some(refusal)
                }
            };
            (end, acquisition)
        }
        None => (Err(ObserveError::Contended), None),
    };

    let stored = candidates(storage, key);
    let hit = {
        let mut reader = storage.register().unwrap();
        lookup(&mut reader, key, RETRIES).ok().map(|hit| hit.id())
    };
    let read = read_back(&mut dev.volume, &dev.control, incumbent);
    let incumbent_reads_whole =
        read.status == ReadStatus::Complete && read.bytes == payload(key, &INCUMBENT);

    (
        Followed {
            joined_the_fill,
            before,
            refusal,
            end,
            acquisition,
            stored,
            hit,
            incumbent_reads_whole,
        },
        spent,
        lease,
    )
}

#[test]
fn a_budget_refusal_leaves_followers_contended_and_an_expiry_leaves_them_missing() {
    let storage = ready_with(4, 16, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let incumbent = publish(&storage, &mut dev, &k, &INCUMBENT).unwrap();
    let incumbent_id = incumbent.id();
    drain(&storage);

    // An allowance of zero, then every larger one, until the first that pays for the whole publication.
    let mut exhausted = Vec::new();
    let mut funded = None;
    let mut expired = None;
    for allowance in 0..=AMPLE {
        let (seen, spent, lease) = follow(&storage, &mut dev, &k, &incumbent, DEADLINE, allowance);
        let ended = seen.refusal != Some(FillPublishError::BudgetExhausted);
        if ended {
            funded = Some((seen.refusal, lease.as_ref().map(ExtentLease::id), seen.end));
        } else {
            exhausted.push((allowance, spent, seen));
        }
        drop(lease);
        drain(&storage);
        if ended {
            break;
        }
        if allowance == 0 {
            // The expiry runs here, while the incumbent is still the key's object: the sweep's last
            // allowance replaces it. The sample inside the publication's bracket is at the deadline.
            ticks(&storage, &[Some(10 * SECOND)]);
            let (seen, _, lease) = follow(&storage, &mut dev, &k, &incumbent, 10 * SECOND, AMPLE);
            expired = Some(seen);
            drop(lease);
            drain(&storage);
        }
    }
    drop(incumbent);
    drain(&storage);
    drop(dev);
    drop(buffers);
    drop(storage);

    // Premises: the sweep refused under zero, refused again after a publication had spent steps, and
    // ended in a publication, so it covered every allowance that ends inside the publication.
    let zero = exhausted
        .first()
        .map(|(allowance, spent, _)| (*allowance, *spent));
    let later_steps = exhausted.iter().filter(|(_, spent, _)| *spent > 0).count();
    let sweep_ended_published = matches!(
        funded,
        Some((None, Some(id), Ok(Observed::Ended(FillEnd::Published(version))))) if version.id() == id
    );
    assert_eq!(
        (zero, later_steps > 0, sweep_ended_published),
        (Some((0, 0)), true, true),
        "premise: zero refuses at the first charge, a larger allowance refuses at a later step, and the \
         first allowance that does not refuse publishes; the sweep ended {funded:?}",
    );

    let contended = refused_with(
        FillPublishError::BudgetExhausted,
        FillEnd::Failed(FillFailure::Contended),
        JoinedReadError::Failed(FillFailure::Contended),
        incumbent_id,
    );
    let wrong: Vec<_> = exhausted
        .iter()
        .filter(|(_, _, seen)| *seen != contended)
        .collect();
    assert_eq!(
        wrong,
        Vec::<&(usize, usize, Followed)>::new(),
        "a publication refused for budget leaves its followers Failed(Contended), publishes \
         nothing and leaves the incumbent readable; listed as (allowance, steps spent, what was seen), \
         each expected to be {contended:?}",
    );
    assert_eq!(
        expired,
        Some(refused_with(
            FillPublishError::Expired,
            FillEnd::Missing,
            JoinedReadError::Missing,
            incumbent_id,
        )),
        "an expired publication leaves its followers no failure, so they report the key missing",
    );
}

#[test]
fn a_publication_with_an_ample_allowance_ends_its_follower_published() {
    let storage = ready_with(4, 16, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let incumbent = publish(&storage, &mut dev, &k, &INCUMBENT).unwrap();
    drain(&storage);

    let (seen, _, lease) = follow(&storage, &mut dev, &k, &incumbent, DEADLINE, AMPLE);
    let published = lease.as_ref().map(ExtentLease::id);
    let replacement_reads_whole = lease.as_ref().map(|lease| {
        let read = read_back(&mut dev.volume, &dev.control, lease);
        read.status == ReadStatus::Complete && read.bytes == payload(&k, &CANDIDATE)
    });
    let followed_version = match seen.end {
        Ok(Observed::Ended(FillEnd::Published(version))) => Some(version.id()),
        _ => None,
    };
    drop(lease);
    drop(incumbent);
    drain(&storage);
    drop(dev);
    drop(buffers);
    drop(storage);

    assert_eq!(
        (
            seen.joined_the_fill,
            seen.before,
            seen.refusal,
            seen.acquisition,
            published.is_some(),
            followed_version == published,
            seen.stored == published.into_iter().collect::<Vec<_>>(),
            seen.hit == published,
            seen.incumbent_reads_whole,
            replacement_reads_whole,
        ),
        (
            true,
            Ok(Observed::Pending),
            None,
            None,
            true,
            true,
            true,
            true,
            true,
            Some(true),
        ),
        "a publication that nothing refuses ends its follower Published with the publisher's allocation, \
         which replaces the incumbent under the key while the incumbent's lease still reads; saw {seen:?}",
    );
}
