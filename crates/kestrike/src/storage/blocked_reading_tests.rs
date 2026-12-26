//! A report reads blocked when no unit is claimable, that is when the free units sit at
//! or below the clean reserve `R` plus the escrow, not only when no unit is free.
//!
//! - `a_pinned_reader_blocks_maintenance_with_the_reserve_still_free`: the grace reading of
//!   `Storage::maintain`. A volume of 16 units with the headroom watermark at 3 units is filled with
//!   one-unit objects until only the one-unit reserve is free. A registered reader enters and holds grace.
//!   Sixty funded calls evict until the in-flight units cover the shortfall and certification stalls. Each
//!   of the next twenty calls that read the domain is recorded: one of them must report
//!   `blocked_by_readers_or_io` with `claimable_units == 0`, units in flight and `free_units` equal to the
//!   reserve, which is above zero. The reader then leaves; after twenty more calls, ten further calls
//!   report no block and the domain has a claimable unit.
//! - `a_domain_of_parked_retirements_reads_blocked_with_the_reserve_free`: the empty-domain reading of
//!   `Storage::evict_step`. Every resident of a full volume is leased by a reader and then invalidated
//!   while the pool gate is held, so each is a parked retirement. The first eviction call detaches every
//!   member and selects none; the second finds no member and reports blocked while the ledger still holds
//!   the reserve free. Once the leases end and the extents return, a call reports no block.
//!
//! Each test computes its readings into a value in a function that returns after its fixtures ended, and
//! asserts on the value alone.

use super::Maintained;
use super::attempt_tests::invalidate;
use super::config::StorageConfig;
use super::evict_tests::{drain, generous, ready};
use super::lookup_tests::{key, lookup, publish};
use super::maintain::{DomainReport, MaintainReport};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, RETRIES, index_config, storage_config};
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use crate::index::IndexConfig;
use crate::storage::IO_UNIT;

const SLOTS: usize = 40;
const UNITS: usize = 16;

/// The headroom watermark of the first test's volume, in units.
const LOW_UNITS: u64 = 3;

/// An indexed storage of `UNITS` units and `SLOTS` slots whose maintenance keeps `LOW_UNITS` units and one
/// slot free, with the clock at 1.
fn watermarked() -> Storage<TestPlatform> {
    let limits = [SLOTS];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.maintenance = Some(VolumeWatermarks {
        low_units: LOW_UNITS,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    volume.block_roots = 0;
    let config = StorageConfig {
        lease_limit: 64,
        volume,
        ..storage_config(SLOTS)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// The free bytes of the volume's ledger.
fn free_bytes(storage: &Storage<TestPlatform>) -> Option<usize> {
    Some(storage.pool_report()?.ledger?.raw.free)
}

/// Publishes one-unit objects under keys 1, 2, ... until only the one-unit reserve is free; returns the
/// keys, or `None` when the ledger could not be read or the volume never filled.
fn fill(storage: &Storage<TestPlatform>) -> Option<Vec<crate::index::Key>> {
    let mut keys = Vec::new();
    while free_bytes(storage)? != IO_UNIT {
        let n = u8::try_from(keys.len() + 1).ok()?;
        publish(storage, key(n), u64::MAX, &[n; 100]);
        keys.push(key(n));
    }
    Some(keys)
}

/// One funded maintenance call's report, or `None` when the call did not return an open report.
fn maintain(storage: &Storage<TestPlatform>) -> Option<MaintainReport> {
    match storage.maintain(&mut generous()) {
        Ok(Maintained::Open(report)) => Some(report),
        _ => None,
    }
}

/// What the grace scenario read.
#[derive(Debug)]
struct Grace {
    /// The volume filled and every maintenance call returned an open report.
    ran: bool,
    /// The domain and the blocked flag of each call that read the domain while the reader held grace,
    /// after the calls that evicted.
    held: Vec<(DomainReport, bool)>,
    /// The blocked flag of each of the last ten calls after the reader left.
    left: Vec<bool>,
    /// The domain after those calls.
    after: Option<DomainReport>,
}

fn grace() -> Grace {
    let storage = watermarked();
    let mut ran = fill(&storage).is_some();
    let mut held = Vec::new();
    let mut left = Vec::new();
    {
        let mut pinned = storage.register().unwrap();
        let protected = pinned.enter().unwrap();
        for _ in 0..60 {
            ran &= maintain(&storage).is_some();
        }
        for _ in 0..20 {
            match maintain(&storage) {
                Some(report) => {
                    if let Some(domain) = report.domain {
                        held.push((domain, report.blocked_by_readers_or_io));
                    }
                }
                None => ran = false,
            }
        }
        drop(protected);
    }
    for _ in 0..20 {
        ran &= maintain(&storage).is_some();
    }
    for _ in 0..10 {
        match maintain(&storage) {
            Some(report) => left.push(report.blocked_by_readers_or_io),
            None => ran = false,
        }
    }
    let after = storage.domain_report();
    Grace {
        ran,
        held,
        left,
        after,
    }
}

#[test]
fn a_pinned_reader_blocks_maintenance_with_the_reserve_still_free() {
    let grace = grace();
    assert!(grace.ran, "premise: every call returned an open report");
    let stalled: Vec<_> = grace
        .held
        .iter()
        .filter(|(domain, _)| {
            domain.claimable_units == 0
                && domain.in_flight_units > 0
                && domain.reserve_units > 0
                && domain.free_units == domain.reserve_units
        })
        .collect();
    assert!(
        !stalled.is_empty(),
        "premise: a call read no claimable unit, units in flight and the reserve still free: {:?}",
        grace.held
    );
    assert!(
        stalled.iter().any(|(_, blocked)| *blocked),
        "no call reported blocked while the reader held grace: {stalled:?}"
    );
    assert_eq!(
        grace.left, [false; 10],
        "the blocked reading clears once the reader left"
    );
    assert!(
        grace.after.is_some_and(|domain| domain.claimable_units > 0),
        "the in-flight units returned: {:?}",
        grace.after
    );
}

/// What the parked-retirement scenario read.
#[derive(Debug, PartialEq, Eq)]
struct Parked {
    /// The volume filled, every lookup hit, every invalidation was accepted and every eviction call
    /// returned a report.
    ran: bool,
    /// Residents the volume held.
    members: usize,
    /// The first call: members detached on sighting, whether it committed nothing, and its blocked flag.
    first: (usize, bool, bool),
    /// The second call: its visits, whether it committed nothing, and its blocked flag.
    second: (usize, bool, bool),
    /// The ledger's free bytes at the second call.
    free_at_second: Option<usize>,
    /// The blocked flag of a call after the leases ended and the extents returned.
    returned: bool,
}

fn parked() -> Option<Parked> {
    let storage = ready(16);
    let keys = fill(&storage)?;
    let live = storage.live_pool()?;
    let mut reader = storage.register().ok()?;
    let held: Vec<_> = keys
        .iter()
        .filter_map(|k| lookup(&mut reader, k, RETRIES).ok())
        .collect();
    let mut ran = held.len() == keys.len();
    {
        let _gate = live.lock()?;
        for k in &keys {
            ran &= invalidate(&storage, k).is_ok();
        }
    }
    let first = storage.evict_step(&mut generous(), |_, _| true).ok()?;
    let second = storage.evict_step(&mut generous(), |_, _| true).ok()?;
    let free_at_second = free_bytes(&storage);
    drop(held);
    drain(&storage);
    let returned = storage.evict_step(&mut generous(), |_, _| true).ok()?;
    Some(Parked {
        ran,
        members: keys.len(),
        first: (
            first.detached_seen,
            first.commit.is_none(),
            first.blocked_by_readers_or_io,
        ),
        second: (
            second.visited,
            second.commit.is_none(),
            second.blocked_by_readers_or_io,
        ),
        free_at_second,
        returned: returned.blocked_by_readers_or_io,
    })
}

#[test]
fn a_domain_of_parked_retirements_reads_blocked_with_the_reserve_free() {
    let parked = parked().expect("premise: the fixture formed and every eviction call returned");
    let members = parked.members;
    assert!(
        parked.ran && members > 0 && parked.first.0 == members,
        "premise: every resident was a parked retirement, detached on sighting: {parked:?}"
    );
    assert_eq!(
        parked,
        Parked {
            ran: true,
            members,
            first: (members, true, true),
            second: (0, true, true),
            free_at_second: Some(IO_UNIT),
            returned: false,
        },
        "an empty domain with detached extents and only the reserve free reads blocked"
    );
}
