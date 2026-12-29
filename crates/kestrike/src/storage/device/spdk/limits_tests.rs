//! Namespace and qpair facts against the driver's effective limits.

use super::limits::{LimitsError, MAX_COMMAND, NamespaceFacts, Slice, completion_cap, entries_for};

fn facts(sector_size: u32) -> NamespaceFacts {
    NamespaceFacts {
        active: true,
        sector_size,
        sectors: (1 << 30) / u64::from(sector_size),
        metadata_size: 0,
        protection_type: 0,
        max_transfer: 128 << 10,
        boundary: 0,
        max_queue_size: 256,
    }
}

#[test]
fn both_sector_sizes_yield_a_4k_aligned_transfer_and_a_tracker_bounded_depth() {
    for sector in [512, 4096] {
        let limits = facts(sector).limits(64).unwrap();
        assert_eq!(
            (limits.sector_size, limits.capacity, limits.transfer),
            (sector, 1 << 30, 128 << 10)
        );
        assert_eq!(1u32 << limits.sector_shift, sector);
        assert_eq!(
            (limits.depth, limits.io_queue_size, limits.io_queue_requests),
            (64, 256, 64)
        );
        // A 256-entry qpair keeps 64 entries of completion headroom.
        let full = facts(sector).limits(1000).unwrap();
        assert_eq!(
            (full.depth, full.commands, full.io_queue_requests),
            (192, 192, 192)
        );
    }
}

#[test]
fn one_queue_pair_of_an_nvme_drive_holds_the_whole_table_of_an_owner() {
    use crate::bind::DeviceKind::Nvme;
    use crate::storage::AttachShape;
    let mut drive = facts(512);
    drive.max_queue_size = AttachShape::queue_entries(Nvme).unwrap();
    let table = AttachShape::asked(Nvme);
    let limits = drive.limits(table).unwrap().over(table, 1);
    assert_eq!(
        limits.depth, 192,
        "168 reads, 23 writes and 1 metadata command"
    );
    drive.max_queue_size = 128;
    let short = drive.limits(table).unwrap();
    assert!(
        short.over(table, 1).depth < 192,
        "premise: a pair of few entries bounds the table"
    );
}

#[test]
fn the_transfer_is_capped_at_256k_and_rounded_down_to_4k() {
    let mut big = facts(512);
    big.max_transfer = 1 << 20;
    assert_eq!(big.limits(8).unwrap().transfer, MAX_COMMAND);
    let mut odd = facts(512);
    odd.max_transfer = 130 << 10;
    assert_eq!(odd.limits(8).unwrap().transfer, 128 << 10);
    for bad in [0, 2048, (8 << 10) + 1] {
        let mut small = facts(512);
        small.max_transfer = bad;
        assert_eq!(small.limits(8), Err(LimitsError::Transfer(bad)), "{bad}");
    }
}

#[test]
fn a_queue_with_no_tracker_and_a_requested_depth_of_zero_refuse_the_depth() {
    for (entries, requested) in [(0, 8), (1, 8), (256, 0)] {
        let mut qpair = facts(512);
        qpair.max_queue_size = entries;
        assert_eq!(
            qpair.limits(requested),
            Err(LimitsError::Depth),
            "{entries} entries, {requested} requested"
        );
    }
}

#[test]
fn unusable_namespaces_refuse_in_order() {
    let mut inactive = facts(512);
    inactive.active = false;
    assert_eq!(inactive.limits(8), Err(LimitsError::Inactive));
    let mut metadata = facts(512);
    metadata.metadata_size = 8;
    assert_eq!(metadata.limits(8), Err(LimitsError::Formatted));
    let mut protected = facts(512);
    protected.protection_type = 1;
    assert_eq!(protected.limits(8), Err(LimitsError::Formatted));
    for sector in [0, 520, 8192] {
        let mut odd = facts(512);
        odd.sector_size = sector;
        assert_eq!(odd.limits(8), Err(LimitsError::SectorSize(sector)));
    }
    let mut tiny = facts(512);
    tiny.sectors = 7;
    assert_eq!(tiny.limits(8), Err(LimitsError::ZeroCapacity));
}

#[test]
fn the_completion_cap_is_a_quarter_of_the_entries_between_1_and_128() {
    for (entries, cap) in [
        (1, 1),
        (7, 1),
        (8, 2),
        (256, 64),
        (511, 127),
        (512, 128),
        (4096, 128),
    ] {
        assert_eq!(completion_cap(entries), cap, "{entries} entries");
    }
}

/// The tracker count follows the qpair's completion headroom at both clamps.
#[test]
fn trackers_leave_the_qpair_s_completion_headroom() {
    for (entries, trackers) in [(2, 1), (4, 3), (256, 192), (1024, 896)] {
        let mut qpair = facts(512);
        qpair.max_queue_size = entries;
        assert_eq!(
            qpair.limits(u32::MAX).unwrap().depth,
            trackers,
            "{entries} entries"
        );
    }
}

#[test]
fn a_stated_boundary_of_any_size_refuses_behind_the_capacity_and_ahead_of_the_transfer() {
    for boundary in [1, 64, 100, 255, 256, 512, 1 << 31, u32::MAX] {
        let refused = Err(LimitsError::Boundary(boundary));
        let mut stated = facts(512);
        stated.boundary = boundary;
        assert_eq!(stated.limits(8), refused);
        stated.max_transfer = 0;
        assert_eq!(stated.limits(8), refused, "{boundary}: no transfer");
        stated.sectors = 7;
        assert_eq!(
            stated.limits(8),
            Err(LimitsError::ZeroCapacity),
            "{boundary}: no capacity"
        );
    }
}

/// `Slice::on` checks whole 4 KiB units, then the capacity, then the base through `off_grain`.
#[test]
fn a_slice_is_held_to_whole_units_then_to_the_capacity_then_to_the_lengths_of_its_base() {
    const CAPACITY: u64 = 1 << 30;
    const LAST: u64 = u64::MAX - 4095;
    let on = |base, length| Slice { base, length }.on(CAPACITY, |_| None);
    for (base, length) in [
        (0, 0),
        (4096, 0),
        (512, 4096),
        (0, 4608),
        (512, 2 * CAPACITY),
    ] {
        let refused = Err(LimitsError::SliceUnits);
        assert_eq!(on(base, length), refused, "{base} {length}");
    }
    for (base, length) in [
        (0, CAPACITY + 4096),
        (4096, CAPACITY),
        (CAPACITY, 4096),
        (LAST, 4096),
        (LAST, LAST),
    ] {
        let refused = Err(LimitsError::SliceEnd);
        assert_eq!(on(base, length), refused, "{base} {length}");
    }
    for (base, length) in [
        (0, CAPACITY),
        (0, 4096),
        (4096, CAPACITY - 4096),
        (CAPACITY - 4096, 4096),
    ] {
        let taken = Ok(Slice { base, length });
        assert_eq!(on(base, length), taken, "{base} {length}");
    }
    let judged = |base, length| Slice { base, length }.on(CAPACITY, |base| Some(base / 2));
    assert_eq!(judged(8192, 4096), Err(LimitsError::SliceBase(4096)));
    let zero = Slice {
        base: 0,
        length: 4096,
    };
    assert_eq!(judged(0, 4096), Ok(zero), "no length judges base zero");
    assert_eq!(judged(512, 4096), Err(LimitsError::SliceUnits));
    assert_eq!(judged(8192, CAPACITY), Err(LimitsError::SliceEnd));
}

#[test]
fn the_entries_asked_for_a_count_of_commands_leave_a_pair_that_many_behind_its_completion_headroom()
{
    let by_hand = [
        (1, 2),
        (3, 4),
        (192, 256),
        (204, 272),
        (236, 315),
        (384, 512),
        (1000, 1128),
    ];
    for (commands, entries) in by_hand {
        assert_eq!(entries_for(commands), entries, "{commands} commands");
    }
    for commands in 1..=4096 {
        let entries = entries_for(commands);
        let held = entries - completion_cap(entries);
        assert!(
            (commands..commands + 2).contains(&held),
            "{entries} entries hold {held} commands for {commands}"
        );
    }
}
