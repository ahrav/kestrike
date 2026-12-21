//! These tests check [`children`] and [`NamespaceFacts::limits`] under [`SPLIT_AT_GRANT`] against [`cut`], a
//! transcription of the cut rule of SPDK's `_nvme_ns_cmd_rw`, and check [`cut`] against the counts in [`CALLS`]
//! and [`POOLS`].

use super::super::config::IO_UNIT;
use super::limits::{LimitsError, MAX_COMMAND, NamespaceFacts, SPLIT_AT_GRANT, children};

const SECTOR: u64 = 512;

struct Split;

impl Split {
    fn on() -> Self {
        SPLIT_AT_GRANT.set(true);
        Self
    }
}

impl Drop for Split {
    fn drop(&mut self) {
        SPLIT_AT_GRANT.set(false);
    }
}

/// For one read or write of `count` sectors at `lba`, [`cut`] returns `(device run count, held request count)`.
/// When `stripe` is nonzero, `cut` splits commands at each `stripe`-sector boundary they cross. It splits a
/// command longer than `max_io` sectors into runs of at most `max_io` sectors.
/// `stripe` is zero or a power of two.
fn cut(lba: u64, count: u64, max_io: u64, stripe: u64) -> (u32, u32) {
    let parts = |per: u64, mask: u64| {
        let (mut at, mut left, mut runs, mut requests) = (lba, count, 0, 1);
        while left > 0 {
            let part = (per - (at & mask)).min(left);
            let (below, held) = cut(at, part, max_io, stripe);
            (runs, requests) = (runs + below, requests + held);
            (at, left) = (at + part, left - part);
        }
        (runs, requests)
    };
    if stripe > 0 && (lba & (stripe - 1)) + count > stripe {
        parts(stripe, stripe - 1)
    } else if count > max_io {
        parts(max_io, 0)
    } else {
        (1, 1)
    }
}

/// Each row records the target's maximum transfer size (bytes), the call's byte offset and length (bytes), the
/// target's command count for the call, and the qpair's held request count after the submit.
const CALLS: [(u64, u64, u64, u32, u32); 33] = [
    (65_536, 0, 4096, 1, 1),
    (65_536, 4096, 16_384, 1, 1),
    (65_536, 0, 65_536, 1, 1),
    (65_536, 0, 131_072, 2, 3),
    (65_536, 4096, 131_072, 2, 3),
    (65_536, 0, 135_168, 3, 4),
    (65_536, 0, 196_608, 3, 4),
    (65_536, 0, 262_144, 4, 5),
    (65_536, 4096, 262_144, 4, 5),
    (65_536, 130_560, 262_144, 4, 5),
    (65_536, 1_048_576, 258_048, 4, 5),
    (131_072, 0, 4096, 1, 1),
    (131_072, 4096, 16_384, 1, 1),
    (131_072, 0, 65_536, 1, 1),
    (131_072, 0, 131_072, 1, 1),
    (131_072, 4096, 131_072, 1, 1),
    (131_072, 0, 135_168, 2, 3),
    (131_072, 0, 196_608, 2, 3),
    (131_072, 0, 262_144, 2, 3),
    (131_072, 4096, 262_144, 2, 3),
    (131_072, 130_560, 262_144, 2, 3),
    (131_072, 1_048_576, 258_048, 2, 3),
    (262_144, 0, 4096, 1, 1),
    (262_144, 4096, 16_384, 1, 1),
    (262_144, 0, 65_536, 1, 1),
    (262_144, 0, 131_072, 1, 1),
    (262_144, 4096, 131_072, 1, 1),
    (262_144, 0, 135_168, 1, 1),
    (262_144, 0, 196_608, 1, 1),
    (262_144, 0, 262_144, 1, 1),
    (262_144, 4096, 262_144, 1, 1),
    (262_144, 130_560, 262_144, 1, 1),
    (262_144, 1_048_576, 258_048, 1, 1),
];

/// Each row records the target's largest transfer (bytes), qpair request-pool capacity (requests), read length
/// (bytes), and number of reads the qpair accepted from a burst of 24.
const POOLS: [(u64, u32, u64, u32); 24] = [
    (65_536, 16, 131_072, 5),
    (65_536, 16, 262_144, 3),
    (65_536, 24, 131_072, 8),
    (65_536, 24, 262_144, 4),
    (65_536, 48, 131_072, 16),
    (65_536, 48, 262_144, 9),
    (65_536, 32, 131_072, 10),
    (65_536, 32, 262_144, 6),
    (131_072, 16, 131_072, 16),
    (131_072, 16, 262_144, 5),
    (131_072, 24, 131_072, 24),
    (131_072, 24, 262_144, 8),
    (131_072, 48, 131_072, 24),
    (131_072, 48, 262_144, 16),
    (131_072, 32, 131_072, 24),
    (131_072, 32, 262_144, 10),
    (262_144, 16, 131_072, 16),
    (262_144, 16, 262_144, 16),
    (262_144, 24, 131_072, 24),
    (262_144, 24, 262_144, 24),
    (262_144, 48, 131_072, 24),
    (262_144, 48, 262_144, 24),
    (262_144, 32, 131_072, 24),
    (262_144, 32, 262_144, 24),
];

fn facts(max_transfer: u32, boundary: u32, entries: u32) -> NamespaceFacts {
    NamespaceFacts {
        active: true,
        sector_size: SECTOR as u32,
        sectors: (1 << 30) / SECTOR,
        metadata_size: 0,
        protection_type: 0,
        max_transfer,
        boundary,
        max_queue_size: entries,
    }
}

#[test]
fn the_cut_rule_reads_the_commands_and_requests_the_pinned_driver_gave_on_three_grants() {
    for (grant, start, len, commands, requests) in CALLS {
        assert_eq!(
            cut(start / SECTOR, len / SECTOR, grant / SECTOR, 0),
            (commands, requests),
            "grant {grant}, {len} bytes at {start}"
        );
    }
}

#[test]
fn a_request_pool_took_as_many_reads_as_the_cut_rule_s_requests_fit() {
    for (grant, pool, len, taken) in POOLS {
        let (_, requests) = cut(0, len / SECTOR, grant / SECTOR, 0);
        assert_eq!(
            (pool / requests).min(24),
            taken,
            "grant {grant}, a pool of {pool}, reads of {len} bytes"
        );
    }
}

fn most(transfer: u32, grant: u32, boundary: u64) -> (u32, u32) {
    let unit = IO_UNIT as u64;
    let (max_io, stripe) = (u64::from(grant) / SECTOR, boundary / SECTOR);
    let mut most = (0, 0);
    for start in (0..2 << 20).step_by(IO_UNIT) {
        for len in (unit..=u64::from(transfer)).step_by(IO_UNIT) {
            let (runs, requests) = cut(start / SECTOR, len / SECTOR, max_io, stripe);
            most = (most.0.max(runs), most.1.max(requests));
        }
    }
    most
}

const GRANTS: [u32; 9] = [
    4096,
    8192,
    16_384,
    65_536,
    255 * 512,
    131_072,
    196_608,
    262_144,
    1 << 20,
];
const BOUNDARIES: [u64; 7] = [0, 8192, 32_768, 131_072, 262_144, 524_288, 1 << 20];

#[test]
fn the_bounds_cover_every_command_up_to_the_driver_s_largest_on_each_grant_and_boundary() {
    let print = std::env::var_os("OUTSIDE_SPLIT_TABLE").is_some();
    for grant in GRANTS {
        for boundary in BOUNDARIES {
            let (runs, requests) = most(MAX_COMMAND, grant, boundary);
            let (trackers, pool) = children(MAX_COMMAND, grant, boundary);
            assert!(
                runs <= trackers && requests <= pool,
                "grant {grant}, boundary {boundary}: {runs} runs and {requests} requests against {trackers} and {pool}"
            );
            if boundary == 0 {
                assert_eq!((runs, requests), (trackers, pool), "grant {grant}");
            }
            let cut_at = grant.min(MAX_COMMAND) / IO_UNIT as u32 * IO_UNIT as u32;
            let (kept, kept_pool) = children(cut_at, grant, boundary);
            let (under, under_pool) = most(cut_at, grant, boundary);
            assert!(
                under <= kept && under_pool <= kept_pool,
                "grant {grant}, boundary {boundary}, commands cut at {cut_at}"
            );
            if print {
                println!(
                    "SPLIT grant={grant} boundary={boundary} transfer={MAX_COMMAND} most_runs={runs} bound_runs={trackers} most_requests={requests} bound_requests={pool} cut={cut_at} cut_most_runs={under} cut_bound_runs={kept} cut_most_requests={under_pool} cut_bound_requests={kept_pool}"
                );
            }
        }
    }
}

#[test]
fn a_transfer_within_the_grant_keeps_one_tracker_or_the_boundary_s_pieces() {
    for grant in GRANTS {
        let cut_at = grant.min(MAX_COMMAND) / IO_UNIT as u32 * IO_UNIT as u32;
        assert_eq!(children(cut_at, grant, 0), (1, 1), "grant {grant}");
        for boundary in &BOUNDARIES[1..] {
            let pieces = u32::try_from(u64::from(cut_at).div_ceil(*boundary) + 1).unwrap();
            assert_eq!(
                children(cut_at, grant, *boundary),
                (pieces, pieces + 1),
                "grant {grant}, boundary {boundary}"
            );
        }
    }
}

#[test]
fn limits_keep_the_largest_command_and_reserve_its_runs_on_a_namespace_that_grants_less() {
    let cell = facts(131_072, 0, 256);
    let kept = cell.limits(16).unwrap();
    assert_eq!(
        (kept.transfer, kept.depth, kept.io_queue_requests),
        (131_072, 16, 16)
    );
    {
        let _split = Split::on();
        let split = cell.limits(16).unwrap();
        assert_eq!(
            (split.transfer, split.depth, split.io_queue_requests),
            (MAX_COMMAND, 16, 48)
        );
        assert_eq!(cell.limits(1000).unwrap().depth, 96);
        let odd = facts(255 * 512, 0, 256).limits(1000).unwrap();
        assert_eq!(
            (odd.transfer, odd.depth, odd.io_queue_requests),
            (MAX_COMMAND, 64, 256)
        );
        let least = facts(4096, 0, 256).limits(1000).unwrap();
        assert_eq!(
            (least.transfer, least.depth, least.io_queue_requests),
            (MAX_COMMAND, 3, 195)
        );
        assert_eq!(
            facts(4096, 0, 64).limits(16),
            Err(LimitsError::Depth),
            "48 trackers hold no command of 64 runs"
        );
        assert_eq!(
            facts(2048, 0, 256).limits(16),
            Err(LimitsError::Transfer(2048))
        );
        let whole = facts(262_144, 0, 256).limits(16).unwrap();
        assert_eq!(
            (whole.transfer, whole.depth, whole.io_queue_requests),
            (MAX_COMMAND, 16, 16)
        );
    }
    assert_eq!(cell.limits(16).unwrap(), kept);
}

pub(crate) fn scripted_split_over(
    address: &str,
    registration: &mut crate::native::ArenaRegistration<'_>,
    polls: usize,
    grant: (u32, u32, u32),
) -> super::disk::SpdkDisk<'static, super::disk_tests::Scripted> {
    let _split = Split::on();
    super::outstanding_tests::scripted_silent_over(address, registration, polls, grant)
}

/// Each row records a target's largest transfer (bytes) and boundary (sectors), a read's byte offset and length,
/// and the read's command count and held request count on the pinned driver. Each boundary is a power of two.
const BOUNDED: [(u32, u32, u64, u64, u32, u32); 8] = [
    (131_072, 64, 4096, 131_072, 5, 6),
    (131_072, 64, 0, 262_144, 8, 9),
    (131_072, 64, 4096, 262_144, 9, 10),
    (131_072, 256, 0, 262_144, 2, 3),
    (131_072, 256, 4096, 262_144, 3, 4),
    (65_536, 64, 4096, 262_144, 9, 10),
    (262_144, 64, 4096, 262_144, 9, 10),
    (262_144, 512, 4096, 262_144, 2, 3),
];

/// Each row has the fields of a [`BOUNDED`] row, recorded at a boundary of 100, 255 or 24 sectors.
const MASKED: [(u32, u32, u64, u64, u32, u32); 6] = [
    (131_072, 100, 16_384, 118_784, 17, 18),
    (131_072, 100, 16_384, 249_856, 33, 34),
    (262_144, 100, 16_384, 249_856, 33, 34),
    (262_144, 255, 4096, 262_144, 5, 6),
    (131_072, 24, 8192, 126_976, 17, 18),
    (65_536, 100, 16_384, 53_248, 9, 10),
];

fn read_by_the_rule((grant, boundary, start, len, runs, requests): (u32, u32, u64, u64, u32, u32)) {
    assert_eq!(
        cut(
            start / SECTOR,
            len / SECTOR,
            u64::from(grant) / SECTOR,
            u64::from(boundary)
        ),
        (runs, requests),
        "grant {grant}, boundary {boundary} sectors, {len} bytes at {start}"
    );
}

#[test]
fn the_cut_rule_and_the_bounds_read_the_pinned_driver_s_counts_at_a_power_of_two_boundary() {
    for row in BOUNDED {
        read_by_the_rule(row);
        let (grant, boundary, _, len, runs, requests) = row;
        let transfer = u32::try_from(len).unwrap();
        let (trackers, pool) = children(transfer, grant, u64::from(boundary) * SECTOR);
        assert!(
            runs <= trackers && requests <= pool,
            "grant {grant}, boundary {boundary} sectors, {len} bytes: {trackers} trackers and {pool} requests"
        );
    }
}

#[test]
fn a_boundary_that_is_no_power_of_two_held_more_runs_and_requests_than_limits_reserve() {
    for row in MASKED {
        read_by_the_rule(row);
        let (grant, boundary, _, len, runs, requests) = row;
        let cut_at = grant.min(MAX_COMMAND) / IO_UNIT as u32 * IO_UNIT as u32;
        if len > u64::from(cut_at) {
            continue;
        }
        let limits = facts(grant, boundary, 256).limits(1000).unwrap();
        assert_eq!(limits.transfer, cut_at);
        let (trackers, pool) = children(cut_at, grant, u64::from(boundary) * SECTOR);
        assert_eq!(
            (limits.depth, limits.io_queue_requests),
            (192 / trackers, 192 / trackers * pool)
        );
        assert!(
            runs > trackers && requests > pool,
            "grant {grant}, boundary {boundary} sectors, {len} bytes: {runs} runs and {requests} requests against the {trackers} and {pool} reserved"
        );
    }
}
