//! Namespace and qpair facts against the driver's effective limits.

use super::limits::{LimitsError, MAX_COMMAND, NamespaceFacts, Slice, completion_cap};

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
        assert_eq!(facts(sector).limits(1000).unwrap().depth, 192);
    }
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
fn a_boundary_splits_commands_so_depth_counts_child_trackers() {
    let mut split = facts(512);
    split.boundary = 64; // 32 KiB
    let limits = split.limits(1000).unwrap();
    // A 128 KiB command crosses at most four 32 KiB boundaries: five children and the parent.
    assert_eq!((limits.depth, limits.io_queue_requests), (192 / 5, 38 * 6));
    // The 255-sector limit rounds down to 124 KiB. A command that starts one sector before a 32 KiB boundary crosses
    // four boundaries: five children and the parent. A 27-entry qpair has 21 trackers.
    let mut rounded = facts(512);
    (
        rounded.boundary,
        rounded.max_transfer,
        rounded.max_queue_size,
    ) = (64, 255 * 512, 27);
    let limits = rounded.limits(8).unwrap();
    assert_eq!((limits.depth, limits.io_queue_requests), (4, 24));
    // A 128 KiB command crosses a 256 KiB boundary at most once: two children and the parent. A 12-entry qpair has 9
    // trackers.
    let mut wide = facts(512);
    (wide.boundary, wide.max_queue_size) = (512, 12);
    let limits = wide.limits(8).unwrap();
    assert_eq!((limits.depth, limits.io_queue_requests), (4, 12));
    split.max_queue_size = 4;
    assert_eq!(split.limits(8), Err(LimitsError::Depth));
    assert_eq!(facts(512).limits(0), Err(LimitsError::Depth));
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
    for boundary in [3, 100, 255, u32::MAX] {
        let mut masked = facts(512);
        masked.boundary = boundary;
        assert_eq!(masked.limits(8), Err(LimitsError::Boundary(boundary)));
    }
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

/// One read that SPDK's NVMe driver, at the release the workspace links, made on a namespace of 512-byte
/// sectors: the namespace's largest transfer in bytes and its boundary in sectors, the read's byte offset and
/// length, the commands the target took for it and the requests the qpair held behind the submit.
type Held = (u32, u32, u64, u64, u32, u32);

/// Reads of the namespace's largest transfer at a boundary that is a power of two.
const BOUNDED: [Held; 3] = [
    (131_072, 64, 4096, 131_072, 5, 6),
    (262_144, 64, 4096, 262_144, 9, 10),
    (262_144, 512, 4096, 262_144, 2, 3),
];

/// Reads within the namespace's largest transfer at a boundary of 100, 255 or 24 sectors.
const MASKED: [Held; 5] = [
    (131_072, 100, 16_384, 118_784, 17, 18),
    (262_144, 100, 16_384, 249_856, 33, 34),
    (262_144, 255, 4096, 262_144, 5, 6),
    (131_072, 24, 8192, 126_976, 17, 18),
    (65_536, 100, 16_384, 53_248, 9, 10),
];

/// The commands SPDK sends and the requests its qpair holds for one command of `count` sectors at `lba`, within
/// the namespace's largest transfer, at a boundary of `stripe` sectors, which is nonzero. SPDK splits a command
/// with `(lba & (stripe - 1)) + count > stripe` into pieces of at most `stripe - (at & (stripe - 1))` sectors,
/// `at` being a piece's first sector, and holds one request for each piece and one for the command.
fn cut(lba: u64, count: u64, stripe: u64) -> (u32, u32) {
    let mask = stripe - 1;
    if (lba & mask) + count <= stripe {
        return (1, 1);
    }
    let (mut at, mut left, mut pieces) = (lba, count, 0);
    while left > 0 {
        let piece = (stripe - (at & mask)).min(left);
        (at, left, pieces) = (at + piece, left - piece, pieces + 1);
    }
    (pieces, pieces + 1)
}

fn bounded(max_transfer: u32, boundary: u32) -> NamespaceFacts {
    NamespaceFacts {
        max_transfer,
        boundary,
        ..facts(512)
    }
}

/// At a boundary that is a power of two, a read of the largest transfer that starts inside a boundary held the
/// commands and the requests of the cut rule on SPDK, and `limits` reserves both for each command: the depth is
/// the qpair's trackers over those commands, and the request pool is the depth times those requests.
#[test]
fn a_power_of_two_boundary_reserves_the_commands_and_requests_spdk_held() {
    for (grant, boundary, start, len, commands, requests) in BOUNDED {
        let row = format!("a grant of {grant} bytes, a boundary of {boundary} sectors");
        assert_eq!(
            cut(start / 512, len / 512, u64::from(boundary)),
            (commands, requests),
            "{row}"
        );
        let limits = bounded(grant, boundary).limits(1000).unwrap();
        assert_eq!(u64::from(limits.transfer), len, "{row}");
        // A 256-entry qpair has 192 trackers.
        let depth = 192 / commands;
        assert_eq!(
            (limits.depth, limits.io_queue_requests),
            (depth, depth * requests),
            "{row}"
        );
    }
    // A 128 KiB command crosses a boundary of 128 KiB or more at most once: two children and the parent.
    for shift in 8..u32::BITS {
        let limits = bounded(128 << 10, 1 << shift).limits(8).unwrap();
        assert_eq!(
            (limits.depth, limits.io_queue_requests),
            (8, 24),
            "a boundary of 2^{shift} sectors"
        );
    }
}

/// A boundary that is no power of two refuses with a cause of its own, behind the capacity's check and ahead of
/// the transfer's. Each read of [`MASKED`] is within its namespace's largest transfer and holds the counts of
/// the cut rule, which are more commands and more requests than the `ceil(transfer / boundary) + 1` children and
/// their parent that the depth counts at a power of two.
#[test]
fn a_boundary_that_is_no_power_of_two_is_refused_ahead_of_the_transfer() {
    for (grant, boundary, start, len, commands, requests) in MASKED {
        let row = format!("a grant of {grant} bytes, a boundary of {boundary} sectors");
        assert_eq!(
            cut(start / 512, len / 512, u64::from(boundary)),
            (commands, requests),
            "{row}"
        );
        let children =
            u32::try_from(u64::from(grant).div_ceil(u64::from(boundary) * 512) + 1).unwrap();
        assert!(
            len <= u64::from(grant) && commands > children && requests > children + 1,
            "{row}: {children} children"
        );
        let mut masked = bounded(grant, boundary);
        assert_eq!(
            masked.limits(1000),
            Err(LimitsError::Boundary(boundary)),
            "{row}"
        );
        masked.max_transfer = 0;
        assert_eq!(
            masked.limits(1000),
            Err(LimitsError::Boundary(boundary)),
            "{row}: ahead of the transfer's check"
        );
        masked.sectors = 7;
        assert_eq!(
            masked.limits(1000),
            Err(LimitsError::ZeroCapacity),
            "{row}: behind the capacity's check"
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
