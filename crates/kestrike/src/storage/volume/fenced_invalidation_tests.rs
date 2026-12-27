//! A tenure that fenced every coverage page holds every INVALIDATE an earlier tenure acknowledged, so no
//! restart revives a covered version.
//!
//! Tenure A publishes and captures twelve objects and is lost with its host. Its acknowledged INVALIDATE of
//! one captured key exists only as the entry of its coverage page (`warm_sim::acknowledged_invalidation`):
//! no REMOVE record is in a suffix the successor replays. The standby C takes the volume over through the
//! store, which fences every coverage page, and attaches warm over A's media. The scenario reads what the
//! successor's fencing holds, what the warm attach omitted, and what a lookup of each captured key answers
//! at `Live`. Its sibling runs the same takeover with no INVALIDATE, and the key serves.
//!
//! Each run decides its observations into a value and lets the volume and storage go before a test asserts.
//! Not shown here: the rows of the oracle (`crate::oracle`) for the same history.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::read_back;
use crate::storage::warm_sim::{
    acknowledged_invalidation, attach_successor, object_key, shard_store, storage, tenure_a_with,
    tick,
};
use crate::storage::{CacheVersion, MetadataOutcome, ReadStatus, Readiness, ServingAuthority};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

/// The objects tenure A publishes and captures.
const COUNT: u8 = 12;
/// The object whose key the scenario's INVALIDATE names.
const NAMED: u8 = 7;

/// Object `n`'s bytes: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

/// What one takeover showed.
#[derive(Debug, PartialEq, Eq)]
struct Recovered {
    /// The successor's fencing reports every page fenced.
    fenced: bool,
    /// Its coverage covers version 0 of the named key.
    covers: bool,
    /// It admits a FILL of version 0 of the named key.
    admits: bool,
    /// It admits a FILL of version 0 of another captured key.
    admits_other: bool,
    /// How the warm load ended.
    outcome: MetadataOutcome,
    /// Entries the warm attach omitted.
    omitted: u64,
    /// Whether the volume reached `Live`.
    live: bool,
    /// The objects whose key a lookup at `Live` found, each with whether its bytes read back exactly.
    served: Vec<(u8, bool)>,
    /// The objects whose lookup at `Live` answered `Missing`.
    missing: Vec<u8>,
    /// Lookups that ended another way.
    other: usize,
}

/// Tenure A's capture, its acknowledged INVALIDATE of `invalidated` when one is named, host loss, C's
/// takeover and warm attach, and a lookup of every captured key at `Live`.
fn recovered(invalidated: Option<u8>) -> Recovered {
    let a = tenure_a_with(COUNT, content);
    let records = shard_store(a.named, false);
    if let Some(n) = invalidated {
        acknowledged_invalidation(&records, object_key(n));
    }
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let named = object_key(NAMED);
    let other = object_key(NAMED + 1);
    let version = CacheVersion(0);
    let fenced = fencing.coverage().is_some();
    let covers = fencing
        .coverage()
        .is_some_and(|coverage| coverage.covers(&named, version));
    let admits = fencing.admits(&named, version);
    let admits_other = fencing.admits(&other, version);

    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let omitted = volume.recovery_report().warm.omitted;
    let live = outcome == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let (mut served, mut missing, mut unread) = (Vec::new(), Vec::new(), 0);
    if live {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=COUNT {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    let exact =
                        delivered.status == ReadStatus::Complete && delivered.bytes == content(n);
                    served.push((n, exact));
                }
                Err(LookupError::Missing) => missing.push(n),
                Err(_) => unread += 1,
            }
        }
    }
    PARK.with(|park| park.set(false));
    Recovered {
        fenced,
        covers,
        admits,
        admits_other,
        outcome,
        omitted,
        live,
        served,
        missing,
        other: unread,
    }
}

/// Every object but `left_out`, each read back exactly.
fn all_but(left_out: Option<u8>) -> Vec<(u8, bool)> {
    (1..=COUNT)
        .filter(|n| Some(*n) != left_out)
        .map(|n| (n, true))
        .collect()
}

/// The successor that fenced every page holds its predecessor's acknowledged INVALIDATE: its coverage
/// covers the key, it admits no FILL of the covered version, the warm attach omits the entry, and at
/// `Live` the key is missing while every other captured key serves its exact bytes.
#[test]
fn a_successor_that_fenced_every_page_revives_no_version_its_predecessor_invalidated() {
    let seen = recovered(Some(NAMED));
    assert_eq!(
        seen,
        Recovered {
            fenced: true,
            covers: true,
            admits: false,
            admits_other: true,
            outcome: MetadataOutcome::Open,
            omitted: 1,
            live: true,
            served: all_but(Some(NAMED)),
            missing: vec![NAMED],
            other: 0,
        },
        "a recovery-safe exclusion was revived after restart"
    );
}

/// The sibling: with no INVALIDATE the same takeover covers nothing, omits nothing and serves every
/// captured key, the named one included.
#[test]
fn a_successor_serves_the_key_when_its_predecessor_acknowledged_no_invalidate() {
    let seen = recovered(None);
    assert_eq!(
        seen,
        Recovered {
            fenced: true,
            covers: false,
            admits: true,
            admits_other: true,
            outcome: MetadataOutcome::Open,
            omitted: 0,
            live: true,
            served: all_but(None),
            missing: Vec::new(),
            other: 0,
        }
    );
}
