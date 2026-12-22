//! Volume attach requires `read_commands + metadata_commands + report_commands < depth`, where
//! `report_commands` is the driver's reservation-command share (`Disk::reservation_limits`,
//! `ReservationLimits::commands`) or zero for a data-only driver, and the write share is the
//! depth less all three.
//!
//! Each episode attaches a volume at depth 8 over a scripted `SpdkDisk`, on a hardware storage
//! fixture whose `metadata_commands` is 1. A reserving disk reports reservation limits with a
//! command share of 2. With `read_commands` 5 the three shares together reach the depth and the
//! attach is refused, which
//! `reservation_tests::attach_refuses_when_read_metadata_and_report_shares_reach_depth` asserts
//! on these inputs. With `read_commands` 4 the sum stays below the depth and the attach leaves
//! fills one slot. With `read_commands` 5 over a data-only driver the Report share is zero, so
//! the read and metadata shares refused over the reserving driver attach and leave fills two
//! slots.
//!
//! An episode reads the driver's Report share and the storage's metadata share before the
//! attach; what `Volume::attach` returned, as the write share of the attached volume or the
//! refusal; whether the engine budget changed; the free buffers of the reservation pool before
//! the attach, after it, and after the volume or the refused driver is dropped; and whether the
//! scripted driver saw a submit. It drops the volume, the arena and the storage before it
//! returns, and each test asserts last.

use super::super::acceptance::{AtomicReading, CacheReading, DeviceAcceptance, OwnershipReading};
use super::super::profile::UnitSource;
use super::disk::SpdkDisk;
use super::disk_tests::{Call, Scripted, calls, limits};
use super::reservation_tests::bounds;
use crate::bind::DeviceKind;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::AttachError;
use crate::storage::volume_fixture::{TICK, facts_for};
use crate::storage::{
    BufferArena, BufferConfig, Disk, EngineBudget, HugepageSize, NodeMask, PoolKind, PoolSpec,
    ReservationLimits, ServingAuthority, Volume,
};

/// The command table's depth.
const DEPTH: u16 = 8;
/// The reservation-command share the reserving driver reports.
const REPORT_SHARE: u32 = 2;
/// The metadata-command share of the hardware storage fixture.
const METADATA_SHARE: u32 = 1;
/// The buffers of each pool of the arena.
const BUFFERS: u32 = 8;

/// An arena of four pools, each of `BUFFERS` buffers long enough for a metadata block.
fn arena() -> BufferArena<TestPlatform> {
    let pools = [
        PoolKind::ReadResponse,
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
        PoolKind::Reservation,
    ]
    .map(|kind| PoolSpec {
        kind,
        count: BUFFERS,
        buffer_len: 16384,
    });
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).expect("premise: node 0 forms a mask"),
        pools: &pools,
    }
    .validate()
    .expect("premise: the buffer configuration validates");
    BufferArena::initialize(
        &config,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .expect("premise: the arena initializes")
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// The driver's reservation-command share, `None` for a data-only driver.
    report_share: Option<u32>,
    /// The storage's metadata-command share.
    metadata_share: u32,
    /// The attached volume's write share, or the refusal.
    result: Result<u32, AttachError>,
    /// Whether the engine budget after the attach equals the budget before it.
    budget_unchanged: bool,
    /// The free buffers of the reservation pool before the attach, after it, and after the volume or the
    /// refused driver is dropped.
    reservation_free: (u32, u32, u32),
    /// Whether the scripted driver saw a submit.
    submitted: bool,
}

#[unit_fixture]
/// Attaches a volume at `DEPTH` on a storage with `read_commands` read slots, over a scripted disk that
/// reports reservation limits when `reserving`. The scripted driver's attachments are process-wide, so
/// each test names an address of its own.
fn episode(address: &str, read_commands: u32, reserving: bool) -> Seen {
    let arena = arena();
    let mut storage = crate::storage::owner_fixture::hardware_storage_on(512 << 10, 3 * 16384, 64);
    storage.read_commands = read_commands;
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(u32::from(DEPTH)));
    if reserving {
        disk.set_reservation_limits(bounds());
    }
    let seeded = disk.acceptance().clone();
    let replacement = facts_for(1 << 30, 128 << 10);
    disk.set_facts(replacement.clone());
    assert_eq!(
        disk.attach_facts(),
        Some(&replacement),
        "the disk stores the replacement it was handed"
    );
    let facts = disk.attach_facts().cloned().unwrap();
    let identity = disk.acceptance().identity();
    assert_ne!(
        facts.identity.serial, "vol0",
        "the facts replace the seeded serial"
    );
    assert_eq!(
        (
            identity.serial.as_str(),
            identity.nsid,
            identity.sector_size,
            identity.capacity,
            identity.address.as_str(),
        ),
        (
            facts.identity.serial.as_str(),
            facts.identity.nsid,
            facts.identity.sector_size,
            facts.identity.capacity,
            address,
        )
    );
    assert_eq!(
        *disk.acceptance(),
        DeviceAcceptance::form(
            DeviceKind::Ebs,
            address.to_owned(),
            String::new(),
            (0, 0),
            &replacement,
            true,
        ),
        "the record is the one formed from the replacement under the seeded share"
    );
    assert_eq!(seeded.identity().serial, "vol0");
    assert_eq!(
        *disk.acceptance().ownership().reading(),
        crate::storage::Observation::Read(OwnershipReading {
            extended_host_id: false,
            reservations: false,
            share_fits: true,
            shared_namespace: false,
        }),
        "the replaced pages clear CTRATT bit 0 and ONCS bit 5, and the seeded share fits"
    );
    assert_eq!(
        *disk.acceptance().atomic().reading(),
        crate::storage::Observation::Read(AtomicReading {
            sector_size: 512,
            awupf: 7,
            nawupf: 0,
            namespace_atomics: false,
            unit: Some((8, UnitSource::Standard)),
        }),
        "the replaced pages report a controller-wide unit of eight 512-byte blocks"
    );
    assert_eq!(
        *disk.acceptance().durable().reading(),
        crate::storage::Observation::Read(CacheReading {
            volatile_write_cache: false,
        }),
        "the replaced pages report no volatile write cache"
    );
    let report_share = disk.reservation_limits().map(ReservationLimits::commands);
    let metadata_share = storage.metadata_commands;
    let free = || arena.report(PoolKind::Reservation).free;
    let free_before = free();
    let mut budget = EngineBudget::new(usize::MAX);
    let before = budget;
    let attached = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture_limits(bounds()),
        DEPTH,
        TICK,
        &mut budget,
    );
    let result = match &attached {
        Ok(volume) => Ok(volume.write_share()),
        Err((error, _)) => Err(*error),
    };
    let budget_unchanged = budget == before;
    let free_attached = free();
    let submitted = calls().contains(&Call::Submit);
    drop(attached);
    let free_end = free();
    Seen {
        report_share,
        metadata_share,
        result,
        budget_unchanged,
        reservation_free: (free_before, free_attached, free_end),
        submitted,
    }
}

#[unit_fixture]
/// The premises of an episode: the driver reports the share the episode names, the storage reserves one
/// metadata slot, and the reservation pool starts whole.
fn premises(seen: &Seen, reserving: bool) {
    assert_eq!(
        seen.report_share,
        reserving.then_some(REPORT_SHARE),
        "premise: the driver's Report share"
    );
    assert_eq!(
        seen.metadata_share, METADATA_SHARE,
        "premise: the storage reserves one metadata slot"
    );
    assert_eq!(
        seen.reservation_free.0, BUFFERS,
        "premise: every reserve buffer is free before the attach"
    );
}

/// One read slot lower: the three shares stay below the depth, and the write share is the
/// depth less all three.
#[test]
fn attach_below_the_depth_leaves_fills_the_depth_less_the_three_shares() {
    let seen = episode("scripted:report-share-below-depth", 4, true);
    premises(&seen, true);
    assert_eq!(
        seen.result,
        Ok(u32::from(DEPTH) - 4 - METADATA_SHARE - REPORT_SHARE),
        "the write share is 8 - 4 - 1 - 2"
    );
    assert_eq!(seen.result, Ok(1));
    assert!(!seen.budget_unchanged, "the attach charges the budget");
    assert_eq!(
        seen.reservation_free,
        (BUFFERS, BUFFERS - REPORT_SHARE, BUFFERS),
        "the attached table holds the Report share's buffers until the volume is dropped"
    );
    assert!(!seen.submitted);
}

/// Over a data-only driver: the Report share is zero, so the read and metadata shares the
/// reserving driver refused attach here, and the write share subtracts those two alone.
#[test]
fn a_data_only_driver_has_no_report_share_to_count() {
    let seen = episode("scripted:report-share-data-only", 5, false);
    premises(&seen, false);
    assert_eq!(
        seen.result,
        Ok(u32::from(DEPTH) - 5 - METADATA_SHARE),
        "the write share is 8 - 5 - 1"
    );
    assert_eq!(
        seen.reservation_free,
        (BUFFERS, BUFFERS, BUFFERS),
        "a data-only table holds no reserve buffer"
    );
    assert!(!seen.submitted);
}
