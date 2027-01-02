//! The suffix appender: a refusal before acknowledgment changes nothing, the cut lies between two records, a block
//! is encoded from its retained payload to the same bytes on every attempt, the tenure's capacity follows the
//! settled floor, and a chain of tenures replays each suffix in ancestry order under seeded schedules of fills,
//! replacements, evictions, publishes, lost writes, crashes, stale landings and block damage.
//!
//! The reuse rule over the log's positions and durable prefix: `reusable` returns a retired slot only when its word
//! counts no right and, while admission is open, only once the block naming its record lies inside the durable
//! prefix, also for a position a retirement left through `JournalHold::retire` and judged against the journal's
//! prefix word.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use super::capture::CaptureEntry;
use super::delta::{
    BlockHole, COMMAND_BLOCKS, Cause, Identity, Record, UNIT_LEN, command, decode, identity_of,
    room, verifies,
};
use super::delta_replay::{PLANT, Plant};
use super::delta_replay_oracle::{SuffixLoad, replay};
use super::delta_tests::{SESSION, block, earlier_parts, remove, shard, wide};
use super::durable::{
    LSN_LIMIT, LSN_READ_LIMIT, LSN_SHIFT, NO_RECORD, UNSTAGED, position, reusable,
};
use super::suffix::*;
use super::{JournalHold, JournalWords, PARKED_EPOCH};
use crate::failover::records::{Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 100_000_000,
    queue_blocks: 4,
    oldest_ns: 1_000_000_000,
    uncertified: 1 << 40,
    rest_ns: 50_000_000,
};

/// The next block `log` hands its writer, encoded as a write attempt carries it. The buffer starts out filled with
/// a nonzero byte, so the unit shows that the encode writes every byte.
pub(crate) fn take(log: &mut SuffixLog) -> Option<(u64, Box<[u8; UNIT_LEN]>)> {
    let mut unit = Box::new([0xa5; UNIT_LEN]);
    let lsn = log.take(&mut unit)?;
    Some((lsn, unit))
}

/// A layout whose delta region holds `blocks` blocks.
pub(super) fn layout(blocks: u64) -> Layout {
    Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + blocks,
        slots: 0,
        slot_units: 0,
        entries: 0,
    }
}

pub(super) fn opened(region: (SuffixLimits, u64), range: (u64, u64), floor: u64) -> SuffixLog {
    opened_as(false, region, range, floor)
}

pub(super) fn opened_as(
    short_removals: bool,
    (limits, blocks): (SuffixLimits, u64),
    (start, end): (u64, u64),
    floor: u64,
) -> SuffixLog {
    let mut log = SuffixLog::under(short_removals);
    let suffix = Suffix {
        session: SESSION,
        start,
        certified: start,
        end,
    };
    let opened = log.open(
        (Crc32c::detect(), shard()),
        (limits, &layout(blocks)),
        suffix,
        floor,
    );
    let valid = blocks > 0
        && limits.queue_blocks > 0
        && limits.uncertified > 0
        && limits.oldest_ns > u64::from(limits.flush_ns);
    assert_eq!(opened, valid, "open reports whether admission opened");
    log
}

fn open(start: u64, reserved: u64, blocks: u64) -> SuffixLog {
    opened((LIMITS, blocks), (start, reserved), start)
}

fn insert(slot: usize, start: u64) -> Record {
    Record::Insert(wide(slot, start, 1))
}

/// A REPLACE whose new entry names 2115 extents: a record that spans five blocks from an empty block.
pub(crate) fn widest() -> Record {
    Record::Replace {
        old: identity_of(&wide(0, 0, 1)),
        cause: Cause::Evict,
        new: wide(1, 100, 2115),
    }
}

/// Appends `record` and asserts that the refusal `refusal` leaves the whole log unchanged.
fn refused(log: &mut SuffixLog, now: u64, record: &Record, refusal: SuffixRefusal) {
    let before = format!("{log:?}");
    assert_eq!(log.append(now, record), Err(refusal));
    assert_eq!(format!("{log:?}"), before, "{refusal:?} changes nothing");
}

#[test]
fn a_closed_log_refuses_every_append_and_seals_a_zero_cut() {
    let mut log = SuffixLog::default();
    assert_eq!(log.append(0, &insert(0, 0)), Err(SuffixRefusal::Closed));
    assert_eq!(log.seal_cut(), 0);
    assert_eq!(take(&mut log), None);
    assert!(!log.needs_extension(1));
}

#[test]
fn the_pending_records_are_those_with_a_part_in_a_block_that_awaits_its_write() {
    let limits = SuffixLimits {
        queue_blocks: 8,
        ..LIMITS
    };
    let mut log = opened((limits, 16), (0, 16), 0);
    assert_eq!(log.pending_records(), 0, "an idle log");
    for slot in 0..3 {
        log.append(0, &insert(slot, 10 * slot as u64)).unwrap();
    }
    assert_eq!(log.pending_records(), 3, "three records in the open block");
    log.seal_cut();
    let (lsn, _) = take(&mut log).unwrap();
    log.failed(lsn);
    assert_eq!(
        log.pending_records(),
        3,
        "a block whose write failed keeps its records"
    );
    let (lsn, _) = take(&mut log).unwrap();
    log.written(lsn);
    assert_eq!(log.pending_records(), 0, "the block's write completed");
    log.append(0, &widest()).unwrap();
    log.append(0, &insert(4, 40)).unwrap();
    assert_eq!(
        log.queued().0,
        5,
        "premise: the wide record spans five blocks, four sealed and the open one"
    );
    for written in 1..=4 {
        let (lsn, _) = take(&mut log).unwrap();
        log.written(lsn);
        assert_eq!(
            log.pending_records(),
            2,
            "{written} of the wide record's five blocks are durable: the wrong forms count the blocks, or \
             only the records that begin in a pending block"
        );
    }
    log.seal_cut();
    let (lsn, _) = take(&mut log).unwrap();
    log.written(lsn);
    assert_eq!(
        log.pending_records(),
        0,
        "the fifth block's write completed"
    );
}

#[test]
fn a_log_takes_a_record_only_under_its_pair_and_one_with_a_record_and_no_pair_reads_as_another_tenures()
 {
    let own = (shard(), SESSION);
    let other = (shard(), SESSION + 2);
    // A log that never opened holds no pair, refuses every append and stays idle.
    let mut unopened = SuffixLog::default();
    assert_eq!(
        unopened.append(0, &insert(0, 0)),
        Err(SuffixRefusal::Closed)
    );
    assert_eq!((unopened.tenure(), unopened.idle()), (None, true));
    assert!(
        !unopened.of_another(own) && !unopened.of_another(other),
        "a log that never opened is no other tenure's"
    );
    // An opened log holds its pair before its first record, with a record and behind a close.
    let mut log = open(0, 8, 8);
    assert_eq!((log.tenure(), log.idle()), (Some(own), true));
    assert!(!log.of_another(own) && log.of_another(other));
    log.append(0, &insert(0, 0)).unwrap();
    assert_eq!((log.tenure(), log.idle()), (Some(own), false));
    assert!(!log.of_another(own) && log.of_another(other));
    log.close();
    assert_eq!(log.tenure(), Some(own), "a close keeps the pair");
    assert!(!log.of_another(own) && log.of_another(other));
    // The planted state: the hook takes the pair of a log that holds a record.
    let mut planted = open(0, 8, 8);
    planted.append(0, &insert(0, 0)).unwrap();
    planted.drop_pair();
    assert_eq!((planted.tenure(), planted.idle()), (None, false));
    assert!(
        planted.of_another(own) && planted.of_another(other),
        "a log with a record and no pair is another tenure's for every pair"
    );
}

#[test]
fn a_log_that_opened_and_lost_its_pair_is_foreign_even_when_idle() {
    let pairs = [
        (shard(), SESSION),
        (shard(), SESSION + 2),
        (
            crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
            SESSION,
        ),
    ];
    let mut placed = SuffixLog::default();
    assert!(placed.place(7));
    assert!(pairs.into_iter().all(|pair| !placed.of_another(pair)));

    for (append, close) in [(false, false), (true, false), (true, true)] {
        let mut log = open(0, 8, 8);
        assert!(log.of_another(pairs[2]));
        if append {
            log.append(0, &insert(0, 0)).unwrap();
            log.seal_cut();
            let (lsn, _) = take(&mut log).unwrap();
            log.written(lsn);
            assert_eq!(log.durable(), 1);
        }
        if close {
            log.close();
        }
        log.drop_pair();
        assert_eq!((log.tenure(), log.idle()), (None, true));
        assert!(
            pairs.into_iter().all(|pair| log.of_another(pair)),
            "append {append}, close {close}"
        );
    }
}

#[test]
fn limits_with_no_queue_or_region_or_a_stall_bound_within_the_flush_interval_leave_the_log_closed()
{
    for limits in [
        (
            SuffixLimits {
                queue_blocks: 0,
                ..LIMITS
            },
            10,
        ),
        (LIMITS, 0),
        (
            SuffixLimits {
                oldest_ns: u64::from(LIMITS.flush_ns),
                ..LIMITS
            },
            10,
        ),
    ] {
        let mut log = opened(limits, (7, 17), 7);
        assert_eq!(
            log.append(0, &insert(0, 0)),
            Err(SuffixRefusal::Closed),
            "{limits:?}"
        );
        assert_eq!((log.seal_cut(), log.durable()), (7, 7), "{limits:?}");
        let reopened = log.open(
            (Crc32c::detect(), shard()),
            (LIMITS, &layout(10)),
            Suffix {
                session: SESSION,
                start: 7,
                certified: 7,
                end: 17,
            },
            7,
        );
        assert!(reopened, "a refused open leaves the log unused");
    }
    let mut log = SuffixLog::default();
    let session_zero = Suffix {
        session: 0,
        start: 7,
        certified: 7,
        end: 17,
    };
    let crc = (Crc32c::detect(), shard());
    assert!(!log.open(crc, (LIMITS, &layout(10)), session_zero, 7));
    assert_eq!(log.append(0, &insert(0, 0)), Err(SuffixRefusal::Closed));
    assert_eq!((log.seal_cut(), log.durable()), (7, 7));
    assert!(
        !log.required(),
        "a refused open of an unrequired log leaves it unrequired"
    );
    // A suffix recorded as certified past its start names blocks this log never wrote.
    let mut log = SuffixLog::default();
    let certified_ahead = Suffix {
        session: SESSION,
        start: 7,
        certified: 9,
        end: 17,
    };
    assert!(!log.open(crc, (LIMITS, &layout(10)), certified_ahead, 7));
    assert_eq!(log.append(0, &insert(0, 0)), Err(SuffixRefusal::Closed));
    // A record with no extent, or one spanning more blocks than a 3-block region, never fits.
    let mut log = opened(
        (
            SuffixLimits {
                queue_blocks: 10,
                ..LIMITS
            },
            3,
        ),
        (0, 3),
        0,
    );
    let mut empty = wide(0, 0, 1);
    empty.extents.clear();
    refused(&mut log, 0, &Record::Insert(empty), SuffixRefusal::Body);
    refused(
        &mut log,
        0,
        &Record::Insert(wide(0, 0, 2115)),
        SuffixRefusal::Body,
    );
    let five = SuffixLimits {
        queue_blocks: 5,
        ..LIMITS
    };
    let mut log = opened((five, 5), (0, 5), 0);
    assert_eq!(log.append(0, &widest()), Ok(position(4, 0)));
}

#[test]
fn the_last_block_of_the_latest_record_is_the_block_its_append_returned_also_where_it_sealed_that_block()
 {
    let (mut within, mut sealing, mut spanning) = (0, 0, 0);
    for extents in 1..=600 {
        let mut log = open(0, 5, 20);
        let at = log.append(0, &Record::Insert(wide(0, 0, extents)));
        let at = at.expect("the record is admitted");
        assert_eq!(position(log.last_block(), 0), at, "{extents} extents");
        match (log.head(), log.queued().1) {
            (0, _) => within += 1,
            (1, 0) => sealing += 1,
            _ => spanning += 1,
        }
    }
    assert!(
        within > 0 && sealing > 0 && spanning > 0,
        "{within} records leave their block open, {sealing} seal it and {spanning} span blocks"
    );
}

/// A required log stays required through a refused open and a close, and a close keeps the flush interval, so a
/// drained block's retry keeps its pace.
#[test]
fn a_required_log_stays_required_and_a_close_keeps_the_flush_interval() {
    let mut log = SuffixLog::default();
    log.require();
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 10,
    };
    let crc = (Crc32c::detect(), shard());
    let invalid = SuffixLimits {
        queue_blocks: 0,
        ..LIMITS
    };
    assert!(!log.open(crc, (invalid, &layout(10)), suffix, 0));
    assert!(log.required(), "a refused open keeps the requirement");
    assert_eq!(log.flush_ns(), 0);
    assert!(log.open(crc, (LIMITS, &layout(10)), suffix, 0));
    log.close();
    assert!(log.required() && !log.is_open());
    assert_eq!(log.flush_ns(), u64::from(LIMITS.flush_ns));
    assert_eq!(log.append(0, &insert(0, 0)), Err(SuffixRefusal::Closed));
}

/// A log opens once: a second open, while a block is queued or after one is written, changes nothing, so no
/// `(session, LSN)` is reissued with other bytes and the durable prefix never moves back.
#[test]
fn a_used_log_refuses_to_reopen_and_keeps_its_blocks() {
    let mut log = open(10, 20, 20);
    log.append(0, &insert(0, 0)).unwrap();
    log.seal_cut();
    let before = format!("{log:?}");
    let reopened = Suffix {
        session: SESSION,
        start: 30,
        certified: 30,
        end: 40,
    };
    let identity = (Crc32c::detect(), shard());
    assert!(!log.open(identity, (LIMITS, &layout(20)), reopened, 30));
    assert_eq!(format!("{log:?}"), before, "a queued block keeps the log");
    let (lsn, _) = take(&mut log).unwrap();
    assert!(!log.open(identity, (LIMITS, &layout(20)), reopened, 30));
    log.written(lsn);
    assert!(!log.open(identity, (LIMITS, &layout(20)), reopened, 30));
    assert_eq!((log.head(), log.durable()), (11, 11));
}

/// A completion of another LSN than the outstanding write changes nothing: the block stays outstanding, so no
/// second write of it is issued, and the matching completion then advances the durable prefix.
#[test]
fn a_stale_completion_leaves_the_outstanding_write_in_place() {
    let mut log = open(0, 20, 20);
    log.append(0, &insert(0, 0)).unwrap();
    log.seal_cut();
    log.append(0, &insert(1, 8)).unwrap();
    log.seal_cut();
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    log.written(1);
    assert_eq!(take(&mut log), None, "block 0 is still outstanding");
    assert_eq!(log.durable(), 0);
    log.written(0);
    assert_eq!(log.durable(), 1);
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(1));
}

/// `Body` depends on the record and the limits alone: a record that fits an empty block but not the room left in the
/// open one is admitted and spills into the next block, and a tenure starting near `LSN_LIMIT` refuses `Exhausted`
/// with no overflow.
#[test]
fn a_partly_filled_block_spills_a_fitting_record_and_the_lsn_limit_is_exhaustion() {
    let limits = SuffixLimits {
        queue_blocks: 2,
        ..LIMITS
    };
    let mut log = opened((limits, 100), (0, 100), 0);
    log.append(0, &insert(0, 0)).unwrap();
    let nearly = Record::Insert(wide(1, 8, (room() - 100) / 8));
    assert_eq!(
        log.append(0, &nearly),
        Ok(position(1, 0)),
        "the record spans into block 1"
    );
    assert_eq!(log.head(), 1);
    let mut limit = open(LSN_LIMIT - 1, LSN_LIMIT + 1, u64::MAX / 2);
    limit.append(0, &insert(0, 0)).unwrap();
    limit.seal_cut();
    limit.append(0, &insert(1, 8)).unwrap();
    limit.seal_cut();
    refused(&mut limit, 0, &insert(2, 16), SuffixRefusal::Exhausted);
}

#[test]
fn the_cut_lies_between_the_records_appended_before_and_after_it() {
    let mut log = open(10, 20, 20);
    let before = log.append(0, &insert(0, 0)).unwrap();
    assert_eq!(
        before >> LSN_SHIFT,
        10,
        "the first record lands in block 10"
    );
    let cut = log.seal_cut();
    assert_eq!(cut, 11, "the sealed block is below the cut");
    let after = log.append(2, &insert(1, 8)).unwrap();
    assert_eq!(
        after >> LSN_SHIFT,
        cut,
        "a record after the cut lands at or above it"
    );
    assert_eq!(log.seal_cut(), 12);
    let (lsn, bytes) = take(&mut log).unwrap();
    assert_eq!(lsn, 10);
    let decoded = decode(Crc32c::detect(), block(10), SESSION, &bytes[..], Vec::new()).unwrap();
    assert_eq!(decoded.len(), 1);
}

#[test]
fn a_full_queue_or_stalled_flush_refuses_an_append_before_publication_and_changes_nothing() {
    let mut log = open(0, 100, 100);
    for at in 0..LIMITS.queue_blocks as u64 {
        log.append(at, &insert(at as usize, 8 * at)).unwrap();
        log.seal_cut();
    }
    assert_eq!(log.head(), 4);
    refused(&mut log, 5, &insert(9, 72), SuffixRefusal::Queue);
    let (lsn, first) = take(&mut log).map(|(lsn, bytes)| (lsn, *bytes)).unwrap();
    assert_eq!(lsn, 0);
    assert_eq!(take(&mut log), None, "one write is outstanding at a time");
    log.written(0);
    assert_eq!(log.durable(), 1);
    log.append(5, &insert(9, 72)).unwrap();
    // The oldest sealed block has waited past the stall bound: a store outage or a stalled device.
    refused(
        &mut log,
        LIMITS.oldest_ns + 2,
        &insert(10, 80),
        SuffixRefusal::Stalled,
    );
    let (lsn, bytes) = take(&mut log).map(|(lsn, bytes)| (lsn, *bytes)).unwrap();
    assert_eq!(lsn, 1);
    assert_ne!(bytes, first);
    log.failed(1);
    let (again, retried) = take(&mut log).map(|(lsn, bytes)| (lsn, *bytes)).unwrap();
    assert_eq!(
        (again, retried),
        (1, bytes),
        "a failed write is retried with the same bytes"
    );
}

const DUE_MARGIN: u64 = 3;

fn ends(log: &SuffixLog) -> [u64; 5] {
    let Suffix { certified, end, .. } = log.recorded();
    [log.head(), log.durable(), certified, end, log.capacity()]
}

fn within_the_margin_with_no_block_durable() -> SuffixLog {
    let limits = SuffixLimits {
        uncertified: 6,
        ..LIMITS
    };
    let mut log = opened((limits, 100), (0, 100), 0);
    for at in 0..3 {
        log.append(at, &insert(at as usize, 8 * at)).unwrap();
        log.seal_cut();
    }
    assert_eq!(
        ends(&log),
        [3, 0, 0, 100, 100],
        "premise: the head stands within the margin of the uncertified bound and no block is durable"
    );
    log
}

fn write_the_oldest_block(log: &mut SuffixLog) {
    let (lsn, _) = take(log).expect("the oldest sealed block");
    log.written(lsn);
    assert_eq!(
        ends(log),
        [3, 1, 0, 100, 100],
        "premise: the write moved the durable end and no other end"
    );
}

#[test]
fn certification_is_due_only_once_a_block_past_the_certified_end_is_durable() {
    let mut log = within_the_margin_with_no_block_durable();
    assert!(
        !log.certification_due(DUE_MARGIN),
        "no block past the certified end is durable, so a step could certify nothing"
    );
    write_the_oldest_block(&mut log);
    assert!(
        log.certification_due(DUE_MARGIN),
        "a block past the certified end is durable"
    );
}

#[test]
fn the_stamp_of_the_log_s_ends_moves_when_the_durable_end_alone_moves() {
    let mut log = within_the_margin_with_no_block_durable();
    let stamp = log.ends_stamp();
    write_the_oldest_block(&mut log);
    assert_ne!(log.ends_stamp(), stamp);
}

#[test]
fn an_acknowledged_record_in_the_open_block_bounds_the_stall_age() {
    let mut log = open(0, 100, 100);
    log.append(0, &insert(0, 0)).unwrap();
    refused(
        &mut log,
        LIMITS.oldest_ns + 1,
        &insert(1, 8),
        SuffixRefusal::Stalled,
    );
}

#[test]
fn the_head_refuses_at_the_reserved_end_capacity_and_tenure_bound_and_extends_only_to_the_capacity()
{
    let mut log = opened((LIMITS, 3), (2, 4), 2);
    log.append(0, &insert(0, 0)).unwrap();
    log.seal_cut();
    log.append(0, &insert(1, 8)).unwrap();
    log.seal_cut();
    assert_eq!(log.head(), 4);
    refused(&mut log, 0, &insert(2, 16), SuffixRefusal::Reserved);
    assert!(log.needs_extension(0));
    log.extend(10);
    assert_eq!(
        log.reserved(),
        5,
        "the reserved end is bounded by the capacity"
    );
    log.append(0, &insert(2, 16)).unwrap();
    log.seal_cut();
    refused(&mut log, 0, &insert(3, 24), SuffixRefusal::Exhausted);
    assert!(!log.needs_extension(0), "the capacity admits no more");
    // The widest record spans five blocks from an empty block, more than the four the queue holds, so it never fits.
    let mut wide_log = open(0, 100, 100);
    let wide_record = Record::Insert(wide(3, 24, crate::storage::geometry::EXTENT_LIMIT as usize));
    refused(&mut wide_log, 0, &wide_record, SuffixRefusal::Body);
    let mut limit = open(LSN_LIMIT, LSN_LIMIT + 5, 10);
    assert_eq!(limit.reserved(), LSN_LIMIT + 1);
    limit.append(0, &insert(0, 0)).unwrap();
    limit.seal_cut();
    refused(&mut limit, 0, &insert(1, 8), SuffixRefusal::Exhausted);
}

/// LSN-WITHIN-LIMIT: When the head equals `LSN_LIMIT`,
/// a five-block append returns `Exhausted` and preserves the log; a one-block append returns
/// `Ok(position(LSN_LIMIT, 0))`. An open at a start above `LSN_LIMIT` returns `false` and sets the head to that
/// start, even when adding the five-block record's offset of four to `start` would exceed `u64::MAX`. Each append
/// then returns `Closed` and preserves the log, and an open at `LSN_LIMIT` opens the same log.
#[test]
fn a_log_opens_at_the_lsn_limit_and_stays_closed_at_a_start_above_it() {
    let five = SuffixLimits {
        queue_blocks: 5,
        ..LIMITS
    };
    let mut log = opened((five, 5), (LSN_LIMIT, LSN_LIMIT + 1), LSN_LIMIT);
    assert!(log.is_open(), "the last LSN a journal issues opens the log");
    refused(&mut log, 0, &widest(), SuffixRefusal::Exhausted);
    let at = log.append(0, &insert(0, 0));
    assert_eq!(
        at.map(|at| (at, at >> LSN_SHIFT, at > LSN_LIMIT)),
        Ok((0xFFFF_FFFF_FFFE_0000, LSN_LIMIT, true)),
        "(the position the append at the limit returns, the LSN it names, whether its word lies above \
         `LSN_LIMIT`): a position packs its LSN above sixteen index bits, so the limit holds the LSN a \
         position names and not the position's word"
    );
    assert_eq!(log.seal_cut(), LSN_LIMIT + 1);
    refused(&mut log, 0, &widest(), SuffixRefusal::Exhausted);
    refused(&mut log, 0, &insert(1, 8), SuffixRefusal::Exhausted);
    let identity = (Crc32c::detect(), shard());
    for start in [LSN_LIMIT + 1, u64::MAX - 4, u64::MAX - 3, u64::MAX] {
        let mut log = SuffixLog::default();
        let above = Suffix {
            session: SESSION,
            start,
            certified: start,
            end: start.saturating_add(5),
        };
        assert!(
            !log.open(identity, (five, &layout(5)), above, start),
            "a start of {start:#x} lies above the last LSN a journal issues"
        );
        assert!(!log.is_open(), "{start:#x}");
        assert_eq!((log.head(), log.durable()), (start, start), "{start:#x}");
        refused(&mut log, 0, &widest(), SuffixRefusal::Closed);
        refused(&mut log, 0, &insert(0, 0), SuffixRefusal::Closed);
        let within = Suffix {
            session: SESSION,
            start: LSN_LIMIT,
            certified: LSN_LIMIT,
            end: LSN_LIMIT + 1,
        };
        assert!(
            log.open(identity, (five, &layout(5)), within, LSN_LIMIT),
            "{start:#x}: the refused open leaves the log unused"
        );
        assert_eq!(log.append(0, &insert(0, 0)), Ok(position(LSN_LIMIT, 0)));
    }
}

#[test]
fn a_successor_of_an_exhausted_predecessor_admits_mutations_after_its_first_settled_publish() {
    // The predecessor wrote LSNs 0..8 of an 8-block region, so the floor 0 leaves the successor at 8 no capacity.
    let mut log = opened((LIMITS, 8), (8, 12), 0);
    assert_eq!(log.reserved(), 8);
    refused(&mut log, 0, &insert(0, 0), SuffixRefusal::Capacity);
    // A settled publish whose cut is the successor's head raises the floor to 8.
    assert_eq!(log.seal_cut(), 8);
    log.covered(8);
    log.extend(12);
    assert_eq!(log.reserved(), 12);
    assert_eq!(log.append(0, &insert(0, 0)), Ok(position(8, 0)));
    // The capacity never passes the tenure's start plus the region, whatever the floor.
    log.covered(100);
    log.extend(100);
    assert_eq!(log.reserved(), 16);
}

/// A log with admission open over a 20-block region whose tenure starts at LSN `start` and is reserved to
/// `reserved`, with nothing durable past the start.
fn open_at(start: u64, reserved: u64) -> SuffixLog {
    let log = open(start, reserved, 20);
    assert!(log.is_open(), "premise: the log opens at {start}");
    assert_eq!(
        log.durable(),
        start,
        "premise: the prefix starts at the tenure's first LSN"
    );
    log
}

/// Appends the eviction of the resident of `slot` and returns the position the removed slot waits for.
fn removal(log: &mut SuffixLog, slot: usize) -> u64 {
    let resident = wide(slot, slot as u64, 1);
    log.append(0, &remove(&resident, Cause::Evict))
        .expect("premise: the log admits the removal")
}

/// While admission is open, a removed slot with no right left is refused while its block is appended, sealed and
/// submitted, and admitted once the block is written and the prefix has passed it. Two records of one block wait for
/// the same write, and so does a word that names the highest record index in that block. A REPLACE spanning blocks
/// holds its slot until its last block is durable. Each holds for a tenure starting at LSN 0 and at LSN 7, reserved
/// to the tenure's capacity, and at LSN 7 also reserved below it.
#[test]
fn a_removed_slot_returns_its_units_only_after_its_last_block_is_durable() {
    for (start, reserved) in [(0, 20), (7, 20), (7, 27)] {
        let mut log = open_at(start, reserved);
        let first = removal(&mut log, 0);
        let second = removal(&mut log, 1);
        assert_eq!(
            (first, second),
            (position(start, 0), position(start, 0)),
            "premise: both removals wait for the tenure's first block"
        );
        let held = |log: &SuffixLog| {
            [first, second, position(start, u16::MAX)]
                .map(|at| reusable(0, at, log.durable(), false))
        };
        assert_eq!(
            held(&log),
            [false; 3],
            "start {start}: an appended record's slot returned"
        );
        log.seal_cut();
        assert_eq!(
            held(&log),
            [false; 3],
            "start {start}: a sealed block's slot returned"
        );
        let (lsn, _) = take(&mut log).expect("premise: the sealed block is handed to its writer");
        assert_eq!(
            lsn, start,
            "premise: the block submitted is the removals' block"
        );
        assert_eq!(
            held(&log),
            [false; 3],
            "start {start}: a slot returned while its block's write was outstanding"
        );
        let before = log.durable();
        log.written(lsn);
        assert_eq!(
            (before, log.durable()),
            (start, start + 1),
            "premise: the write moves the prefix past the block"
        );
        assert_eq!(
            held(&log),
            [true; 3],
            "start {start}: a slot stayed held after its block was written"
        );
        // A REPLACE spanning blocks holds its slot until its last block is durable.
        let replace = Record::Replace {
            old: identity_of(&wide(0, 0, 1)),
            cause: Cause::Evict,
            new: wide(1, 8, 700),
        };
        let last = log.append(0, &replace).unwrap();
        assert!(
            last >> LSN_SHIFT > start + 1,
            "the record ends past its first block"
        );
        log.seal_cut();
        while let Some((lsn, _)) = take(&mut log) {
            assert!(!reusable(0, last, log.durable(), false));
            log.written(lsn);
        }
        assert!(reusable(0, last, log.durable(), false));
    }
}

/// With three removals in three consecutive blocks, at every prefix the writer reaches a slot is admitted exactly
/// when its block's LSN lies below the prefix: refused with the prefix below its block and at its block, admitted
/// with the prefix past it.
#[test]
fn a_slot_is_admitted_exactly_when_its_block_lies_below_the_prefix() {
    let start = 7;
    let mut log = open_at(start, start + 20);
    let waits: Vec<u64> = (0..3)
        .map(|slot| {
            let at = removal(&mut log, slot);
            log.seal_cut();
            at
        })
        .collect();
    let blocks: Vec<u64> = waits.iter().map(|at| at >> LSN_SHIFT).collect();
    assert_eq!(
        blocks,
        [start, start + 1, start + 2],
        "premise: one removal per block"
    );

    let mut seen = Vec::new();
    loop {
        let prefix = log.durable();
        let admitted: Vec<bool> = waits
            .iter()
            .map(|&at| reusable(0, at, prefix, false))
            .collect();
        seen.push((prefix, admitted));
        let Some((lsn, _)) = take(&mut log) else {
            break;
        };
        log.written(lsn);
    }

    let expected: Vec<(u64, Vec<bool>)> = (start..=start + 3)
        .map(|prefix| (prefix, blocks.iter().map(|&lsn| lsn < prefix).collect()))
        .collect();
    assert_eq!(
        seen, expected,
        "(prefix, admitted per slot) at each prefix the writer reached"
    );
}

/// A returned slot holds no right: a positive count refuses whatever the position, the prefix and admission say.
#[test]
fn any_right_left_refuses_the_return() {
    let mut log = open_at(7, 27);
    let durable = removal(&mut log, 0);
    log.seal_cut();
    let (lsn, _) = take(&mut log).expect("premise: the sealed block is handed to its writer");
    log.written(lsn);
    let waiting = removal(&mut log, 1);
    let prefix = log.durable();
    assert!(
        reusable(0, durable, prefix, false),
        "premise: at no right the durable removal's slot returns"
    );

    let mut returned = Vec::new();
    for refs in [1, 2, u64::MAX] {
        for at in [NO_RECORD, durable, waiting] {
            for closed in [false, true] {
                for prefix in [0, prefix, u64::MAX] {
                    if reusable(refs, at, prefix, closed) {
                        returned.push((refs, at, prefix, closed));
                    }
                }
            }
        }
    }
    assert!(
        returned.is_empty(),
        "(refs, position, prefix, closed) of each return with a right left: {returned:?}"
    );
}

/// At no right, a slot that waits on no block returns at any prefix, and once admission is closed every position
/// returns: one whose block is not written, the highest position, the reserved word and the parked markers. While
/// admission is open the reserved word is refused at every prefix, and the parked markers at every prefix a log can
/// reach, the highest being one past `LSN_LIMIT`.
#[test]
fn no_record_and_closed_admission_admit_and_reserved_words_wait_while_open() {
    let mut log = open_at(7, 27);
    let waiting = removal(&mut log, 0);
    let prefix = log.durable();
    assert!(
        !reusable(0, waiting, prefix, false),
        "premise: the removal's block is not durable"
    );
    let prefixes = [0, prefix, u64::MAX];

    let no_record: Vec<bool> = prefixes
        .iter()
        .map(|&prefix| reusable(0, NO_RECORD, prefix, false))
        .collect();
    assert_eq!(no_record, [true; 3], "a slot waiting on no block was held");

    let reserved = [UNSTAGED, PARKED_EPOCH[0], PARKED_EPOCH[1]];
    let last = position(LSN_LIMIT, u16::MAX);
    let mut held_closed = Vec::new();
    for at in [waiting, last, NO_RECORD].into_iter().chain(reserved) {
        for prefix in prefixes {
            if !reusable(0, at, prefix, true) {
                held_closed.push((at, prefix));
            }
        }
    }
    assert!(
        held_closed.is_empty(),
        "(position, prefix) of each slot held after admission closed: {held_closed:?}"
    );

    let mut returned_open = Vec::new();
    for at in reserved {
        for prefix in [0, prefix, LSN_LIMIT, LSN_LIMIT + 1] {
            if reusable(0, at, prefix, false) {
                returned_open.push((at, prefix));
            }
        }
    }
    assert!(
        returned_open.is_empty(),
        "(position, prefix) of each reserved word returned while admission was open: {returned_open:?}"
    );
    assert!(
        !reusable(0, UNSTAGED, u64::MAX, false),
        "the reserved word is refused at a prefix past its own LSN bits, so at every prefix while admission is open"
    );
}

#[test]
fn the_highest_position_keeps_its_lsn_and_its_index_below_every_reserved_word() {
    let highest = position(LSN_READ_LIMIT, u16::MAX);
    assert_eq!(highest, 0xFFFF_FFFF_FFFE_FFFF);
    assert_eq!(PARKED_EPOCH[1] - highest, 65_531);
    assert_eq!(
        (highest >> LSN_SHIFT, highest as u16),
        (0xFFFF_FFFF_FFFE, u16::MAX)
    );
    let past_32_bits = position(1 << 32, 7);
    assert_eq!(past_32_bits, 0x0001_0000_0000_0007);
    assert_eq!(
        (past_32_bits >> LSN_SHIFT, past_32_bits as u16),
        (1 << 32, 7)
    );
    let end = LSN_READ_LIMIT + 1;
    assert_eq!(
        [LSN_READ_LIMIT, end].map(|prefix| reusable(0, highest, prefix, false)),
        [false, true],
        "the highest position returns once the prefix passes its block"
    );
    let held =
        [UNSTAGED, PARKED_EPOCH[0], PARKED_EPOCH[1]].map(|word| reusable(0, word, end, false));
    assert_eq!(
        held, [false; 3],
        "a reserved word returned at the highest prefix while admission was open"
    );
}

/// A retirement recorded through `JournalHold::retire` leaves the suffix position in the slot's word, or `NO_RECORD`
/// when it waits on no block, whatever the word held before. Service then judges those words against the journal's
/// prefix word, which starts at zero and which the volume's tick raises to the log's durable prefix: the slot that
/// waits on no block returns at once, and the removed slot returns only after its block is written and the prefix
/// is published.
#[test]
fn a_retirement_leaves_its_position_in_the_slots_word_and_service_judges_it_against_the_prefix_word()
 {
    for start in [0, 7] {
        let mut log = open_at(start, start + 20);
        let waiting = removal(&mut log, 0);
        let positions = [0x55, 0x55].map(AtomicU64::new);
        let words = JournalWords::default();
        let mut hold = JournalHold {
            positions: &positions,
            words: &words,
        };
        hold.retire(0, Some(waiting), None);
        hold.retire(1, None, None);
        assert_eq!(
            (hold.position(0), hold.position(1)),
            (waiting, NO_RECORD),
            "start {start}: the words a retirement leaves"
        );
        let service = |hold: &JournalHold<'_>| {
            let prefix = words.prefix.load(Ordering::Acquire);
            [0, 1].map(|slot| reusable(0, hold.position(slot), prefix, false))
        };

        assert_eq!(
            service(&hold),
            [false, true],
            "start {start}: at the prefix word's initial zero"
        );
        words.prefix.store(log.durable(), Ordering::Release);
        assert_eq!(
            service(&hold),
            [false, true],
            "start {start}: at the prefix published before the block's write"
        );
        log.seal_cut();
        let (lsn, _) = take(&mut log).expect("premise: the sealed block is handed to its writer");
        log.written(lsn);
        assert_eq!(
            service(&hold),
            [false, true],
            "start {start}: before the tick published the written block"
        );
        words.prefix.store(log.durable(), Ordering::Release);
        assert_eq!(
            service(&hold),
            [true, true],
            "start {start}: at the prefix published after the block's write"
        );
        hold.release(0);
        assert_eq!(
            hold.position(0),
            NO_RECORD,
            "start {start}: a returned slot's word"
        );
    }
}

/// A log in steady state allocates nothing for records whose extents lie in ascending order: a written block's
/// payload serves a later open block, and each take encodes into the writer's own buffer. The first blocks
/// allocate what then circulates: two payloads, the spill buffer, the spare list and the two block queues.
#[test]
fn a_written_block_s_payload_serves_a_later_block_so_a_steady_log_allocates_nothing() {
    let limits = SuffixLimits {
        queue_blocks: 4,
        ..LIMITS
    };
    let mut log = opened((limits, 64), (0, 64), 0);
    let record = insert(1, 8);
    let mut unit = Box::new([0; UNIT_LEN]);
    let mut blocks = |log: &mut SuffixLog, count: u64| {
        let until = log.head() + count;
        while log.head() < until {
            log.append(0, &record).unwrap();
            if let Some(lsn) = log.take(&mut unit) {
                log.written(lsn);
            }
        }
    };
    blocks(&mut log, 4);
    let (allocated, freed) = (
        crate::instrument::allocations(),
        crate::instrument::deallocations(),
    );
    blocks(&mut log, 16);
    assert_eq!(log.durable(), 20, "every sealed block was written");
    assert_eq!(
        (
            crate::instrument::allocations(),
            crate::instrument::deallocations()
        ),
        (allocated, freed),
        "sixteen blocks of records allocated or freed"
    );
}

#[test]
fn an_append_whose_extents_need_the_overlap_sort_allocates_nothing_once_the_span_buffer_is_sized() {
    let mut log = open(0, 8, 16);
    let mut descending = wide(1, 8, 4);
    descending.extents.reverse();
    let record = Record::Insert(descending);
    log.append(0, &record).unwrap();
    let allocated = crate::instrument::allocations();
    log.append(0, &record).unwrap();
    assert_eq!(crate::instrument::allocations(), allocated);
}

#[test]
fn the_overlap_check_of_an_entry_reads_only_its_own_spans() {
    let mut log = open(0, 8, 16);
    let unordered = |starts: [u64; 3]| {
        let mut entry = wide(0, 0, 3);
        entry.extents = (starts.iter())
            .map(|&start| ExtentLocator::new(start, 2).unwrap().bits())
            .collect();
        Record::Insert(entry)
    };
    log.append(0, &unordered([40, 20, 0])).unwrap();
    refused(&mut log, 0, &unordered([40, 20, 21]), SuffixRefusal::Body);
    log.append(0, &unordered([41, 22, 2])).unwrap();
}

#[test]
fn the_flush_interval_seals_the_open_block() {
    let mut log = open(0, 10, 10);
    log.append(5, &insert(0, 0)).unwrap();
    log.flush_due(5 + u64::from(LIMITS.flush_ns) - 1);
    assert_eq!(take(&mut log), None);
    log.flush_due(5 + u64::from(LIMITS.flush_ns));
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
}

#[test]
fn a_later_record_leaves_the_open_block_s_flush_time_at_its_first_record() {
    const { assert!(LIMITS.flush_ns >= 2) };
    let mut log = open(0, 10, 10);
    log.append(5, &insert(0, 0)).unwrap();
    log.append(5 + u64::from(LIMITS.flush_ns) - 1, &insert(1, 8))
        .unwrap();
    log.flush_due(5 + u64::from(LIMITS.flush_ns));
    assert_eq!(
        (take(&mut log).map(|(lsn, _)| lsn), log.queued()),
        (Some(0), (1, 0)),
        "the block is sealed one interval behind its first record, with the record appended a nanosecond \
         ahead of that in it and no record left open"
    );
}

#[test]
fn the_flush_interval_seals_the_open_block_only_once_every_sealed_block_is_durable() {
    let mut log = open(0, 10, 10);
    let due = 5 + u64::from(LIMITS.flush_ns);
    log.append(5, &insert(0, 0)).unwrap();
    log.flush_due(due);
    log.append(5, &insert(1, 8)).unwrap();
    let aged = |log: &mut SuffixLog| {
        log.flush_due(due);
        log.head()
    };
    assert_eq!(aged(&mut log), 1, "block 0 waits for its write");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    assert_eq!(aged(&mut log), 1, "block 0's write is outstanding");
    log.failed(0);
    assert_eq!(aged(&mut log), 1, "block 0 waits for its second write");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    log.written(0);
    assert_eq!(aged(&mut log), 2, "block 0 is durable");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(1));
}

#[test]
fn a_hastened_log_seals_the_open_block_that_holds_the_removal_and_no_block_behind_a_durable_removal()
 {
    let mut log = open(0, 10, 10);
    log.hasten(0);
    log.append(5, &insert(0, 0)).unwrap();
    log.flush_due(6);
    assert_eq!(
        take(&mut log),
        None,
        "the block held no record as it was hastened"
    );
    let evicted = remove(&wide(1, 8, 1), Cause::Evict);
    let tail = log.append(5, &evicted).unwrap() + 1;
    log.hasten(tail >> LSN_SHIFT);
    log.ask();
    assert_eq!(log.due(), Some(5), "due at the block's first record");
    log.flush_due(6);
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    log.written(0);
    log.append(10, &insert(2, 16)).unwrap();
    log.hasten(tail >> LSN_SHIFT);
    assert_eq!(log.due(), Some(10 + u64::from(LIMITS.flush_ns)));
    log.flush_due(10 + u64::from(LIMITS.flush_ns) - 1);
    assert_eq!(take(&mut log), None, "the removal is durable");
    log.flush_due(10 + u64::from(LIMITS.flush_ns));
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(1));
}

#[test]
fn a_hastened_block_waits_for_the_sealed_block_ahead_of_it_and_takes_the_next_lsn() {
    let mut log = open(0, 10, 10);
    log.append(5, &insert(0, 0)).unwrap();
    log.flush_due(5 + u64::from(LIMITS.flush_ns));
    assert_eq!(log.head(), 1, "premise: block 0 is sealed and waits");
    let at = 6 + u64::from(LIMITS.flush_ns);
    let evicted = remove(&wide(1, 8, 1), Cause::Evict);
    let tail = log.append(at, &evicted).unwrap() + 1;
    log.hasten(tail >> LSN_SHIFT);
    log.flush_due(at + 1);
    assert_eq!(log.head(), 1, "block 0 waits for its write");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    log.flush_due(at + 1);
    assert_eq!(log.head(), 1, "block 0's write is outstanding");
    log.written(0);
    log.flush_due(at + 1);
    assert_eq!(log.head(), 2, "block 0 is durable");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(1));
}

#[test]
fn a_hastened_log_sends_a_sealed_block_that_holds_the_removal_ahead_of_its_run_s_wait() {
    let mut log = open(0, 10, 10);
    log.runs(4, 10 * u64::from(LIMITS.flush_ns));
    let evicted = remove(&wide(0, 0, 1), Cause::Evict);
    let tail = log.append(5, &evicted).unwrap() + 1;
    let sealed = 5 + u64::from(LIMITS.flush_ns);
    log.flush_due(sealed);
    assert_eq!(log.head(), 1, "premise: the block is sealed");
    assert!(
        !log.ready(sealed),
        "premise: one block of a run of four waits"
    );
    log.hasten(tail >> LSN_SHIFT);
    assert!(log.ready(sealed));
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
}

#[test]
fn a_record_that_does_not_fit_and_a_cut_each_seal_the_open_block_behind_a_sealed_block() {
    let mut log = open(0, 10, 10);
    log.append(5, &insert(0, 0)).unwrap();
    log.flush_due(5 + u64::from(LIMITS.flush_ns));
    assert_eq!(log.head(), 1, "premise: block 0 is sealed and waits");
    let mut slot = 1;
    while log.head() == 1 {
        log.append(5, &insert(slot, 8 * slot as u64)).unwrap();
        slot += 1;
    }
    assert_eq!(log.head(), 2, "the record that did not fit sealed block 1");
    assert_eq!(log.seal_cut(), 3, "the cut sealed block 2");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
}

/// The delta region of a volume: `J` units, each holding at most one block, with the write attempts that may still
/// land on them. A write issues an attempt; `land` applies the attempt's bytes, and a fence ends every attempt.
struct Region {
    blocks: u64,
    units: HashMap<u64, (u64, Box<[u8; UNIT_LEN]>)>,
    attempts: Vec<(u64, Box<[u8; UNIT_LEN]>)>,
    damaged: HashSet<u64>,
}

impl Region {
    fn land(&mut self, at: usize) {
        let (lsn, bytes) = self.attempts.remove(at);
        self.damaged.remove(&lsn);
        self.units.insert(lsn % self.blocks, (lsn, bytes));
    }

    /// Whether block `lsn` is on the medium and undamaged.
    fn holds(&self, lsn: u64) -> bool {
        self.units
            .get(&(lsn % self.blocks))
            .is_some_and(|(at, _)| *at == lsn)
            && !self.damaged.contains(&lsn)
    }

    fn read(&self, lsn: u64, bytes: &mut [u8; UNIT_LEN]) -> bool {
        *bytes = self
            .units
            .get(&(lsn % self.blocks))
            .map_or([0; UNIT_LEN], |(_, unit)| **unit);
        if self.damaged.contains(&lsn) {
            bytes[UNIT_LEN / 2] ^= 0xFF;
        }
        true
    }
}

/// The units and slots the simulated pool hands out; each new incarnation takes a fresh key and allocation word.
const UNITS: u64 = 6;

fn incarnation(unit: u64, serial: u64) -> CaptureEntry {
    let mut entry = wide(unit as usize, unit, 1);
    entry.key[8..16].copy_from_slice(&serial.to_le_bytes());
    entry.allocation = (unit << 32) | serial;
    entry.extents = vec![ExtentLocator::new(unit, 1).unwrap().bits()];
    entry
}

/// The removals and inserts a record makes.
pub(crate) fn effects(record: &Record) -> (Option<Identity>, Option<&CaptureEntry>) {
    match record {
        Record::Insert(entry) => (None, Some(entry)),
        Record::Remove { identity, .. } => (Some(*identity), None),
        Record::Replace { old, new, .. } => (Some(*old), Some(new)),
        Record::Move(_) | Record::Short { .. } => (None, None),
    }
}

/// An identity as a hash key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Id([u8; 32], u64, u64, u64);

fn id_of(id: Identity) -> Id {
    Id(id.key, id.allocation, id.session, id.version)
}

/// The ghost of one run: what was acknowledged and the blocks each record spans, from the LSNs the appender
/// returned, independent of the replay under test.
#[derive(Default)]
struct Ghost {
    ever: HashSet<Id>,
    removed: HashSet<Id>,
    /// The first and last blocks of each removal's record and of each insert's.
    removed_at: HashMap<Id, (u64, u64)>,
    inserted_at: HashMap<Id, (u64, u64)>,
}

/// Checks a recovery against the ghost and the medium alone: one owner per unit and slot (P6), no entry whose
/// removal is whole and undamaged on the medium (FRONTIER), no entry inserted behind a hole of its suffix (NO-SKIP),
/// only acknowledged entries, and every entry of `durable`, the state the last durable block or publish left,
/// recovered unless its removal is on the medium, a recovered entry took its unit or slot after its removal, or a
/// block of its suffix up to its insert's last block is not on the medium (`Retained`).
fn check(
    load: &SuffixLoad,
    (ghost, region): (&Ghost, &Region),
    (cut, chain): (u64, &[Suffix]),
    durable: &[CaptureEntry],
) -> Result<(), String> {
    let mut units = HashSet::new();
    let mut slots = HashSet::new();
    for entry in &load.entries {
        if !units.insert(entry.extents[0]) || !slots.insert(entry.slot()) {
            return Err(format!("two owners of unit or slot of {entry:?}"));
        }
    }
    let recovered: HashSet<Id> = load.entries.iter().map(|e| id_of(identity_of(e))).collect();
    // A removal is on the medium when every block of its record is: a record applies only when whole.
    let tombstoned = |&(first, last): &(u64, u64)| (first..=last).all(|at| region.holds(at));
    // Whether the blocks of `id`'s suffix from the replay's start through its insert's last block are all intact.
    let reaches = |id: &Id| {
        let Some(&(_, last)) = ghost.inserted_at.get(id).filter(|(first, _)| *first >= cut) else {
            return true;
        };
        let suffix = chain.iter().find(|s| (s.start..s.end).contains(&last));
        suffix.is_none_or(|s| (s.start.max(cut)..=last).all(|at| region.holds(at)))
    };
    for id in &recovered {
        if !ghost.ever.contains(id) {
            return Err(format!("{id:?} was never acknowledged"));
        }
        if ghost.removed_at.get(id).is_some_and(tombstoned) {
            return Err(format!(
                "{id:?} resurrected over its tombstone on the medium"
            ));
        }
        if !reaches(id) {
            return Err(format!("{id:?} applied behind a hole of its suffix"));
        }
    }
    if !load.report.withheld.is_empty() {
        return Err(format!(
            "withheld {:?} with no conflict within one level",
            load.report.withheld
        ));
    }
    for entry in durable {
        let id = id_of(identity_of(entry));
        let taken = load
            .entries
            .iter()
            .any(|other| other.extents[0] == entry.extents[0] || other.slot() == entry.slot());
        let removed = ghost.removed.contains(&id);
        let gone = removed && (ghost.removed_at.get(&id).is_some_and(tombstoned) || taken);
        if !recovered.contains(&id) && !gone && reaches(&id) {
            return Err(format!(
                "durable {id:?} lost with no fault naming it: {load:?}"
            ));
        }
        if !ghost.ever.contains(&id) {
            return Err(format!("{id:?} was never acknowledged"));
        }
    }
    Ok(())
}

/// The schedule states a run reached: recoveries with damage, dropped inserts, cross-level supersession, exclusions,
/// a cut above zero, and an entry whose removal's record has its last block on the medium and an earlier block
/// missing; records split across blocks; and handoffs before the tenure bound.
#[derive(Debug, Default, Clone, Copy)]
struct Reach {
    damage: usize,
    dropped: usize,
    superseded: usize,
    excluded: usize,
    cut: usize,
    partial: usize,
    split: usize,
    handoff: usize,
    unread: usize,
}

/// One seeded run of up to four tenures over one region; the error names the first broken property.
fn simulate(seed: u64, reach: &mut Reach) -> Result<(), String> {
    let mut rng = SplitMix64::new(seed);
    let blocks = 4 + rng.below(6);
    let mut region = Region {
        blocks,
        units: HashMap::new(),
        attempts: Vec::new(),
        damaged: HashSet::new(),
    };
    let mut ghost = Ghost::default();
    let (mut base, mut cut, mut chain) = (Vec::new(), 0u64, Vec::<Suffix>::new());
    let mut durable: Vec<CaptureEntry> = Vec::new();
    let mut serial = 0u64;
    for epoch in [2u64, 4, 6, 8] {
        let reader = (Crc32c::detect(), shard(), (3 << 32) | epoch);
        let loaded = replay(
            reader,
            (&layout(blocks), &super::delta_replay_tests::limits()),
            base.clone(),
            cut,
            &chain,
            |lsn, unit| region.read(lsn, unit),
        )
        .unwrap();
        check(&loaded, (&ghost, &region), (cut, &chain), &durable)
            .map_err(|e| format!("epoch {epoch}: {e}"))?;
        // The suffix-only replay and each checkpoint entry's patch fate compose the batch replay's entries; the ghost's
        // check runs first, so a planted defect it catches reports the ghost's property.
        let (live, _, patch, _) = super::delta_replay::patch(
            crate::storage::device::BlockWrite::Atomic,
            reader,
            (&layout(blocks), &super::delta_replay_tests::limits(), None),
            cut,
            &chain,
            |lsn, unit| region.read(lsn, unit),
        )
        .unwrap();
        let kept =
            (base.iter()).filter(|entry| patch.fate_of(entry) == super::delta_replay::Fate::Kept);
        if kept.cloned().chain(live).collect::<Vec<_>>() != loaded.entries {
            return Err(format!(
                "epoch {epoch}: the patch composition differs from the batch replay"
            ));
        }
        if !loaded.report.unread.is_empty() {
            return Err(format!("epoch {epoch}: unread {:?}", loaded.report.unread));
        }
        let faulted = |suffix: &Suffix| {
            let lsns = suffix.start.max(cut)..suffix.end.min(suffix.start + blocks);
            let hole = lsns.clone().find(|&lsn| !region.holds(lsn));
            hole.is_some_and(|hole| {
                hole < suffix.certified || lsns.clone().any(|lsn| lsn > hole && region.holds(lsn))
            })
        };
        if loaded.installable() == chain.iter().any(faulted) {
            return Err(format!(
                "epoch {epoch}: installable {} against the medium",
                loaded.installable()
            ));
        }
        // A suffix that another one follows takes no read at or above its certified end, so a failed read there
        // changes nothing of the load.
        let withheld = (chain.iter().enumerate())
            .flat_map(|(level, suffix)| {
                let closed = level + 1 < chain.len();
                (suffix.start.max(cut)..suffix.end.min(suffix.start + blocks))
                    .map(move |lsn| (lsn, closed && lsn >= suffix.certified))
            })
            .filter(|_| {
                let plant = PLANT.with(std::cell::Cell::get);
                matches!(plant, None | Some(Plant::HideUnread))
            });
        for (withheld, past) in withheld {
            let unread = replay(
                reader,
                (&layout(blocks), &super::delta_replay_tests::limits()),
                base.clone(),
                cut,
                &chain,
                |lsn, unit| lsn != withheld && region.read(lsn, unit),
            )
            .unwrap();
            let judged = match past {
                true => unread.report.unread.is_empty() && unread.entries == loaded.entries,
                false => !unread.installable() && unread.report.unread.contains(&withheld),
            };
            if !judged {
                return Err(format!(
                    "epoch {epoch}: with the read of LSN {withheld} failed the load is installable {} and \
                     lists unread {:?}",
                    unread.installable(),
                    unread.report.unread
                ));
            }
            reach.unread += usize::from(!past);
        }
        reach.damage += usize::from(!loaded.report.damage.is_empty());
        reach.dropped += usize::from(!loaded.report.dropped.is_empty());
        reach.superseded += usize::from(!loaded.report.superseded.is_empty());
        reach.excluded += usize::from(!loaded.report.excluded.is_empty());
        reach.cut += usize::from(cut > 0);
        reach.partial += usize::from(loaded.entries.iter().any(|entry| {
            let removal = ghost.removed_at.get(&id_of(identity_of(entry)));
            removal.is_some_and(|&(first, last)| {
                region.holds(last) && !(first..last).all(|at| region.holds(at))
            })
        }));
        if !loaded.installable() || chain.len() == crate::failover::records::MAX_CHAIN {
            return Ok(());
        }
        // The recovery certifies each predecessor suffix through the blocks it read whole.
        for suffix in &mut chain {
            let whole = (suffix.start.max(cut)..suffix.end).find(|&lsn| !region.holds(lsn));
            suffix.certified = suffix.certified.max(whole.unwrap_or(suffix.end));
        }
        let session = (3 << 32) | epoch;
        let start = chain.last().map_or(cut, |last| last.end);
        let floor = chain.first().map_or(start, |first| first.start.max(cut));
        let mut log = SuffixLog::default();
        let mut own = Suffix {
            session,
            start,
            certified: start,
            end: start + 1 + rng.below(4),
        };
        log.open(
            (Crc32c::detect(), shard()),
            (LIMITS, &layout(blocks)),
            own,
            floor,
        );
        own.end = log.reserved().max(start + 1);
        chain.push(own);
        let mut live = loaded.entries.clone();
        durable = live.clone();
        // The step and live state each sealed block's write makes durable, and units held until a tombstone's block is
        // durable.
        let mut after: HashMap<u64, (u64, Vec<CaptureEntry>)> = HashMap::new();
        // The step whose state `durable` holds; a block sealed before a publish leaves the publish's state.
        let mut durable_at = 0;
        let mut held: HashMap<u64, u64> = HashMap::new();
        for step in 0..(5 + rng.below(25)) {
            let now = step * 10_000_000;
            // The owner hands off to a new tenure before the head reaches the per-tenure bound `start + J`, so no
            // append refuses `Exhausted`.
            if log.head() + 2 >= start + blocks {
                reach.handoff += 1;
                break;
            }
            let owned: HashSet<u64> = live.iter().map(|e| e.extents[0]).collect();
            let free: Vec<u64> = (0..UNITS)
                .filter(|u| {
                    !owned.contains(&ExtentLocator::new(*u, 1).unwrap().bits())
                        && !held.contains_key(u)
                })
                .collect();
            let record = match rng.below(12) {
                0..=4 if !free.is_empty() => {
                    serial += 1;
                    let mut new = incarnation(free[rng.below(free.len() as u64) as usize], serial);
                    new.session = session;
                    if rng.below(6) == 0 {
                        // A record wider than a block, split across two: its first extent is its pool unit and the
                        // rest lie in a range of its own.
                        let own = (1..600)
                            .map(|at| ExtentLocator::new((serial << 10) + at, 1).unwrap().bits());
                        new.extents.extend(own);
                    }
                    match live.iter().position(|_| rng.below(3) == 0) {
                        Some(at) => Record::Replace {
                            old: identity_of(&live[at]),
                            cause: Cause::Evict,
                            new,
                        },
                        None => Record::Insert(new),
                    }
                }
                5..=6 if !live.is_empty() => {
                    remove(&live[rng.below(live.len() as u64) as usize], Cause::Evict)
                }
                7 | 8 => {
                    let head = log.head();
                    if log.seal_cut() > head {
                        after.insert(head, (step, live.clone()));
                    }
                    if let Some((lsn, bytes)) = take(&mut log) {
                        region.attempts.push((lsn, Box::new(*bytes)));
                        if rng.below(3) > 0 {
                            region.land(region.attempts.len() - 1);
                            log.written(lsn);
                            held.retain(|_, at| *at > lsn);
                            if after[&lsn].0 >= durable_at {
                                (durable_at, durable) = after[&lsn].clone();
                            }
                        } else {
                            log.failed(lsn);
                        }
                    }
                    continue;
                }
                9 => {
                    // A settled publish: the checkpoint is the live state and the cut the sealed head.
                    let head = log.head();
                    cut = log.seal_cut();
                    if cut > head {
                        after.insert(head, (step, live.clone()));
                    }
                    base = live.clone();
                    (durable_at, durable) = (step, live.clone());
                    chain.retain(|suffix| suffix.end > cut);
                    // A cut at the tenure's reserved end drops its suffix; the tenure continues it from that end.
                    if chain.last().is_none_or(|last| last.session != session) {
                        chain.push(Suffix {
                            session,
                            start: cut,
                            certified: cut,
                            end: cut,
                        });
                    }
                    let floor = chain.first().map_or(cut, |first| first.start.max(cut));
                    log.covered(floor);
                    continue;
                }
                10 => {
                    if log.needs_extension(1) {
                        log.extend(log.reserved() + 2);
                        chain.last_mut().unwrap().end = log.reserved();
                    }
                    chain.last_mut().unwrap().certified = log.durable();
                    continue;
                }
                _ => {
                    // Damage to a block on the medium below its suffix's certified end, a block holding a removal
                    // when one qualifies.
                    let mut certified: Vec<u64> = region
                        .units
                        .values()
                        .map(|(lsn, _)| *lsn)
                        .filter(|lsn| chain.iter().any(|s| (s.start..s.certified).contains(lsn)))
                        .collect();
                    certified.sort_unstable();
                    let removals: HashSet<u64> =
                        ghost.removed_at.values().map(|&(_, last)| last).collect();
                    if certified.iter().any(|lsn| removals.contains(lsn)) {
                        certified.retain(|lsn| removals.contains(lsn));
                    }
                    if let Some(&lsn) =
                        certified.get(rng.below(certified.len().max(1) as u64) as usize)
                    {
                        region.damaged.insert(lsn);
                    }
                    continue;
                }
            };
            let head = log.head();
            let appended = log.append(now, &record);
            assert_ne!(
                appended,
                Err(SuffixRefusal::Exhausted),
                "the handoff precedes the bound"
            );
            // Blocks the append sealed hold earlier records and the first part of this one, so their writes make
            // durable the state before it.
            for lsn in head..log.head() {
                after.insert(lsn, (step, live.clone()));
            }
            reach.split += usize::from(log.head() > head);
            if let Ok(position) = appended {
                let last = position >> LSN_SHIFT;
                let (removed, inserted) = effects(&record);
                if let Some(id) = removed {
                    let unit = live.iter().find(|e| identity_of(e) == id).unwrap().extents[0];
                    live.retain(|e| identity_of(e) != id);
                    held.insert(ExtentLocator::from_bits(unit).start_unit(), last);
                    ghost.removed.insert(id_of(id));
                    ghost.removed_at.insert(id_of(id), (head, last));
                }
                if let Some(entry) = inserted {
                    live.push(entry.clone());
                    ghost.ever.insert(id_of(identity_of(entry)));
                    ghost
                        .inserted_at
                        .insert(id_of(identity_of(entry)), (head, last));
                }
            }
        }
        // Host loss: the outstanding attempt may land; the successor's fence ends it.
        if !region.attempts.is_empty() && rng.below(2) == 0 {
            region.land(0);
        }
        region.attempts.clear();
    }
    Ok(())
}

fn planted_runs(plant: Option<Plant>) -> (Vec<(u64, String)>, Reach) {
    PLANT.with(|cell| cell.set(plant));
    let mut reach = Reach::default();
    let failures = (0..1000)
        .filter_map(|seed| simulate(seed, &mut reach).err().map(|e| (seed, e)))
        .collect();
    PLANT.with(|cell| cell.set(None));
    (failures, reach)
}

/// Seed 1068 splits a REPLACE across blocks 5 and 6 and damages block 5 below the certified end. The record is not
/// whole, so the replay keeps the old entry, and the ghost must not count that entry's tombstone as on the medium.
/// The reach shows that a recovery of this schedule returns an entry under such a record.
#[test]
fn a_split_replace_whose_first_block_is_damaged_keeps_its_old_entry_at_seed_1068() {
    let mut reach = Reach::default();
    assert_eq!(simulate(1068, &mut reach), Ok(()));
    assert!(
        reach.partial > 0,
        "seed 1068 recovers an entry whose removal's record is on the medium in part: {reach:?}"
    );
}

#[test]
fn a_b_c_chain_replays_each_tenures_suffix_in_ancestry_order_under_random_schedules() {
    let (failures, reach) = planted_runs(None);
    assert!(failures.is_empty(), "{:?}", failures.first());
    let Reach {
        damage,
        dropped,
        superseded,
        excluded,
        cut,
        // These seeds reach no such recovery; the seeded test above asserts one.
        partial: _,
        split,
        handoff,
        unread,
    } = reach;
    assert!(
        [
            damage, dropped, superseded, excluded, cut, split, handoff, unread
        ]
        .iter()
        .all(|&n| n >= 3),
        "the schedules reach damage, dropped inserts, supersession, exclusion, a cut, split records, handoffs and \
         loads with a failed read: {reach:?}"
    );
    // Negative controls: each planted defect fails a seed at the check it breaks.
    let broke = |failures: &[(u64, String)], check: &str| {
        failures.iter().any(|(_, error)| error.contains(check))
    };
    let (skipped, _) = planted_runs(Some(Plant::SkipHoles));
    assert!(
        broke(&skipped, "applied behind a hole of its suffix"),
        "SkipHoles breaks NO-SKIP"
    );
    let (unexcluded, _) = planted_runs(Some(Plant::NoExclusion));
    assert!(
        broke(&unexcluded, "resurrected over its tombstone"),
        "NoExclusion breaks FRONTIER"
    );
    let (overdropped, _) = planted_runs(Some(Plant::DropIntact));
    assert!(
        broke(&overdropped, "lost with no fault naming it"),
        "DropIntact breaks fault-local loss"
    );
    let (hidden, _) = planted_runs(Some(Plant::HideUnread));
    let held_unlisted = "failed the load is installable false and lists unread []";
    assert!(
        broke(&hidden, held_unlisted),
        "HideUnread breaks the unread list of a load that a failed read holds"
    );
}

/// An append whose last block would lie `uncertified` blocks past the certified end refuses before its
/// acknowledgment with nothing changed, after the reserved end and before the queue; a certify raises the end only
/// up to the durable prefix, so a certify before the write certifies nothing, the write and the store's certify
/// after it together clear the backlog, and a durable prefix alone does not.
#[test]
fn the_uncertified_backlog_refuses_before_acknowledgment_and_a_certify_clears_it() {
    let limits = SuffixLimits {
        uncertified: 2,
        queue_blocks: 8,
        ..LIMITS
    };
    let mut log = opened((limits, 20), (4, 20), 4);
    assert_eq!(log.recorded().certified, 4);
    for lsn in 4..6 {
        assert_eq!(log.append(0, &insert(0, lsn)), Ok(position(lsn, 0)));
        log.seal_cut();
    }
    refused(&mut log, 0, &insert(0, 6), SuffixRefusal::Uncertified);
    log.certified(6);
    let (lsn, _) = take(&mut log).unwrap();
    log.written(lsn);
    assert_eq!(log.durable(), 5);
    assert_eq!(
        log.recorded().certified,
        4,
        "a certify before the write and a durable prefix alone certify nothing"
    );
    refused(&mut log, 0, &insert(0, 6), SuffixRefusal::Uncertified);
    log.certified(9);
    assert_eq!(
        log.recorded().certified,
        5,
        "a certified end never passes the durable prefix"
    );
    assert_eq!(log.append(0, &insert(0, 6)), Ok(position(6, 0)));
    assert_eq!(log.seal_cut(), 7);
    refused(&mut log, 0, &insert(0, 7), SuffixRefusal::Uncertified);
    // Reserved precedes the uncertified bound: at the reserved end the reserved refusal names the cure.
    let mut tight = opened((limits, 20), (4, 6), 4);
    tight.append(0, &insert(0, 4)).unwrap();
    tight.seal_cut();
    tight.append(0, &insert(0, 5)).unwrap();
    tight.seal_cut();
    refused(&mut tight, 0, &insert(0, 6), SuffixRefusal::Reserved);
    // A limit of no uncertified block leaves the log closed.
    let closed = opened(
        (
            SuffixLimits {
                uncertified: 0,
                ..LIMITS
            },
            20,
        ),
        (4, 20),
        4,
    );
    assert!(!closed.is_open());
}

/// The first LSN of the tenure the certify tests open.
const BACKLOG_START: u64 = 4;

/// An open log of a 20-block region with an uncertified bound of two blocks, whose blocks `BACKLOG_START` and
/// `BACKLOG_START + 1` each hold one record and are sealed and unwritten: the durable prefix and the certified end
/// stand at `BACKLOG_START` and the head two blocks above them, so the next append is refused `Uncertified`.
fn backlogged() -> SuffixLog {
    let limits = SuffixLimits {
        uncertified: 2,
        queue_blocks: 8,
        ..LIMITS
    };
    let mut log = opened((limits, 20), (BACKLOG_START, 20), BACKLOG_START);
    for lsn in BACKLOG_START..BACKLOG_START + 2 {
        assert_eq!(log.append(0, &insert(0, lsn)), Ok(position(lsn, 0)));
        assert_eq!(log.seal_cut(), lsn + 1);
    }
    assert_eq!(
        (log.durable(), log.recorded().certified, log.head()),
        (BACKLOG_START, BACKLOG_START, BACKLOG_START + 2)
    );
    log
}

/// Appends a record at the head and asserts that the uncertified bound refuses it with the whole log unchanged.
fn refused_uncertified(log: &mut SuffixLog) {
    let head = log.head();
    refused(log, 0, &insert(0, head), SuffixRefusal::Uncertified);
}

/// Hands the next waiting block to its writer and takes its persisted write.
pub(super) fn write_next(log: &mut SuffixLog) -> u64 {
    let (lsn, _) = take(log).expect("a sealed block waits");
    log.written(lsn);
    lsn
}

/// With no block written, a certify at the head, at one block above the durable prefix and at `u64::MAX` each
/// leave the certified end at the durable prefix, and the refused append stays refused.
#[test]
fn a_certify_above_the_durable_prefix_stops_at_the_durable_prefix() {
    let mut log = backlogged();
    refused_uncertified(&mut log);
    for end in [log.head(), BACKLOG_START + 1, u64::MAX] {
        log.certified(end);
        assert_eq!(
            log.recorded().certified,
            BACKLOG_START,
            "a certify at {end} stops at the durable prefix {BACKLOG_START}"
        );
        assert_eq!(log.durable(), BACKLOG_START);
        refused_uncertified(&mut log);
    }
}

/// Once the certified end stands at the durable prefix, a certify at or below it leaves the whole log unchanged.
#[test]
fn a_certify_with_a_lower_end_changes_nothing() {
    let mut log = backlogged();
    assert_eq!(write_next(&mut log), BACKLOG_START);
    log.certified(u64::MAX);
    assert_eq!(log.recorded().certified, BACKLOG_START + 1);
    let before = format!("{log:?}");
    for end in [BACKLOG_START + 1, BACKLOG_START, 0] {
        log.certified(end);
        assert_eq!(
            format!("{log:?}"),
            before,
            "a certify at {end} changes nothing"
        );
    }
}

/// With both waiting blocks written the durable prefix is `BACKLOG_START + 2`, and a certify at
/// `BACKLOG_START + 1` raises the certified end to `BACKLOG_START + 1`, which admits exactly one more block.
#[test]
fn a_certify_below_the_durable_prefix_stops_at_its_end() {
    let mut log = backlogged();
    let head = log.head();
    assert_eq!(write_next(&mut log), BACKLOG_START);
    assert_eq!(write_next(&mut log), BACKLOG_START + 1);
    assert_eq!(log.durable(), BACKLOG_START + 2);
    log.certified(BACKLOG_START + 1);
    assert_eq!(
        log.recorded().certified,
        BACKLOG_START + 1,
        "a certify at {} stops there, below the durable prefix {}",
        BACKLOG_START + 1,
        BACKLOG_START + 2
    );
    // The bound of two blocks above the certified end admits exactly one more block.
    assert_eq!(log.append(0, &insert(0, head)), Ok(position(head, 0)));
    assert_eq!(log.seal_cut(), head + 1);
    refused_uncertified(&mut log);
}

/// The handoff is due once the head lies within the margin of the tenure's `start + J`, the bound only a new
/// tenure clears, and never against the reserved end or the capacity; a closed log signals nothing.
#[test]
fn handoff_is_due_within_margin_of_start_plus_j() {
    let limits = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((limits, 8), (3, 6), 3);
    assert!(!log.handoff_due(2), "head 3, bound 11");
    assert!(
        !log.handoff_due(3),
        "the reserved end 6 is within the margin, the bound 11 is not"
    );
    assert!(
        log.needs_extension(3),
        "the reserved end is near, the bound is not"
    );
    log.extend(11);
    for lsn in 3..9 {
        log.append(0, &insert(0, lsn)).unwrap();
        log.seal_cut();
    }
    assert_eq!(log.head(), 9);
    assert!(!log.handoff_due(1), "9 + 1 < 11");
    assert!(log.handoff_due(2), "9 + 2 reaches 3 + 8");
    log.close();
    assert!(!log.handoff_due(8), "a closed log signals no handoff");
    assert!(!SuffixLog::default().handoff_due(u64::MAX));
}

/// The writer's view: a sealed block is pending until taken, idle holds only with no record, and LSN `L` lies at
/// prefix unit `9 + K·S + L mod J`; a never-opened log names no unit.
#[test]
fn a_sealed_block_is_pending_until_taken_at_its_prefix_unit() {
    let mut log = open(3, 20, 5);
    assert!(log.idle() && !log.pending());
    log.append(0, &insert(0, 3)).unwrap();
    assert!(
        !log.idle() && !log.pending(),
        "the open block is not sealed"
    );
    log.seal_cut();
    assert!(log.pending());
    let (lsn, _) = take(&mut log).unwrap();
    assert!(!log.pending() && !log.idle(), "the write is outstanding");
    let first = crate::failover::records::FIRST_SLOT_UNIT;
    assert_eq!(log.unit(lsn), Some(first + 3));
    assert_eq!(
        log.unit(7),
        Some(first + 2),
        "LSN 7 reuses the unit of LSN 2"
    );
    log.written(lsn);
    assert!(log.idle());
    assert_eq!(SuffixLog::default().unit(0), None);
}

/// Once the reserved end reached a capacity the settled floor holds below `start + J`, the publication
/// signal rises within the margin of it while the handoff signal stays down.
#[test]
fn a_capacity_below_the_tenure_bound_raises_the_publication_signal() {
    let limits = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((limits, 8), (5, 6), 2);
    assert_eq!(log.capacity(), 10, "min(floor 2, start 5) + J 8");
    log.extend(10);
    assert!(!log.publication_due(1));
    for lsn in 5..9 {
        log.append(0, &insert(0, lsn)).unwrap();
        log.seal_cut();
    }
    assert!(
        log.publication_due(1),
        "head 9 within one block of capacity 10"
    );
    assert!(!log.handoff_due(1), "start + J is 13");
    assert!(
        log.publication_due(2) && !log.handoff_due(2),
        "capacity 10 lies three blocks below the bound 13"
    );
    assert!(
        log.publication_due(3) && log.handoff_due(3),
        "capacity 10 lies within three blocks of the bound 13"
    );
    log.covered(5);
    assert!(
        !log.publication_due(1),
        "a settled floor at the start raises the capacity to the bound"
    );
    assert!(!log.handoff_due(3), "head 9, bound 13");
}

/// A record spanning more blocks than the uncertified bound can never be admitted, so it refuses
/// `Body`, not the retryable `Uncertified`.
#[test]
fn a_record_wider_than_the_uncertified_bound_never_fits() {
    let limits = SuffixLimits {
        queue_blocks: 8,
        uncertified: 2,
        ..LIMITS
    };
    let mut log = opened((limits, 20), (0, 20), 0);
    refused(&mut log, 0, &widest(), SuffixRefusal::Body);
    assert!(
        log.append(0, &insert(0, 0)).is_ok(),
        "a one-block record fits"
    );
}

/// The backlog counts the blocks not yet durable, the open block included, of the queue bound, and ages from the
/// first record of the oldest of them, the front sealed block before a later one; a durable prefix leaves the count
/// and moves the age to the next block, and a log whose every block is durable reads age 0 without a clock sample.
/// A failed sample loses only the age. A closed log reads none.
#[test]
fn the_backlog_counts_blocks_not_yet_durable_and_ages_from_the_oldest() {
    let at = |now: u64| move || Some(now);
    let unsampled = || -> Option<u64> { panic!("an idle log samples no clock") };
    assert_eq!(SuffixLog::default().backlog(unsampled), None);
    let mut log = open(0, 100, 100);
    let queue = LIMITS.queue_blocks as u64;
    let backlog = |blocks, age_ns| {
        Some(super::suffix::SuffixBacklog {
            blocks,
            limit: queue,
            age_ns,
        })
    };
    assert_eq!(log.backlog(unsampled), backlog(0, Some(0)), "an idle log");
    log.append(10, &insert(0, 0)).unwrap();
    assert_eq!(log.backlog(at(25)), backlog(1, Some(15)), "the open block");
    assert_eq!(
        log.backlog(|| None),
        backlog(1, None),
        "a failed sample keeps the count"
    );
    assert_eq!(
        log.backlog(at(9)),
        backlog(1, None),
        "a sample before the block's first record keeps the count"
    );
    assert_eq!(log.backlog(at(10)), backlog(1, Some(0)));
    log.seal_cut();
    log.append(40, &insert(1, 8)).unwrap();
    assert_eq!(log.backlog(at(50)), backlog(2, Some(40)));
    log.seal_cut();
    assert_eq!(
        log.backlog(at(50)),
        backlog(2, Some(40)),
        "two sealed blocks age from the front one"
    );
    let (lsn, _) = take(&mut log).unwrap();
    log.written(lsn);
    assert_eq!(
        log.backlog(at(50)),
        backlog(1, Some(10)),
        "the durable block leaves the backlog"
    );
    let (lsn, _) = take(&mut log).unwrap();
    log.written(lsn);
    assert_eq!(
        log.backlog(unsampled),
        backlog(0, Some(0)),
        "every block durable"
    );
}

fn sealed_log(reserved: u64) -> SuffixLog {
    sealed_under(LIMITS, reserved)
}

fn sealed_under(limits: SuffixLimits, reserved: u64) -> SuffixLog {
    let mut log = SuffixLog::default();
    log.seals(BlockWrite::Sealed);
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: reserved,
    };
    let identity = (Crc32c::detect(), shard());
    assert!(log.open(identity, (limits, &layout(8)), suffix, 0));
    log
}

#[test]
fn a_sealed_log_keeps_its_verdict_across_a_close_and_a_retry_encodes_the_same_bytes() {
    let mut log = sealed_log(4);
    log.append(0, &insert(0, 0)).unwrap();
    log.seal_cut();
    let (lsn, first) = take(&mut log).expect("the sealed block");
    let expected = block(lsn);
    let verifies = |write, unit: &[u8]| {
        super::delta::verifies(Crc32c::detect(), write, expected, SESSION, unit)
    };
    assert!(verifies(BlockWrite::Sealed, &first[..]));
    assert!(!verifies(BlockWrite::Atomic, &first[..]));
    log.failed(lsn);
    log.close();
    log.seals(BlockWrite::Atomic);
    assert_eq!(log.block_write(), BlockWrite::Sealed);
    let (again, retry) = take(&mut log).expect("the block stays queued");
    assert_eq!(again, lsn);
    assert!(retry == first, "the retry encodes the same bytes");
    log.written(lsn);
    log.seals(BlockWrite::Atomic);
    assert_eq!(log.block_write(), BlockWrite::Sealed);
}

#[test]
fn a_record_that_fills_one_atomic_block_spans_two_sealed_blocks_and_is_admitted_by_the_reserved_end()
 {
    let bodies = |extents: usize| {
        let record = Record::Insert(wide(0, 0, extents));
        let len = record.body().unwrap().1.len();
        let mut atomic = opened((LIMITS, 8), (0, 1), 0);
        let mut sealed = sealed_log(1);
        (len, atomic.append(0, &record), sealed.append(0, &record))
    };
    let admitted: Vec<_> = (460..=490).map(bodies).collect();
    let fits = |len: usize, room: usize| len <= room - 26;
    for (len, atomic, sealed) in &admitted {
        assert_eq!(atomic.is_ok(), fits(*len, 3980), "{len}: {atomic:?}");
        assert_eq!(sealed.is_ok(), fits(*len, 3868), "{len}: {sealed:?}");
    }
    let split = |ok: bool, sealed_ok: bool| {
        (admitted.iter())
            .any(|(_, atomic, sealed)| atomic.is_ok() == ok && sealed.is_ok() == sealed_ok)
    };
    assert!(
        split(true, true) && split(true, false) && split(false, false),
        "{admitted:?}"
    );
    let mut wide_sealed = sealed_log(2);
    let (len, _, refused) = admitted.iter().find(|row| row.2.is_err()).unwrap();
    assert_eq!(*refused, Err(SuffixRefusal::Reserved), "{len}");
    let record = Record::Insert(wide(0, 0, 480));
    wide_sealed.append(0, &record).unwrap();
    wide_sealed.seal_cut();
    assert_eq!(wide_sealed.head(), 2, "the record spans two sealed blocks");
}

#[test]
fn a_record_one_atomic_block_holds_is_refused_body_by_a_sealed_log_whose_queue_holds_one_block() {
    let limits = SuffixLimits {
        queue_blocks: 1,
        ..LIMITS
    };
    let record = Record::Insert(wide(0, 0, 472));
    assert_eq!(record.body().unwrap().1.len(), 3848);
    let mut atomic = opened((limits, 8), (0, 2), 0);
    assert_eq!(atomic.append(0, &record), Ok(position(0, 0)));
    let mut sealed = sealed_under(limits, 2);
    refused(&mut sealed, 0, &record, SuffixRefusal::Body);
    let mut behind = sealed_under(LIMITS, 4);
    behind.append(0, &insert(0, 0)).unwrap();
    behind.seal_cut();
    assert_eq!(behind.append(0, &record), Ok(position(2, 0)));
}

#[test]
fn forty_one_small_records_fill_one_atomic_block_and_two_sealed_blocks_and_a_one_block_queue_refuses_only_the_sealed_log()
 {
    let records: Vec<_> = (0..41).map(|slot| insert(slot, 2 * slot as u64)).collect();
    assert_eq!(records[0].body().unwrap().1.len(), 80);
    let roomy = SuffixLimits {
        queue_blocks: 2,
        ..LIMITS
    };
    let mut atomic = opened((roomy, 8), (0, 4), 0);
    let mut sealed = sealed_under(roomy, 4);
    for record in &records {
        atomic.append(0, record).unwrap();
        sealed.append(0, record).unwrap();
    }
    assert_eq!(atomic.seal_cut(), 1, "41 records fill one atomic block");
    assert_eq!(
        sealed.seal_cut(),
        2,
        "the 41st record opens a second sealed block"
    );
    let tight = SuffixLimits {
        queue_blocks: 1,
        ..LIMITS
    };
    let mut atomic = opened((tight, 8), (0, 4), 0);
    let mut sealed = sealed_under(tight, 4);
    for record in &records[..40] {
        atomic.append(0, record).unwrap();
        sealed.append(0, record).unwrap();
    }
    assert_eq!(atomic.append(0, &records[40]), Ok(position(0, 0)));
    refused(&mut sealed, 0, &records[40], SuffixRefusal::Queue);
}

/// A replay from the floor reads no block below it, so a log opens only at a suffix that starts at or above the
/// floor it is given; below it the log is placed with admission closed. An open requires the log, and a log placed
/// below its floor keeps the requirement it had: required when it was, and unrequired otherwise.
#[test]
fn a_log_whose_suffix_starts_below_its_floor_is_placed_with_admission_closed() {
    let crc = (Crc32c::detect(), shard());
    let own = Suffix {
        session: SESSION,
        start: 7,
        certified: 7,
        end: 17,
    };
    let rows = [(8, false), (7, true), (6, true)];
    for ((floor, opens), (required, held)) in rows.into_iter().flat_map(|row| {
        [
            (row, (false, false)),
            (row, (true, false)),
            (row, (false, true)),
        ]
    }) {
        let case = format!("floor {floor}, required {required}, held {held}");
        let mut log = SuffixLog::default();
        if required {
            log.require();
        }
        if held {
            log.hold(true);
        }
        let opened = log.open(crc, (LIMITS, &layout(10)), own, floor);
        assert_eq!((opened, log.is_open()), (opens, opens), "{case}");
        assert_eq!(log.required(), opens || required || held, "{case}");
        log.hold(false);
        assert_eq!(log.required(), opens || required, "{case}: after release");
        let appended = log.append(0, &insert(0, 0));
        if opens {
            assert!(appended.is_ok(), "{case}: {appended:?}");
        } else {
            assert_eq!(appended, Err(SuffixRefusal::Closed), "{case}");
            assert_eq!((log.head(), log.durable()), (7, 7), "{case}");
            let at_floor = Suffix {
                start: floor,
                certified: floor,
                ..own
            };
            assert!(
                log.open(crc, (LIMITS, &layout(10)), at_floor, floor),
                "{case}: retry"
            );
            assert!(log.is_open(), "{case}: retry");
            assert_eq!(log.recorded(), at_floor, "{case}: retry");
            assert_eq!(
                (log.head(), log.durable(), log.append(0, &insert(0, 0))),
                (floor, floor, Ok(position(floor, 0))),
                "{case}: retry"
            );
        }
    }
}

#[test]
fn an_open_log_is_empty_from_its_head_while_its_open_block_holds_no_record() {
    let mut log = open(10, 20, 20);
    assert_eq!(log.blocks_from(10), Some(0), "a log with no record");
    assert_eq!((log.blocks_from(9), log.blocks_from(11)), (Some(1), None));
    log.append(0, &insert(0, 0)).unwrap();
    assert_eq!(log.blocks_from(10), Some(1), "the open block's record");
    let cut = log.seal_cut();
    assert_eq!(cut, 11);
    assert_eq!(log.blocks_from(cut), Some(0), "block 10 holds the record");
    assert_eq!(log.blocks_from(10), Some(1));
    assert_eq!(write_next(&mut log), 10);
    assert_eq!(log.blocks_from(cut), Some(0), "the write moves no record");
    log.append(1, &insert(1, 8)).unwrap();
    assert_eq!(log.blocks_from(cut), Some(1), "a record at the cut");
    assert_eq!(
        log.blocks_from(10),
        Some(2),
        "the sealed block 10 and the open block 11"
    );
    log.close();
    assert_eq!(log.blocks_from(log.head()), None, "a closed log");
    assert_eq!(
        SuffixLog::default().blocks_from(0),
        None,
        "a log that never opened"
    );
}

#[test]
fn no_block_ends_more_remove_records_than_the_form_written_allows_and_some_block_ends_that_many() {
    use super::delta::removals_written_a_block;
    let blocks = 64;
    for (short, expected) in [(false, 55), (true, 159)] {
        let mut log = opened_as(short, (LIMITS, blocks), (0, blocks), 0);
        let allowed = removals_written_a_block(short);
        let mut ended: HashMap<u64, u64> = HashMap::new();
        let appended = 40 * expected as usize;
        for slot in 0..appended {
            let position = removal(&mut log, slot);
            *ended.entry(position >> LSN_SHIFT).or_default() += 1;
            while let Some((lsn, _)) = take(&mut log) {
                log.written(lsn);
            }
        }
        let whole = |lsn: &&u64| **lsn + 1 < log.head();
        let most = (ended.keys().filter(whole))
            .map(|lsn| ended[lsn])
            .max()
            .expect("premise: the records fill blocks");
        assert_eq!(
            (most, allowed),
            (expected, expected),
            "{appended} records ended in {} blocks: {ended:?}",
            log.head()
        );
    }
}

/// Blocks of 41 one-extent INSERTs of 96 bytes each, 3,936 of a block's 3,980 payload bytes: the log takes each
/// record up to its region's last block, 3,936 bytes of parts a block. A log that held a tenure's parts to the room
/// of 1,027 blocks, 4,087,460 bytes, refuses `Capacity` at the 42,578th record, in its 1,039th block.
#[test]
fn a_tenure_s_records_fill_each_block_of_its_region_to_the_last() {
    const J: u64 = 2 * 1_027;
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    };
    assert_eq!(room(), 3_980);
    let insert = |serial: u64| Record::Insert(wide(serial as usize, 8 * serial, 1));
    let mut log = opened((limits, J), (0, J), 0);
    let (mut parts, mut blocks) = (0_u64, 0_u64);
    let mut written = |log: &mut SuffixLog| {
        while let Some((lsn, unit)) = take(log) {
            let decoded = decode(Crc32c::detect(), block(lsn), SESSION, &unit[..], Vec::new());
            let decoded = decoded.expect("a block the log sealed decodes");
            parts += (decoded.iter())
                .map(|(_, body)| 16 + body.len() as u64)
                .sum::<u64>();
            blocks += 1;
            log.written(lsn);
        }
    };
    for serial in 0..41 * J {
        assert_eq!(log.append(1, &insert(serial)).map(drop), Ok(()), "{serial}");
        assert!(
            !log.publication_due(32),
            "{serial}: the capacity is the bound"
        );
        if (serial + 1).is_multiple_of(41) {
            written(&mut log);
            log.flush_due(2);
            written(&mut log);
        }
    }
    assert_eq!((log.head(), blocks, parts), (J, J, J * 41 * 96));
    assert!(parts > 1_027 * 3_980, "{parts} bytes of parts");
    assert_eq!(
        log.append(3, &insert(41 * J)),
        Err(SuffixRefusal::Exhausted)
    );
}

/// Appends `record(n)` for each `n` below `count`, writing the sealed blocks each time the queue refuses, and returns
/// the appends the log took ahead of its first other refusal.
fn appended(log: &mut SuffixLog, count: u64, record: impl Fn(u64) -> Record) -> u64 {
    let mut taken = 0;
    while taken < count {
        match log.append(1, &record(taken)) {
            Ok(_) => taken += 1,
            Err(SuffixRefusal::Queue) => {
                while let Some((lsn, _)) = take(log) {
                    log.written(lsn);
                }
            }
            Err(_) => break,
        }
    }
    taken
}

/// `widest_left()` counts widest records whose last block lies strictly below both the reserved end and the
/// certified end plus `uncertified`.
#[test]
fn the_log_admits_each_widest_record_it_counts_as_left_below_its_reserved_end_and_its_uncertified_end()
 {
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    };
    assert_eq!((widest_span(), room()), (5, 3_980));
    // A record's last block lies five blocks past the head at the most and below the reserved end, so five blocks
    // hold no record for certain, six hold one and eleven two. The capacity of 1,027 blocks lies past each end.
    for (reserved, counted) in [(1, 0), (5, 0), (6, 1), (10, 1), (11, 2), (64, 12)] {
        let log = opened((limits, 1_027), (0, reserved), 0);
        assert_eq!(log.widest_left(), counted, "{reserved} blocks reserved");
    }
    // From each fill of the open block, ahead of each reserved end, the log takes every record it counted.
    for reserved in 1..=24 {
        for small in [0, 1, 20, 40, 41] {
            let mut log = opened((limits, 1_027), (0, reserved), 0);
            let filled = appended(&mut log, small, |n| insert(n as usize, 8 * n));
            assert_eq!(filled, small, "41 INSERTs fit one block");
            let counted = log.widest_left();
            let taken = appended(&mut log, u64::MAX, |_| widest());
            assert!(
                taken >= counted,
                "{counted} counted and {taken} taken behind {small} INSERTs under {reserved} blocks"
            );
            assert_eq!(
                log.widest_left(),
                0,
                "a refused record leaves no counted one"
            );
        }
    }
    for (uncertified, counted) in [(6, 1), (16, 3)] {
        let limits = SuffixLimits {
            uncertified,
            ..limits
        };
        let mut log = opened((limits, 1_027), (0, 64), 0);
        assert_eq!(
            log.widest_left(),
            counted,
            "64 blocks reserved and {uncertified} admitted past the certified end"
        );
        let taken = appended(&mut log, u64::MAX, |_| widest());
        assert!(
            taken >= counted,
            "{counted} counted and {taken} taken under {uncertified} blocks past the certified end"
        );
        assert_eq!(
            (log.append(1, &widest()), log.widest_left()),
            (Err(SuffixRefusal::Uncertified), 0),
            "{uncertified} blocks: a refused record leaves no counted one"
        );
    }
    // An open log needs five blocks per PUT plus one extra block, so eleven blocks admit at most two PUTs. A
    // required closed log refuses PUTs.
    let mut log = opened((limits, 1_027), (0, 11), 0);
    assert_eq!((log.admits_puts(2), log.admits_puts(3)), (true, false));
    log.close();
    assert!(!log.admits_puts(1), "a closed log that its open required");
    assert_eq!(log.append(1, &widest()), Err(SuffixRefusal::Closed));
    let mut unopened = SuffixLog::default();
    assert!(
        unopened.admits_puts(1),
        "an unrequired log that never opened"
    );
    unopened.hold(true);
    assert!(!unopened.admits_puts(1), "a log that a pass holds required");
    unopened.hold(false);
    assert!(unopened.admits_puts(1), "a log whose hold ended");
    unopened.require();
    assert!(!unopened.admits_puts(1), "a required log that never opened");
}

/// The count for PUTs reads the queue beside the two ends. A record of the widest body ends five blocks past an
/// open block that 35 INSERTs fill, so under a queue of 8 blocks the log takes it from every fill while at most
/// two blocks await their write: three pending blocks, the open one and five more are nine. From the third
/// pending block a PUT is refused ahead of its grant, where the log refuses that record `Queue`, and the next
/// written block admits it again. The refusal asks no store step. A count that reads the ends alone answers
/// `true` over the three pending blocks.
#[test]
fn a_put_is_refused_ahead_of_its_grant_where_the_queue_refuses_a_widest_record_and_admitted_behind_the_next_written_block()
 {
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    };
    let (step, margin) = (256, 128);
    let pending = |log: &mut SuffixLog, lsn: u64| {
        assert_eq!(
            log.append(0, &insert(lsn as usize, 8 * lsn)),
            Ok(position(lsn, 0))
        );
        log.seal();
    };
    assert_eq!(widest_span(), 5);
    let mut log = opened((limits, 1_027), (0, 1_024), 0);
    for lsn in 0..3 {
        assert!(
            log.admits_puts(1) && log.admits_puts(22),
            "{lsn} blocks pending"
        );
        pending(&mut log, lsn);
    }
    assert_eq!(
        log.widest_left(),
        204,
        "the ends hold 204 records past head 3"
    );
    let stamp = log.ends_stamp();
    assert!(!log.admits_puts(1), "three blocks pending");
    assert_eq!(
        (log.extension(step, margin), log.ends_stamp()),
        (None, stamp),
        "a full queue asks no step"
    );
    let filled = appended(&mut log, 35, |n| insert(100 + n as usize, 800 + 8 * n));
    assert_eq!((filled, log.head()), (35, 3), "35 INSERTs share block 3");
    assert!(
        !log.admits_puts(1),
        "three blocks pending behind a fuller open block"
    );
    refused(&mut log, 1, &widest(), SuffixRefusal::Queue);
    let (lsn, _) = take(&mut log).expect("the oldest pending block");
    log.written(lsn);
    assert!(log.admits_puts(1), "two blocks pending");
    assert_eq!(log.append(1, &widest()), Ok(position(8, 0)));
    assert!(!log.admits_puts(1), "seven blocks pending");
    assert!(log.admits_puts(0), "no PUT asks nothing of the queue");
    // A queue of three blocks takes a record that ends two blocks past the open one and no wider, with no block
    // pending. The count asks that span of it.
    let narrow = SuffixLimits {
        queue_blocks: 3,
        ..limits
    };
    let mut log = opened((narrow, 1_027), (0, 1_024), 0);
    assert!(
        log.admits_puts(1),
        "no block pending under a queue of three"
    );
    pending(&mut log, 0);
    assert!(
        !log.admits_puts(1),
        "one block pending under a queue of three"
    );
}

/// The step's rule reads what a PUT asked. The wrong form leaves the step to the margin alone: twelve PUTs that
/// lack one block of their 61 then wait while the head stands 28 blocks ahead of the margin, and no step comes.
#[test]
fn a_put_short_of_the_reserved_end_makes_a_step_due_ahead_of_the_margin_where_one_step_holds_its_ask()
 {
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
        rest_ns: 50_000_000,
    };
    // A shared volume's bounds: a step records 64 blocks past the head and is due 32 blocks ahead of the
    // reserved end. Twelve widest records and a block are 61 blocks and thirteen are 66.
    let (step, margin) = (64, 32);
    for at_capacity in [false, true] {
        let blocks = if at_capacity { 64 } else { 1_027 };
        let mut log = opened((limits, blocks), (0, 64), 0);
        assert!(log.admits_puts(12), "64 blocks hold twelve records");
        for lsn in 0..4 {
            assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
        }
        let stamp = log.ends_stamp();
        assert_eq!(log.extension(step, margin), None, "premise: 60 blocks left");
        assert!(!log.admits_puts(13));
        assert_eq!(
            (log.extension(step, margin), log.ends_stamp()),
            (None, stamp),
            "an ask of 66 blocks, past the 64 the log admits ahead of its certified end, makes no step due"
        );
        assert!(!log.admits_puts(12), "61 blocks asked of 60");
        if at_capacity {
            assert_eq!(
                (log.extension(step, margin), log.ends_stamp()),
                (None, stamp),
                "a reserved end at the capacity has nothing to ask of a step"
            );
            continue;
        }
        assert_eq!(
            log.extension(60, margin),
            None,
            "a step of 60 blocks ends at the reserved end, below the ask"
        );
        assert_eq!(
            log.extension(step, margin),
            Some(68),
            "the ask ends at block 65, past the reserved end, and a step from the head holds it"
        );
        assert_ne!(
            log.ends_stamp(),
            stamp,
            "the stamp tells the duties to look"
        );
        log.certified(4);
        log.extend(68);
        assert!(
            log.admits_puts(12),
            "the step certified the four written blocks and reserved 68"
        );
        assert_eq!(log.extension(step, margin), None, "the ask is met");
    }
}

/// Appends one INSERT to `log` as block `lsn`, seals it and writes every sealed block.
fn one_block(log: &mut SuffixLog, lsn: u64) -> Result<u64, SuffixRefusal> {
    let appended = log.append(0, &insert(lsn as usize, 8 * lsn));
    log.seal();
    while let Some((lsn, _)) = take(log) {
        log.written(lsn);
    }
    appended
}

#[test]
fn a_log_that_turns_takes_the_region_s_blocks_above_each_settled_floor_and_one_that_does_not_ends_at_its_start_plus_j()
 {
    for turns in [false, true] {
        let mut log = opened((LIMITS, 8), (2, 10), 2);
        if turns {
            log.turns();
        }
        assert_eq!(log.turning(), turns.then_some(2), "the floor at the open");
        for lsn in 2..10 {
            assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
        }
        let full = match turns {
            true => SuffixRefusal::Capacity,
            false => SuffixRefusal::Exhausted,
        };
        refused(&mut log, 0, &insert(10, 80), full);
        assert_eq!(
            (log.publication_due(1), log.handoff_due(1)),
            (turns, !turns),
            "a full region asks a publication of a log that turns and a handoff of one that does not"
        );
        log.covered(7);
        log.extend(20);
        let end = if turns { 7 + 8 } else { 2 + 8 };
        assert_eq!((log.capacity(), log.reserved()), (end, end));
        assert_eq!(
            log.turning(),
            turns.then_some(7),
            "the floor the capacity counts"
        );
        if !turns {
            refused(&mut log, 0, &insert(10, 80), SuffixRefusal::Exhausted);
            continue;
        }
        for lsn in 10..15 {
            assert_eq!(log.unit(lsn), log.unit(lsn - 8), "block {lsn}");
            assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
        }
        refused(&mut log, 0, &insert(15, 120), SuffixRefusal::Capacity);
        assert!(log.publication_due(1) && !log.handoff_due(1));
        log.covered(6);
        assert_eq!(log.capacity(), 15, "a lower floor leaves the capacity");
    }
}

fn ended_behind_a_floor_of_9(failed: bool) -> SuffixLog {
    let mut log = opened((LIMITS, 8), (2, 10), 2);
    log.turns();
    for lsn in 2..10 {
        assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
    }
    log.covered(9);
    log.extend(20);
    assert_eq!(log.capacity(), 17);
    for lsn in [10, 11] {
        let record = insert(lsn as usize, 8 * lsn);
        assert_eq!(log.append(0, &record), Ok(position(lsn, 0)));
        log.seal();
    }
    let (lsn, first) = take(&mut log).unwrap();
    assert_eq!(lsn, 10);
    match failed {
        true => {
            log.failed(lsn);
            assert_eq!(take(&mut log), Some((lsn, first)), "the retry's bytes");
            log.written(lsn);
        }
        false => {
            log.written(lsn);
            log.strayed();
        }
    }
    let (queued, _) = take(&mut log).expect("the block sealed ahead of the bad end");
    assert_eq!(queued, 11);
    log.written(queued);
    log
}

#[test]
fn one_bad_end_stops_every_later_grant_and_leaves_the_room_granted_ahead_of_it_usable() {
    for failed in [true, false] {
        let mut log = ended_behind_a_floor_of_9(failed);
        assert_eq!(log.turning(), None, "{failed}");
        assert_eq!(
            (log.bound(), log.headroom()),
            (17, Some((5, 0))),
            "{failed}: the bound is the capacity the floor of 9 gave, 5 blocks ahead of the head at 12"
        );
        for lsn in 12..17 {
            assert_eq!(log.unit(lsn), log.unit(lsn - 8), "block {lsn}");
            assert!(
                lsn - 8 < 9,
                "the block that held the unit lies below the floor"
            );
            assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)), "{failed}");
        }
        refused(&mut log, 0, &insert(17, 136), SuffixRefusal::Exhausted);
        assert!(log.handoff_due(1) && !log.publication_due(1));
        log.turns();
        log.covered(16);
        log.extend(40);
        assert_eq!(
            (log.capacity(), log.reserved(), log.turning()),
            (17, 17, None),
            "{failed}: a later floor of 16 grants nothing"
        );
        refused(&mut log, 0, &insert(17, 136), SuffixRefusal::Exhausted);
    }
}

#[test]
fn a_block_whose_write_ended_badly_takes_no_other_bytes_in_its_tenure() {
    for failed in [true, false] {
        let mut log = ended_behind_a_floor_of_9(failed);
        let unit = log.unit(10);
        assert_eq!(
            unit,
            log.unit(18),
            "premise: block 18 lies on block 10's unit"
        );
        let mut taken = Vec::new();
        for floor in [11, 16, 17, 40, u64::MAX] {
            log.turns();
            log.covered(floor);
            log.extend(u64::MAX);
            loop {
                let head = log.head();
                let Ok(position) = one_block(&mut log, head) else {
                    break;
                };
                taken.push(position);
            }
        }
        assert_eq!(
            taken,
            (12..17).map(|lsn| position(lsn, 0)).collect::<Vec<_>>(),
            "{failed}: the blocks the log takes behind the bad end, under every later floor"
        );
        assert!(
            (12..17).all(|lsn| log.unit(lsn) != unit),
            "{failed}: none of them lies on block 10's unit"
        );
    }
}

#[test]
fn behind_a_stray_in_its_first_region_the_headroom_counts_the_blocks_the_log_still_takes() {
    let mut log = opened((LIMITS, 8), (2, 10), 2);
    log.turns();
    for lsn in 2..5 {
        assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
    }
    log.covered(4);
    log.extend(20);
    assert_eq!(log.capacity(), 12, "the floor's 4 and the region's 8");
    assert_eq!(log.headroom(), Some((7, LSN_LIMIT + 1 - 12)));
    log.strayed();
    assert_eq!(
        log.headroom(),
        Some((7, 0)),
        "the bound is the capacity of 12 that the floor of 4 gave, and the head stands at 5"
    );
    for lsn in 5..12 {
        assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
    }
    refused(&mut log, 0, &insert(12, 96), SuffixRefusal::Exhausted);
    assert_eq!(log.headroom(), Some((0, 0)));
}

#[test]
fn a_log_whose_queue_holds_more_blocks_than_its_region_does_not_turn() {
    let mut log = opened((LIMITS, 3), (2, 5), 2);
    log.turns();
    for lsn in 2..5 {
        assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
    }
    log.covered(5);
    refused(&mut log, 0, &insert(5, 40), SuffixRefusal::Exhausted);
}

#[test]
fn the_most_a_tenure_records_above_a_settled_cut_stands_beside_its_version() {
    const J: u64 = 2 * 1_027;
    const ROWS: [(u32, u64, SuffixRefusal); 2] = [
        (1, 42_577, SuffixRefusal::Capacity),
        (2, 41 * J, SuffixRefusal::Exhausted),
    ];
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    };
    assert_eq!(room(), 3_980);
    let written = |log: &mut SuffixLog| {
        while let Some((lsn, _)) = take(log) {
            log.written(lsn);
        }
    };
    let mut log = opened((limits, J), (0, J), 0);
    let mut taken = 0_u64;
    let refusal = loop {
        let insert = Record::Insert(wide(taken as usize, 8 * taken, 1));
        if let Err(refusal) = log.append(1, &insert) {
            break refusal;
        }
        taken += 1;
        if taken.is_multiple_of(41) {
            written(&mut log);
            log.flush_due(2);
            written(&mut log);
        }
    };
    let row = ROWS.iter().find(|row| row.0 == BOUND_VERSION);
    let (_, records, refused) = row.expect("each version of `BOUND_VERSION` has its literal row");
    assert_eq!(
        (taken, refusal),
        (*records, *refused),
        "the log's bound on a tenure's records changed under `suffix::BOUND_VERSION` {BOUND_VERSION}: a log \
         that records more above a settled cut takes the version of its bound, which a build reads only where \
         its warm start charges that suffix (`delta_replay::BOUNDS_CHARGED`)"
    );
}

const KIND_NS: u64 = 250_000;
const PASS_NS: u64 = 3_000_000_000;
const CHARGE_NS: u64 = 5_000_000;
const FIRST_NS: u64 = 1_000_000_000;

fn kind_limits() -> SuffixLimits {
    SuffixLimits {
        flush_ns: KIND_NS as u32,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    }
}

fn paced(pass_ns: u64) -> SuffixLog {
    let mut log = opened((kind_limits(), 1_632), (0, 1_632), 0);
    log.turns();
    log.paces(pass_ns, 32);
    log
}

fn write_sealed(log: &mut SuffixLog) {
    while let Some((lsn, _)) = take(log) {
        log.written(lsn);
    }
}

fn tick(log: &mut SuffixLog, tick: u64) -> u64 {
    let now = FIRST_NS + tick * KIND_NS;
    log.flush_due(now);
    write_sealed(log);
    let record = insert(tick as usize, 8 * tick);
    log.append(now, &record).unwrap();
    log.head()
}

#[test]
fn a_paced_log_seals_at_the_flush_interval_within_its_lead_and_one_block_a_charge_behind_it() {
    let mut log = paced(PASS_NS);
    for at in 0..=158 {
        assert_eq!(tick(&mut log, at), at, "one block a flush interval");
    }
    assert_eq!(log.due(), Some(FIRST_NS + 160 * KIND_NS));
    assert_eq!(tick(&mut log, 159), 158);
    assert_eq!(tick(&mut log, 160), 159);
    assert_eq!(log.due(), Some(FIRST_NS + 180 * KIND_NS));
    for at in 161..=2_160 {
        assert_eq!(tick(&mut log, at), 159 + (at - 160) / 20, "tick {at}");
    }
    assert_eq!(log.head(), 259, "100 blocks in the 500 ms behind tick 160");
}

#[test]
fn a_block_of_a_paced_log_rests_one_charge_behind_its_first_record_whatever_sealed_ahead_of_it() {
    for (pass_ns, rest_ns) in [
        (PASS_NS, CHARGE_NS),
        (20 * PASS_NS, u64::from(kind_limits().rest_ns)),
    ] {
        let mut log = paced(pass_ns);
        for at in 0..300 {
            log.append(FIRST_NS, &insert(at, 8 * at as u64)).unwrap();
            assert_eq!(log.seal_cut(), at as u64 + 1, "a cut seals at once");
            write_sealed(&mut log);
        }
        let appended = FIRST_NS + 1_000_000;
        log.append(appended, &insert(300, 2_400)).unwrap();
        assert_eq!(log.due(), Some(appended + rest_ns), "{pass_ns}");
        log.flush_due(appended + rest_ns - 1);
        assert_eq!(log.head(), 300, "{pass_ns}");
        log.flush_due(appended + rest_ns);
        assert_eq!(log.head(), 301, "{pass_ns}");
    }
}

const VOLUME_NS: u64 = 2_000_000;
const VOLUME_REST_NS: u64 = 10_000_000;

fn paced_on_a_volume(pass_ns: u64) -> SuffixLog {
    let limits = SuffixLimits {
        flush_ns: VOLUME_NS as u32,
        rest_ns: VOLUME_REST_NS as u32,
        ..kind_limits()
    };
    let mut log = opened((limits, 1_632), (0, 1_632), 0);
    log.turns();
    log.paces(pass_ns, 32);
    for at in 0..300 {
        log.append(FIRST_NS, &insert(at, 8 * at as u64)).unwrap();
        assert_eq!(log.seal_cut(), at as u64 + 1, "a cut seals at once");
        write_sealed(&mut log);
    }
    log
}

#[test]
fn a_paced_block_on_a_volume_rests_its_charge_from_its_first_record_no_less_than_two_and_no_more_than_ten_milliseconds()
 {
    let charges = [
        (
            PASS_NS / 5,
            VOLUME_NS,
            "a charge of 1 ms rests the interval",
        ),
        (PASS_NS, CHARGE_NS, "a charge of 5 ms rests the charge"),
        (
            20 * PASS_NS,
            VOLUME_REST_NS,
            "a charge of 100 ms rests the cap",
        ),
    ];
    for (pass_ns, rest_ns, row) in charges {
        let mut log = paced_on_a_volume(pass_ns);
        let appended = FIRST_NS + 1_000_000;
        log.append(appended, &insert(300, 2_400)).unwrap();
        assert_eq!(log.due(), Some(appended + rest_ns), "{row}");
        log.append(appended + rest_ns - 1, &insert(301, 2_408))
            .unwrap();
        assert_eq!(
            log.due(),
            Some(appended + rest_ns),
            "{row}: a later record leaves the block's time"
        );
        log.flush_due(appended + rest_ns - 1);
        assert_eq!(log.head(), 300, "{row}");
        log.flush_due(appended + rest_ns);
        assert_eq!(
            (log.head(), log.queued()),
            (301, (1, 0)),
            "{row}: the block goes with both records"
        );
    }
}

#[test]
fn a_hastened_block_goes_ahead_of_its_interval_and_not_ahead_of_its_pace() {
    let appended = FIRST_NS + 1_000_000;
    for (pass_ns, at) in [(0, appended), (PASS_NS, appended + CHARGE_NS)] {
        let mut log = paced_on_a_volume(pass_ns);
        log.append(appended, &insert(300, 2_400)).unwrap();
        log.hasten(300);
        assert_eq!(log.due(), Some(at), "a pass of {pass_ns} ns");
        log.flush_due(at.saturating_sub(1).max(appended));
        let sealed = log.head() == 301;
        assert_eq!(sealed, at == appended, "a pass of {pass_ns} ns");
        log.flush_due(at);
        assert_eq!(log.head(), 301, "a pass of {pass_ns} ns");
    }
}

#[test]
fn a_cut_behind_the_hastening_takes_the_block_and_the_next_block_waits_its_interval() {
    let mut log = open(0, 10, 10);
    let flush_ns = u64::from(LIMITS.flush_ns);
    log.append(5, &remove(&wide(1, 8, 1), Cause::Evict))
        .unwrap();
    log.hasten(0);
    assert_eq!(log.seal_cut(), 1);
    log.append(6, &insert(2, 16)).unwrap();
    log.flush_due(6 + flush_ns);
    assert_eq!(log.head(), 1, "block 0 is not durable");
    assert_eq!(take(&mut log).map(|(lsn, _)| lsn), Some(0));
    log.written(0);
    log.flush_due(6 + flush_ns - 1);
    assert_eq!(
        log.head(),
        1,
        "the cut took the hastened block, and no other block was hastened"
    );
    log.flush_due(6 + flush_ns);
    assert_eq!(log.head(), 2);
}

#[test]
fn a_block_that_fills_under_a_pace_on_a_volume_is_queued_at_the_record_that_fills_it() {
    let mut log = paced_on_a_volume(20 * PASS_NS);
    let appended = FIRST_NS + 1_000_000;
    let mut records = 0_usize;
    while log.head() == 300 {
        let at = 300 + records;
        log.append(appended, &insert(at, 8 * at as u64)).unwrap();
        records += 1;
    }
    assert!(
        records > 2,
        "premise: a block holds several records: {records}"
    );
    assert_eq!(
        (log.head(), log.due()),
        (301, Some(0)),
        "the block is queued at the instant of its first record, {VOLUME_REST_NS} ns ahead of its rest's end"
    );
}

#[test]
fn a_cut_and_a_seal_queue_the_open_block_of_a_paced_log_on_a_volume_ahead_of_both_of_its_times() {
    for (pass_ns, rest_ns) in [(PASS_NS, CHARGE_NS), (20 * PASS_NS, VOLUME_REST_NS)] {
        let mut log = paced_on_a_volume(pass_ns);
        let appended = FIRST_NS + 1_000_000;
        log.append(appended, &insert(300, 2_400)).unwrap();
        assert!(VOLUME_NS < rest_ns);
        assert_eq!(
            log.due(),
            Some(appended + rest_ns),
            "premise: the block rests past the flush interval"
        );
        assert_eq!(log.seal_cut(), 301, "{pass_ns}: a pass's cut");
        assert_eq!((log.queued(), log.due()), ((1, 0), Some(0)), "{pass_ns}");
        write_sealed(&mut log);
        log.append(appended, &insert(301, 2_408)).unwrap();
        assert_eq!(log.due(), Some(appended + rest_ns), "premise, {pass_ns}");
        log.seal();
        assert_eq!(
            (log.head(), log.queued(), log.due()),
            (302, (1, 0), Some(0)),
            "{pass_ns}: the seal of an exit and of a teardown"
        );
    }
}

#[test]
fn a_paced_log_on_a_volume_whose_charge_passes_the_cap_refuses_the_record_at_its_capacity_and_takes_it_behind_the_next_floor()
 {
    let mut log = paced_on_a_volume(20 * PASS_NS);
    let mut now = FIRST_NS + 1_000_000;
    for lsn in 300..1_632_u64 {
        let record = insert(lsn as usize, 8 * lsn);
        assert_eq!(log.append(now, &record), Ok(position(lsn, 0)));
        assert_eq!(log.due(), Some(now + VOLUME_REST_NS), "block {lsn}");
        now += VOLUME_REST_NS;
        log.flush_due(now);
        assert_eq!(log.head(), lsn + 1, "block {lsn} goes at the cap");
        write_sealed(&mut log);
    }
    assert_eq!(
        (now - FIRST_NS - 1_000_000) / 1_000_000,
        13_320,
        "1,332 blocks in 13.32 s, where their charges of 100 ms are 133.2 s"
    );
    assert_eq!((log.capacity(), log.head()), (1_632, 1_632));
    let record = insert(1_632, 8 * 1_632);
    refused(&mut log, now, &record, SuffixRefusal::Capacity);
    log.covered(800);
    log.extend(2_432);
    assert_eq!(log.append(now, &record), Ok(position(1_632, 0)));
}

#[test]
fn a_paced_log_that_idles_behind_a_burst_seals_its_next_block_at_the_flush_interval() {
    for (pass_ns, idle_ns) in [(PASS_NS, 100_000_000), (20 * PASS_NS, 1_000_000_000)] {
        let mut log = paced(pass_ns);
        for at in 0..300 {
            log.append(FIRST_NS, &insert(at, 8 * at as u64)).unwrap();
            assert_eq!(log.seal_cut(), at as u64 + 1, "a cut seals at once");
            write_sealed(&mut log);
        }
        let appended = FIRST_NS + idle_ns;
        log.append(appended, &insert(300, 2_400)).unwrap();
        assert_eq!(
            log.due(),
            Some(appended + KIND_NS),
            "{pass_ns}: 300 blocks charged at one instant leave two charges behind the lead, 10 ms and 200 ms, \
             and the log idled {idle_ns} ns"
        );
        log.flush_due(appended + KIND_NS - 1);
        assert_eq!(log.head(), 300, "{pass_ns}");
        log.flush_due(appended + KIND_NS);
        assert_eq!(log.head(), 301, "{pass_ns}");
    }
}

#[test]
fn a_log_that_does_not_turn_or_holds_no_pass_time_seals_each_block_at_the_flush_interval() {
    let once = |log: &mut SuffixLog| log.paces(PASS_NS, 32);
    let unpaced = |log: &mut SuffixLog| log.turns();
    let timeless = |log: &mut SuffixLog| {
        log.turns();
        log.paces(0, 32);
    };
    let marginal = |log: &mut SuffixLog| {
        log.turns();
        log.paces(PASS_NS, 1_632);
    };
    let ended = |log: &mut SuffixLog| {
        log.turns();
        log.paces(PASS_NS, 32);
        log.strayed();
    };
    type Prepare<'a> = &'a dyn Fn(&mut SuffixLog);
    let cases: [(&str, Prepare<'_>); 5] = [
        ("a log that does not turn", &once),
        ("no pass time", &unpaced),
        ("a pass of no time", &timeless),
        ("a region within the margin", &marginal),
        ("a ring that ended", &ended),
    ];
    for (case, prepare) in cases {
        let mut log = opened((kind_limits(), 1_632), (0, 1_632), 0);
        prepare(&mut log);
        for at in 0..=400 {
            assert_eq!(tick(&mut log, at), at, "{case}");
        }
        assert_eq!(log.due(), Some(FIRST_NS + 401 * KIND_NS), "{case}");
    }
}

#[test]
fn a_settled_floor_over_a_block_that_is_still_out_gives_no_room_until_that_block_is_written() {
    let mut log = opened((LIMITS, 8), (2, 10), 2);
    log.turns();
    for lsn in 2..6 {
        assert_eq!(one_block(&mut log, lsn), Ok(position(lsn, 0)));
    }
    for lsn in [6, 7] {
        let record = insert(lsn as usize, 8 * lsn);
        assert_eq!(log.append(0, &record), Ok(position(lsn, 0)));
        log.seal();
    }
    let (out, _) = take(&mut log).unwrap();
    assert_eq!((out, log.durable()), (6, 6), "premise: block 6 is out");
    log.covered(8);
    log.extend(40);
    assert_eq!(
        (log.capacity(), log.unit(14)),
        (6 + 8, log.unit(6)),
        "a floor of 8 over block 6, which is out, gives the units of the blocks below 6 and no more"
    );
    let mut ended = opened((LIMITS, 8), (2, 10), 2);
    ended.turns();
    for lsn in 2..6 {
        assert_eq!(one_block(&mut ended, lsn), Ok(position(lsn, 0)));
    }
    assert_eq!(
        ended.append(0, &insert(6, 48)),
        Ok(position(6, 0)),
        "premise"
    );
    ended.seal();
    let (out, _) = take(&mut ended).unwrap();
    ended.covered(8);
    ended.extend(40);
    ended.failed(out);
    assert_eq!(
        ended.bound(),
        14,
        "block 6's write ends badly behind that grant, and the room ends below its unit's next block"
    );
    log.written(6);
    log.covered(8);
    assert_eq!(log.capacity(), 7 + 8, "block 6 is written");
    let (queued, _) = take(&mut log).unwrap();
    log.written(queued);
    log.covered(8);
    assert_eq!(log.capacity(), 8 + 8, "block 7 is written");
}

pub(super) fn take_run(
    log: &mut SuffixLog,
    units: usize,
) -> Option<(u64, Vec<Box<[u8; UNIT_LEN]>>)> {
    let unlimited = super::HostShare {
        bytes: u64::MAX,
        interval: 1,
        owners: 1,
    };
    let mut share = super::IoShare::of(unlimited, 0)?;
    let mut bytes = vec![0xa5; units * UNIT_LEN];
    let (lsn, count) = log.take_within(&mut share, 0, &mut bytes)?;
    let (taken, _) = bytes.as_chunks::<UNIT_LEN>();
    let taken = taken[..count].iter().map(|unit| Box::new(*unit));
    Some((lsn, taken.collect()))
}

fn sealed_blocks(log: &mut SuffixLog, blocks: usize) {
    for _ in 0..blocks {
        let lsn = log.head();
        log.append(5, &insert(lsn as usize, 8 * lsn)).unwrap();
        log.seal();
    }
}

#[test]
fn a_command_carries_the_sealed_blocks_from_the_durable_end_and_its_completion_alone_moves_that_end()
 {
    let mut log = open(0, 10, 10);
    log.runs(4, 0);
    sealed_blocks(&mut log, 3);
    let (lsn, units) = take_run(&mut log, 8).expect("the command");
    assert_eq!((lsn, units.len()), (0, 3));
    for (unit, lsn) in units.iter().zip(0..) {
        let parts = decode(Crc32c::detect(), block(lsn), SESSION, &unit[..], Vec::new());
        assert_eq!(parts.map(|parts| parts.len()), Ok(1), "block {lsn}");
    }
    sealed_blocks(&mut log, 1);
    assert_eq!(take_run(&mut log, 8), None, "one command is outstanding");
    assert_eq!(
        log.durable(),
        0,
        "no block is durable ahead of the completion"
    );
    log.written(0);
    assert_eq!(
        log.durable(),
        3,
        "the completion makes its three blocks durable"
    );
    sealed_blocks(&mut log, 2);
    let (lsn, units) = take_run(&mut log, 2).expect("a buffer of two units");
    assert_eq!((lsn, units.len()), (3, 2));
    log.written(3);
    log.runs(1, 0);
    let (lsn, units) = take_run(&mut log, 8).expect("a command of one block");
    assert_eq!((lsn, units.len()), (5, 1));
    log.written(5);
    assert_eq!((log.durable(), log.idle()), (6, true));
}

#[test]
fn a_thread_held_to_one_block_a_command_sends_each_sealed_block_alone_and_takes_its_volume_s_run_once_the_hold_is_lifted()
 {
    let roomy = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((roomy, 40), (0, 40), 0);
    SuffixLog::hold_runs(1);
    log.runs(16, 0);
    sealed_blocks(&mut log, 3);
    for lsn in 0..3 {
        let (first, units) = take_run(&mut log, 16).expect("a command of one block");
        assert_eq!((first, units.len()), (lsn, 1));
        assert_eq!(command(lsn, &units[0][..]), lsn, "the block names itself");
        log.written(lsn);
    }
    let unheld = std::thread::spawn(move || {
        let mut log = opened((roomy, 40), (0, 40), 0);
        log.runs(16, 0);
        sealed_blocks(&mut log, 3);
        take_run(&mut log, 16).map(|(first, units)| (first, units.len()))
    });
    let unheld = unheld.join().expect("the thread ends");
    assert_eq!(
        unheld,
        Some((0, 3)),
        "a log on another thread takes its run"
    );
    sealed_blocks(&mut log, 3);
    SuffixLog::hold_runs(2);
    log.runs(16, 0);
    let (first, units) = take_run(&mut log, 16).expect("a command of two blocks");
    assert_eq!((first, units.len()), (3, 2));
    log.written(3);
    sealed_blocks(&mut log, 2);
    SuffixLog::hold_runs(64);
    log.runs(2, 0);
    let (first, units) = take_run(&mut log, 16).expect("the volume's run of two");
    assert_eq!(
        (first, units.len()),
        (5, 2),
        "a hold above the volume's run leaves that run"
    );
    log.written(5);
    sealed_blocks(&mut log, 3);
    SuffixLog::hold_runs(0);
    log.runs(16, 0);
    let (first, units) = take_run(&mut log, 16).expect("the four sealed blocks");
    assert_eq!((first, units.len()), (7, 4), "the hold is lifted");
    log.written(7);
    assert_eq!((log.durable(), log.idle()), (11, true));
}

/// After a posted error, `take_within` returns the failed command at its original LSN with byte-identical blocks.
/// `take_within` returns `None` if the share or buffer cannot fit the whole command.
#[test]
fn a_resend_behind_a_posted_error_carries_the_same_blocks_or_none() {
    let named = |units: &[Box<[u8; UNIT_LEN]>], first: u64| -> Vec<u64> {
        let named = (first..)
            .zip(units)
            .map(|(lsn, unit)| command(lsn, &unit[..]));
        named.collect()
    };
    let roomy = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((roomy, 40), (0, 40), 0);
    log.runs(16, 0);
    let block_bytes = UNIT_LEN as u64;
    let host = super::HostShare {
        bytes: 8 * block_bytes,
        interval: 8,
        owners: 1,
    };
    let mut share = super::IoShare::of(host, 3 * block_bytes).expect("a bucket of five blocks");
    let mut take_at = |log: &mut SuffixLog, now: u64, units: usize| {
        let mut bytes = vec![0xa5; units * UNIT_LEN];
        let (lsn, count) = log.take_within(&mut share, now, &mut bytes)?;
        let (taken, _) = bytes.as_chunks::<UNIT_LEN>();
        let taken = taken[..count].iter().map(|unit| Box::new(*unit));
        Some((lsn, taken.collect::<Vec<_>>()))
    };
    sealed_blocks(&mut log, 5);
    let (lsn, first) = take_at(&mut log, 0, 16).expect("blocks 0 to 4");
    assert_eq!((lsn, named(&first, 0)), (0, vec![0; 5]));
    log.failed(0);
    assert_eq!(log.durable(), 0, "a failed command makes no block durable");
    sealed_blocks(&mut log, 3);
    assert_eq!(
        take_at(&mut log, 3, 16),
        None,
        "the bucket of five blocks drained three in three ticks: it holds a prefix of the failed command"
    );
    assert_eq!(take_at(&mut log, 4, 16), None, "room for four of the five");
    assert_eq!(
        take_at(&mut log, 5, 4),
        None,
        "a buffer of four units holds no command of five blocks"
    );
    let (lsn, again) = take_at(&mut log, 5, 16).expect("the share holds the five blocks");
    assert_eq!(lsn, 0);
    assert_eq!(
        again, first,
        "the five blocks of the failed command with the bytes of its first attempt, while eight are sealed"
    );
    log.failed(0);
    assert_eq!(
        take_at(&mut log, 10, 16).map(|(lsn, units)| (lsn, units == first)),
        Some((0, true)),
        "a second posted error is followed by the same command where the share holds no sixth block"
    );
    log.failed(0);
    let (lsn, unbounded) = take_run(&mut log, 16).expect("a share that holds every sealed block");
    assert_eq!(
        (lsn, unbounded == first),
        (0, true),
        "a third posted error is followed by the same command where the share and the buffer hold all eight sealed blocks"
    );
    log.written(0);
    assert_eq!(log.durable(), 5, "the completion of the whole command");
    sealed_blocks(&mut log, 1);
    let (lsn, rest) = take_run(&mut log, 16).expect("blocks 5 to 8");
    assert_eq!(
        (lsn, named(&rest, 5)),
        (5, vec![5; 4]),
        "the command behind a completed resend starts at the durable end, names it and carries the blocks sealed since"
    );
    log.written(5);
    assert_eq!((log.durable(), log.idle()), (9, true));
}

/// One block's bytes.
const BLOCK: u64 = UNIT_LEN as u64;

/// A quarter of the price, as a pressed pass sets it (JOURNAL-PRICE).
const PRESSED: Option<(u64, u64)> = Some((1, 4));

/// The blocks that `log` hands its writer at tick `now` under `share`, as a write attempt carries them, or `None`
/// where the command stays.
fn take_at(
    log: &mut SuffixLog,
    share: &mut super::IoShare,
    now: u64,
) -> Option<(u64, Vec<[u8; UNIT_LEN]>)> {
    let mut bytes = vec![0xa5; 16 * UNIT_LEN];
    let (lsn, count) = log.take_within(share, now, &mut bytes)?;
    let (taken, _) = bytes.as_chunks::<UNIT_LEN>();
    Some((lsn, taken[..count].to_vec()))
}

/// Whether one suffix charge of `free` bytes fits `share`'s bucket at tick `now`, and whether one byte more does:
/// `(true, false)` where exactly `free` bytes stand free.
fn stands_free(share: &mut super::IoShare, now: u64, free: u64) -> (bool, bool) {
    use super::IoClass::Suffix;
    (
        share.holds(now, free, Suffix),
        share.holds(now, free + 1, Suffix),
    )
}

/// A log whose command of `blocks` blocks left at tick 0 at the price `first` and failed, with the share that was
/// charged for it, a bucket of five blocks that drains one block a tick, and the blocks of that first attempt.
fn failed_command(
    blocks: usize,
    first: Option<(u64, u64)>,
) -> (SuffixLog, super::IoShare, Vec<[u8; UNIT_LEN]>) {
    let roomy = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((roomy, 40), (0, 40), 0);
    log.runs(16, 0);
    let host = super::HostShare {
        bytes: 8 * BLOCK,
        interval: 8,
        owners: 1,
    };
    let mut share = super::IoShare::of(host, 3 * BLOCK).expect("a bucket of five blocks");
    share.price_journal(first);
    sealed_blocks(&mut log, blocks);
    let (lsn, units) = take_at(&mut log, &mut share, 0).expect("the first send");
    assert_eq!(
        (lsn, units.len()),
        (0, blocks),
        "premise: the bucket of five blocks takes the first send whole"
    );
    log.failed(0);
    (log, share, units)
}

/// A command that left at a pressed pass's price and failed is sent again whole once the pass has ended and its
/// whole charge is paid, though its blocks at their full bytes are more than the bucket ever holds (JOURNAL-PRICE
/// beside RESEND-WHOLE). The bucket holds five blocks and drains one a tick. At a quarter of the price the first
/// send charges each of its eight blocks alone, two blocks' bytes in all, so directly behind it three blocks' bytes
/// more fit and not a byte above them. Those two blocks' bytes drain by tick 2. Where the price stands, the resend
/// owes two blocks' bytes, which fit at once: at tick 1, where one block's bytes of the first send are still held,
/// it leaves two blocks' bytes free, and from tick 2 three. Where the price has gone, the resend owes eight blocks'
/// bytes, more than the bucket holds at any tick: its first call leaves no command at tick 1, at tick 2 or at tick
/// 1,000, and charges the bucket full, four blocks' bytes at tick 1 and five at the others.
/// `a_resend_leaves_at_the_call_that_pays_the_last_of_its_whole_charge` holds the calls behind the first.
#[test]
fn a_command_taken_at_a_pressed_pass_s_price_is_sent_again_once_the_pass_has_ended() {
    use super::IoClass::Suffix;
    // The price at the resend, the tick of the resend's first call, and the bytes that a resend which leaves at
    // that call leaves free in the bucket of five blocks, or `None` where the command stays.
    let rows = [
        (PRESSED, 1, Some(2 * BLOCK)),
        (PRESSED, 2, Some(3 * BLOCK)),
        (PRESSED, 1_000, Some(3 * BLOCK)),
        (None, 1, None),
        (None, 2, None),
        (None, 1_000, None),
    ];
    for (price, now, free) in rows {
        let (mut log, mut share, first) = failed_command(8, PRESSED);
        assert_eq!(
            stands_free(&mut share, 0, 3 * BLOCK),
            (true, false),
            "the first send of eight blocks at a quarter of the price is charged two blocks' bytes, so three of \
             the bucket's five stay free"
        );
        share.price_journal(price);
        let again = take_at(&mut log, &mut share, now);
        assert_eq!(
            again.as_ref().map(|(lsn, units)| (*lsn, units.len())),
            free.map(|_| (0, 8)),
            "price {price:?}, tick {now}: the command leaves again at the first call where the bucket holds its \
             whole charge, and stays where its eight blocks' bytes stand above the bucket's five"
        );
        let Some(free) = free else {
            assert_eq!(
                stands_free(&mut share, now, 0),
                (true, false),
                "price {price:?}, tick {now}: the call that leaves the command behind charged the bucket full"
            );
            continue;
        };
        assert!(
            again.is_some_and(|(_, units)| units == first),
            "price {price:?}, tick {now}: the resend carries the eight blocks with the bytes of the first attempt"
        );
        assert_eq!(
            stands_free(&mut share, now, free),
            (true, false),
            "price {price:?}, tick {now}: the resend is charged two blocks' bytes, so {free} bytes stay free"
        );
        assert!(
            share.holds(now + 1, free + BLOCK, Suffix),
            "price {price:?}, tick {now}: the charge drains as any other, one block a tick"
        );
    }
}

/// A resend is paid for in full: the command leaves at the call that pays the last byte of its whole charge at the
/// price that stands, what the calls before it paid stays paid, and the bucket never holds more than its five
/// blocks. The rows' first send is charged at tick 0 and the bucket drains one block a tick.
///
/// Eight blocks at the whole price, eight blocks' bytes, against the bucket's five. Asked at each tick from 2, where
/// the bucket is empty, the resend pays five blocks' bytes, then one at each of ticks 3 and 4, and leaves at tick
/// 5 with the eighth; asked from tick 1, where one block's bytes are still held, it pays four and then one a tick,
/// and leaves at tick 5 as well. Asked at tick 1,000 and next at tick 1,010, it pays five and then the three that
/// are left, which leave two of the five free. Where a pass is pressed behind the first call, the resend owes two
/// blocks' bytes at the second, less than the five that it has paid: it leaves with nothing more charged, and
/// the one block's bytes that drained since stand free.
///
/// Three blocks at the whole price fit the bucket, and their resend leaves as one charge of three blocks would:
/// asked at tick 3, where the first send's charge has drained, at once, with two blocks' bytes free; asked at tick
/// 0, where three blocks' bytes are held, at tick 1, with none free.
#[test]
fn a_resend_leaves_at_the_call_that_pays_the_last_of_its_whole_charge() {
    resends_by_their_calls();
}

/// The control, planted: a share that holds every charge (`IGNORE` of `io_share`) takes the whole charge of eight
/// blocks at the resend's first call, so the command leaves at tick 2, three ticks ahead of its payment.
#[test]
#[should_panic(expected = "row 0, tick 2: whether the command leaves at this call")]
fn negative_control_a_share_that_holds_every_charge_lets_a_resend_leave_at_its_first_call() {
    super::io_share::IGNORE.with(|plant| plant.set(true));
    resends_by_their_calls();
}

/// The rows of [`a_resend_leaves_at_the_call_that_pays_the_last_of_its_whole_charge`].
fn resends_by_their_calls() {
    use super::IoClass::Suffix;
    type Price = Option<(u64, u64)>;
    type Call = (Price, u64, bool, u64);
    type Row = (usize, Price, &'static [Call]);
    // The blocks of the command, the price of its first send, and the calls of its resend in their order: the
    // price that stands at the call, its tick, whether the command leaves at it, and the bytes that stand free in
    // the bucket of five blocks behind it.
    let rows: [Row; 6] = [
        (
            8,
            PRESSED,
            &[
                (None, 2, false, 0),
                (None, 3, false, 0),
                (None, 4, false, 0),
                (None, 5, true, 0),
            ],
        ),
        (
            8,
            PRESSED,
            &[
                (None, 1, false, 0),
                (None, 2, false, 0),
                (None, 3, false, 0),
                (None, 4, false, 0),
                (None, 5, true, 0),
            ],
        ),
        (
            8,
            PRESSED,
            &[(None, 1_000, false, 0), (None, 1_010, true, 2 * BLOCK)],
        ),
        (
            8,
            PRESSED,
            &[(None, 2, false, 0), (PRESSED, 3, true, BLOCK)],
        ),
        (3, None, &[(None, 3, true, 2 * BLOCK)]),
        (3, None, &[(None, 0, false, 0), (None, 1, true, 0)]),
    ];
    for (row, (blocks, sent_at, calls)) in rows.into_iter().enumerate() {
        let (mut log, mut share, first) = failed_command(blocks, sent_at);
        for &(price, now, leaves, free) in calls {
            share.price_journal(price);
            let again = take_at(&mut log, &mut share, now);
            assert_eq!(
                again.as_ref().map(|(lsn, units)| (*lsn, units.len())),
                leaves.then_some((0, blocks)),
                "row {row}, tick {now}: whether the command leaves at this call"
            );
            assert!(
                again.is_none_or(|(_, units)| units == first),
                "row {row}, tick {now}: the resend carries the blocks with the bytes of the first attempt"
            );
            assert_eq!(
                stands_free(&mut share, now, free),
                (true, false),
                "row {row}, tick {now}: the bytes that stand free in the bucket behind the call"
            );
        }
        let &(_, last, _, free) = calls.last().expect("each row has a call");
        assert_eq!(
            (
                share.holds(last + 1, free + BLOCK, Suffix),
                share.holds(last + 1, free + BLOCK + 1, Suffix)
            ),
            (true, false),
            "row {row}: what the resend paid drains as any other charge, one block a tick"
        );
    }
}

/// A command that fails twice is charged its whole bytes for each resend. The first resend of eight blocks at the
/// whole price leaves at tick 5 and leaves the bucket of five blocks full. It fails again, and the second resend
/// owes eight blocks' bytes anew: asked at every tick from 5, it pays the one block's bytes that each tick drains
/// and leaves at tick 13, eight ticks behind the first, with the same blocks and the bucket full again.
#[test]
fn a_command_that_fails_twice_is_charged_its_whole_bytes_for_each_resend() {
    let (mut log, mut share, first) = failed_command(8, PRESSED);
    share.price_journal(None);
    for now in 2..5 {
        assert!(
            take_at(&mut log, &mut share, now).is_none(),
            "tick {now}: the first resend stays while its eight blocks' bytes are not paid"
        );
    }
    let again = take_at(&mut log, &mut share, 5);
    assert!(
        again.is_some_and(|(lsn, units)| lsn == 0 && units == first),
        "tick 5: the first resend leaves with the blocks of the first attempt"
    );
    assert_eq!(
        stands_free(&mut share, 5, 0),
        (true, false),
        "the first resend leaves the bucket full"
    );
    log.failed(0);
    for now in 5..13 {
        assert!(
            take_at(&mut log, &mut share, now).is_none(),
            "tick {now}: the second resend stays while its own eight blocks' bytes are not paid"
        );
        assert_eq!(
            stands_free(&mut share, now, 0),
            (true, false),
            "tick {now}: each call charges the bucket full"
        );
    }
    let again = take_at(&mut log, &mut share, 13);
    assert!(
        again.is_some_and(|(lsn, units)| lsn == 0 && units == first),
        "tick 13: the second resend leaves once eight ticks have drained its eight blocks' bytes"
    );
    assert_eq!(
        stands_free(&mut share, 13, 0),
        (true, false),
        "the second resend leaves the bucket full"
    );
    log.written(0);
    assert_eq!(
        log.durable(),
        8,
        "the second resend's completion covers the eight blocks"
    );
}

#[test]
fn a_resend_is_the_failed_command_s_three_blocks_and_the_ten_sealed_since_go_in_the_command_behind_it()
 {
    let named = |units: &[Box<[u8; UNIT_LEN]>], first: u64| -> Vec<u64> {
        let named = (first..)
            .zip(units)
            .map(|(lsn, unit)| command(lsn, &unit[..]));
        named.collect()
    };
    let roomy = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let mut log = opened((roomy, 40), (0, 40), 0);
    log.runs(16, 0);
    sealed_blocks(&mut log, 3);
    let (lsn, first) = take_run(&mut log, 16).expect("blocks 0 to 2");
    assert_eq!((lsn, named(&first, 0)), (0, vec![0; 3]));
    log.failed(0);
    sealed_blocks(&mut log, 10);
    let (lsn, again) = take_run(&mut log, 16).expect("the resend");
    assert_eq!(
        (lsn, again.len()),
        (0, 3),
        "the resend starts at the failed command's first LSN and ends at its last, so it writes the same units, \
         while 13 blocks stand sealed and a command may carry 16"
    );
    assert_eq!(again, first, "with the bytes of the first attempt");
    log.written(0);
    assert_eq!(
        log.durable(),
        3,
        "the resend's completion makes the three blocks durable"
    );
    let (lsn, behind) = take_run(&mut log, 16).expect("the ten blocks sealed behind the failure");
    assert_eq!(
        (lsn, named(&behind, 3)),
        (3, vec![3; 10]),
        "the command behind the resend carries the ten and names its own start"
    );
    log.written(3);
    assert_eq!((log.durable(), log.idle()), (13, true));
}

#[test]
fn a_run_ends_at_the_region_s_last_unit_and_holds_no_block_at_the_capacity() {
    let limits = SuffixLimits {
        queue_blocks: 8,
        ..LIMITS
    };
    let mut log = opened((limits, 8), (2, 10), 2);
    log.turns();
    log.runs(64, 0);
    sealed_blocks(&mut log, 8);
    assert_eq!((log.head(), log.capacity()), (10, 10));
    refused(&mut log, 5, &insert(10, 80), SuffixRefusal::Capacity);
    let first = crate::failover::records::FIRST_SLOT_UNIT;
    assert_eq!(
        [2, 7, 8, 9].map(|lsn| log.unit(lsn)),
        [first + 2, first + 7, first, first + 1].map(Some)
    );
    let (lsn, units) = take_run(&mut log, 64).expect("the blocks up to the region's last unit");
    assert_eq!((lsn, units.len()), (2, 6));
    log.written(2);
    let (lsn, units) = take_run(&mut log, 64).expect("the blocks from the region's first unit");
    assert_eq!(
        (lsn, units.len()),
        (8, 2),
        "LSNs 8 and 9, below the capacity of 10"
    );
    log.written(8);
    assert_eq!((log.durable(), log.idle()), (10, true));
}

#[test]
fn a_waiting_run_goes_at_its_length_at_its_wait_at_a_cut_at_an_ask_at_half_the_queue_and_at_a_close()
 {
    const WAIT: u64 = 1_000;
    let roomy = SuffixLimits {
        queue_blocks: 16,
        ..LIMITS
    };
    let waiting = |blocks: u64| {
        let mut log = opened((roomy, 40), (0, 40), 0);
        log.runs(4, WAIT);
        let mut slot = 0;
        while log.head() < blocks {
            log.append(10, &insert(slot, 8 * slot as u64)).unwrap();
            slot += 1;
        }
        log
    };
    let log = waiting(1);
    assert_eq!(log.due(), Some(10 + WAIT));
    assert!(!log.ready(10 + WAIT - 1) && log.ready(10 + WAIT));
    assert_eq!(waiting(3).due(), Some(10 + WAIT));
    assert_eq!(waiting(4).due(), Some(0), "the run's length");
    let mut log = waiting(1);
    assert_eq!(log.seal_cut(), 2);
    assert_eq!(log.due(), Some(0), "a cut");
    let mut log = waiting(1);
    log.ask();
    assert_eq!((log.head(), log.due()), (1, Some(0)), "an ask");
    let (lsn, units) = take_run(&mut log, 4).expect("the asked run");
    assert_eq!((lsn, units.len()), (0, 1));
    log.written(0);
    let mut slot = 100;
    while log.head() < 2 {
        log.append(20, &insert(slot, 8 * slot as u64)).unwrap();
        slot += 1;
    }
    assert_eq!(
        log.due(),
        Some(10 + WAIT),
        "the ask covered the blocks sealed ahead of it alone"
    );
    let mut log = waiting(1);
    log.close();
    assert_eq!(log.due(), Some(0), "a close");
    let mut log = opened((roomy, 40), (0, 40), 0);
    log.runs(64, WAIT);
    let mut slot = 0;
    while log.head() < 8 {
        assert!(log.due().is_none_or(|due| due > 0), "{} blocks", log.head());
        log.append(10, &insert(slot, 8 * slot as u64)).unwrap();
        slot += 1;
    }
    assert_eq!(log.due(), Some(0), "half the queue of 16 blocks");
    let mut log = waiting(1);
    log.runs(4, 0);
    assert_eq!(log.due(), Some(0), "a wait of zero");
}

/// The log under the row of `kind`, a volume or an instance NVMe drive: up to 16 sealed blocks a command, no wait, and
/// the kind's queue.
fn unwaited_log(kind: crate::bind::DeviceKind, first: u64, region: u64) -> SuffixLog {
    use crate::storage::device::AttachShape;
    let limits = SuffixLimits {
        flush_ns: AttachShape::suffix_flush_ns(kind),
        rest_ns: AttachShape::suffix_rest_ns(kind),
        queue_blocks: AttachShape::suffix_queue(kind),
        uncertified: 256,
        ..LIMITS
    };
    let mut log = opened((limits, region), (first, first + 256), first);
    log.runs(
        AttachShape::suffix_run(kind) as usize,
        AttachShape::suffix_wait_ns(kind),
    );
    log.joins(AttachShape::suffix_joins(kind));
    log
}

#[test]
fn on_ebs_and_on_nvme_a_command_goes_at_once_with_the_blocks_that_stand_sealed_16_at_the_most_and_one_is_outstanding()
 {
    use crate::bind::DeviceKind::{Ebs, Nvme};
    for kind in [Ebs, Nvme] {
        let mut log = unwaited_log(kind, 0, 1 << 10);
        assert_eq!(log.due(), None, "no block is sealed");
        sealed_blocks(&mut log, 1);
        assert!(log.ready(0), "one sealed block goes with no wait for more");
        let (lsn, units) = take_run(&mut log, 16).expect("the command of one block");
        assert_eq!((lsn, units.len()), (0, 1));
        sealed_blocks(&mut log, 20);
        assert!(!log.ready(u64::MAX), "one command is outstanding");
        assert_eq!(take_run(&mut log, 16), None, "one command is outstanding");
        log.written(0);
        assert!(log.ready(0));
        let (lsn, units) = take_run(&mut log, 64).expect("the command of 16 blocks");
        assert_eq!(
            (lsn, units.len()),
            (1, 16),
            "16 of the 20 sealed blocks, in a buffer that holds 64"
        );
        let named: Vec<u64> = (1..)
            .zip(&units)
            .map(|(lsn, unit)| lsn - command(lsn, &unit[..]))
            .collect();
        assert_eq!(named, Vec::from_iter(0..16), "distances 0 to 15");
        assert_eq!(log.durable(), 1, "no block of the command is durable yet");
        log.written(1);
        assert_eq!(
            log.durable(),
            17,
            "its completion moves the end over all 16"
        );
        let (lsn, units) = take_run(&mut log, 64).expect("the four blocks left");
        assert_eq!((lsn, units.len()), (17, 4));
        log.written(17);
        assert_eq!((log.durable(), log.idle()), (21, true));
    }
}

/// The volume's row where 16 sealed blocks stand across the region's end. A writer that lets a command run past the
/// last unit writes blocks behind the region, and one that sends the second range beside the first has two commands
/// out.
#[test]
fn a_command_ends_at_the_region_s_last_unit() {
    const REGION: u64 = 1 << 10;
    let first = 3 * REGION - 6;
    let mut log = unwaited_log(crate::bind::DeviceKind::Ebs, first, REGION);
    sealed_blocks(&mut log, 16);
    let (lsn, units) = take_run(&mut log, 16).expect("the blocks up to the region's last unit");
    assert_eq!((lsn, units.len()), (first, 6));
    let last = crate::failover::records::FIRST_SLOT_UNIT + REGION - 1;
    assert_eq!(log.unit(first + 5), Some(last), "the region's last unit");
    assert_eq!(take_run(&mut log, 16), None, "one command is outstanding");
    assert_eq!(log.durable(), first);
    log.written(first);
    assert_eq!(log.durable(), 3 * REGION);
    let (lsn, units) = take_run(&mut log, 16).expect("the blocks from the region's first unit");
    assert_eq!((lsn, units.len()), (3 * REGION, 10));
    let named = (lsn..)
        .zip(&units)
        .map(|(lsn, unit)| command(lsn, &unit[..]));
    assert!(
        named.eq([3 * REGION; 10]),
        "the second command names its own start"
    );
    log.written(lsn);
    assert_eq!((log.durable(), log.idle()), (first + 16, true));
}

/// A command of 16 blocks is in flight when its owner ends, and a start reads the region behind the reset that
/// ends the command. The start holds the certified end at the command's first LSN, since no completion moved the
/// durable end. Each of the 65,536 sets of blocks that can have landed reads as the tail at its first hole and
/// installs, in a first lap over fresh units and in a turned lap over the blocks of the lap before. The whole
/// command reads as written. A resend behind a posted error carries the first attempt's bytes, so a landing of both
/// attempts is one of those sets.
#[test]
fn each_landing_of_a_command_of_16_blocks_in_flight_at_its_owner_s_end_reads_as_the_tail_at_its_first_hole_and_its_resend_carries_the_same_bytes_or_none()
 {
    const REGION: u64 = 1 << 10;
    const BLOCKS: usize = 16;
    let ids =
        |entries: &[CaptureEntry]| -> Vec<Identity> { entries.iter().map(identity_of).collect() };
    let base: Vec<CaptureEntry> = (0..BLOCKS)
        .map(|slot| wide(slot, 8 * slot as u64, 1))
        .collect();
    let sent = |first: u64| {
        let mut log = unwaited_log(crate::bind::DeviceKind::Ebs, first, REGION);
        for entry in &base {
            log.append(5, &remove(entry, Cause::Evict)).unwrap();
            log.seal();
        }
        let (lsn, blocks) = take_run(&mut log, BLOCKS).expect("the command");
        assert_eq!((lsn, blocks.len()), (first, BLOCKS));
        (log, blocks)
    };
    let (_, lap) = sent(0);
    let mut replays = 0_u32;
    for first in [0, REGION] {
        let (mut log, blocks) = sent(first);
        assert_eq!(
            take_run(&mut log, BLOCKS),
            None,
            "no second attempt ahead of the command's posted end"
        );
        assert_eq!(log.durable(), first, "the command certifies no block");
        let under = |at: usize| match first {
            0 => Box::new([0_u8; UNIT_LEN]),
            _ => lap[at].clone(),
        };
        let mut read_back = |certified: u64, landed: u32| {
            replays += 1;
            let own = Suffix {
                session: SESSION,
                start: first,
                certified,
                end: first + BLOCKS as u64 + 2,
            };
            replay(
                (Crc32c::detect(), shard(), SESSION + 1),
                (&layout(REGION), &super::delta_replay_tests::limits()),
                base.clone(),
                first,
                &[own],
                |lsn, unit| {
                    let at = (lsn - first) as usize;
                    *unit = match at < BLOCKS && landed >> at & 1 == 1 {
                        true => *blocks[at],
                        false if at < BLOCKS => *under(at),
                        false => [0; UNIT_LEN],
                    };
                    true
                },
            )
            .unwrap()
        };
        for landed in 0..1_u32 << BLOCKS {
            let hole = landed.trailing_ones() as usize;
            let behind = u64::from((landed >> hole).count_ones());
            let row = format!("from LSN {first}, the landed blocks {landed:#018b}");
            let load = read_back(first, landed);
            let tails: Vec<u64> = load.report.tails.iter().map(|hole| hole.lsn).collect();
            assert_eq!(tails, [first + hole as u64], "{row}");
            assert!(load.report.damage.is_empty() && load.installable(), "{row}");
            assert_eq!(load.report.excluded, ids(&base[..hole]), "{row}");
            assert_eq!(load.entries, base[hole..], "{row}");
            let counted: Vec<(u64, u64)> = (behind > 0)
                .then_some((first + hole as u64, behind))
                .into_iter()
                .collect();
            assert_eq!(load.report.behind, counted, "{row}");
        }
        // The control: a start that took the reset for the command's posted success would hold the certified end
        // behind the command, where a block that did not land is damage.
        let certified = first + BLOCKS as u64;
        let load = read_back(certified, (1 << BLOCKS) - 1 - (1 << 7));
        let damage: Vec<u64> = load.report.damage.iter().map(|hole| hole.lsn).collect();
        assert_eq!((damage, load.installable()), (vec![first + 7], false));

        log.failed(first);
        assert_eq!(
            take_run(&mut log, BLOCKS - 1),
            None,
            "a buffer of 15 units holds no part of the failed command"
        );
        let (lsn, again) = take_run(&mut log, BLOCKS).expect("the resend");
        assert_eq!(lsn, first);
        assert!(
            again == blocks,
            "the resend carries the first attempt's 16 blocks byte for byte"
        );
        log.written(first);
        assert_eq!(log.durable(), first + BLOCKS as u64);
    }
    assert_eq!(replays, 2 * ((1 << BLOCKS) + 1));
}

/// The command that the log's own writer sends from LSN `first` over a region of 1,024 blocks, block `at` holding the
/// REMOVE of `base[at]`, and behind its completion the command of one block that removes `last`.
fn wide_limits() -> super::load_guard::LoadLimits {
    super::load_guard::LoadLimits {
        slot_count: 512,
        ..super::delta_replay_tests::limits()
    }
}

fn sent_commands(
    first: u64,
    base: &[CaptureEntry],
    last: &CaptureEntry,
) -> (Vec<Box<[u8; UNIT_LEN]>>, Box<[u8; UNIT_LEN]>) {
    let limits = SuffixLimits {
        queue_blocks: 1_100,
        uncertified: 2_048,
        ..LIMITS
    };
    let mut log = opened((limits, 1 << 10), (first, first + 512), first);
    log.runs(COMMAND_BLOCKS as usize, 0);
    for entry in base {
        log.append(5, &remove(entry, Cause::Evict)).unwrap();
        log.seal();
    }
    let (lsn, blocks) = take_run(&mut log, COMMAND_BLOCKS as usize).expect("the command");
    assert_eq!(
        (lsn, blocks.len()),
        (first, base.len()),
        "one command carries the sealed blocks"
    );
    log.written(first);
    log.append(5, &remove(last, Cause::Evict)).unwrap();
    log.seal();
    let (lsn, mut later) = take_run(&mut log, COMMAND_BLOCKS as usize).expect("the later command");
    assert_eq!((lsn, later.len()), (first + base.len() as u64, 1));
    (blocks, later.remove(0))
}

#[test]
fn commands_of_13_of_64_and_of_256_blocks_from_the_log_s_writer_read_as_the_tail_where_torn_and_as_damage_where_a_block_is_lost_under_a_later_command()
 {
    const REGION: u64 = 1 << 10;
    let zeros = || Box::new([0_u8; UNIT_LEN]);
    let ids =
        |entries: &[CaptureEntry]| -> Vec<Identity> { entries.iter().map(identity_of).collect() };
    let lsns = |holes: &[super::delta_replay::Hole]| -> Vec<u64> {
        holes.iter().map(|hole| hole.lsn).collect()
    };
    let last = wide(300, 3001, 1);
    let mut replays = 0;
    for n in [13, 16, 64, 256] {
        let base: Vec<CaptureEntry> = (0..n).map(|slot| wide(slot, 8 * slot as u64, 1)).collect();
        let (lap, lap_later) = sent_commands(0, &base, &last);
        for first in [0, REGION] {
            let (blocks, later) = match first {
                0 => (lap.clone(), lap_later.clone()),
                _ => sent_commands(first, &base, &last),
            };
            let under = |at: usize| match (first, at) {
                (0, _) => zeros(),
                (_, at) if at < n => lap[at].clone(),
                (_, at) if at == n => lap_later.clone(),
                _ => zeros(),
            };
            for (at, unit) in blocks.iter().enumerate() {
                let named = command(first + at as u64, &unit[..]);
                assert_eq!(
                    named, first,
                    "block {at} of {n} names its command's first LSN"
                );
            }
            assert_eq!(command(first + n as u64, &later[..]), first + n as u64);
            let own = Suffix {
                session: SESSION,
                start: first,
                certified: first,
                end: first + 512,
            };
            let mut read_back = |read: &dyn Fn(usize) -> Box<[u8; UNIT_LEN]>| {
                replays += 1;
                replay(
                    (Crc32c::detect(), shard(), SESSION),
                    (&layout(REGION), &wide_limits()),
                    base.clone(),
                    first,
                    &[own],
                    |lsn, unit| {
                        *unit = *read((lsn - first) as usize);
                        true
                    },
                )
                .unwrap()
            };
            for hole in 0..n {
                let rest: Vec<usize> = (hole + 1..n).collect();
                let alternate: Vec<usize> = rest.iter().copied().step_by(2).collect();
                let end: Vec<usize> = rest.last().copied().into_iter().collect();
                for landed in [rest.clone(), Vec::new(), alternate, end] {
                    let row = format!(
                        "a torn command of {n} blocks from LSN {first}, the first hole at block {hole}, \
                         {} landed behind it",
                        landed.len()
                    );
                    let load = read_back(&|at| match at < hole || landed.contains(&at) {
                        true => blocks[at].clone(),
                        false => under(at),
                    });
                    let at = first + hole as u64;
                    assert_eq!(lsns(&load.report.tails), [at], "{row}");
                    assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                    assert_eq!(load.report.excluded, ids(&base[..hole]), "{row}");
                    assert_eq!(load.entries, base[hole..], "{row}");
                    let counted: Vec<(u64, u64)> = (!landed.is_empty())
                        .then_some((at, landed.len() as u64))
                        .into_iter()
                        .collect();
                    assert_eq!(load.report.behind, counted, "{row}");
                }
            }
            for lost in 0..n {
                let mut flipped = blocks[lost].clone();
                flipped[UNIT_LEN / 2] ^= 0xFF;
                let gone = [zeros(), flipped, later.clone()];
                for (change, gone) in ["zeroed", "flipped", "the later command's block"]
                    .iter()
                    .zip(&gone)
                {
                    for followed in [true, false] {
                        let row = format!(
                            "a completed command of {n} blocks from LSN {first}, block {lost} {change}, a later \
                             command behind it: {followed}"
                        );
                        let load = read_back(&|at| match at {
                            at if at == lost => gone.clone(),
                            at if at < n => blocks[at].clone(),
                            at if at == n && followed => later.clone(),
                            at => under(at),
                        });
                        let at = first + lost as u64;
                        if followed {
                            assert_eq!(lsns(&load.report.damage), [at], "{row}");
                            assert!(load.report.tails.is_empty() && !load.installable(), "{row}");
                            let mut excluded = ids(&base[..lost]);
                            excluded.extend(ids(&base[lost + 1..]));
                            excluded.push(identity_of(&last));
                            assert_eq!(load.report.excluded, excluded, "{row}");
                        } else {
                            assert_eq!(lsns(&load.report.tails), [at], "{row}");
                            assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                            assert_eq!(load.report.excluded, ids(&base[..lost]), "{row}");
                            assert_eq!(
                                load.entries,
                                base[lost..],
                                "the removals of the lost block and of the {} written blocks behind it are gone, {row}",
                                n - 1 - lost
                            );
                            let behind = (n - 1 - lost) as u64;
                            let counted: Vec<(u64, u64)> =
                                (behind > 0).then_some((at, behind)).into_iter().collect();
                            assert_eq!(load.report.behind, counted, "{row}");
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        replays,
        2 * 10 * (13 + 16 + 64 + 256),
        "in a first lap and in a turned one: four landings behind each first hole of a torn command, and each block \
         lost three ways with and without a later command"
    );
}

#[test]
fn behind_a_failed_long_command_a_shorter_attempt_from_the_same_front_completes_and_the_old_block_that_landed_proves_no_damage_below_a_later_start()
 {
    const REGION: u64 = 1 << 10;
    const BLOCKS: usize = 5;
    let zeros = || Box::new([0_u8; UNIT_LEN]);
    let ids =
        |entries: &[CaptureEntry]| -> Vec<Identity> { entries.iter().map(identity_of).collect() };
    let lsns = |holes: &[super::delta_replay::Hole]| -> Vec<u64> {
        holes.iter().map(|hole| hole.lsn).collect()
    };
    let base: Vec<CaptureEntry> = (0..BLOCKS)
        .map(|slot| wide(slot, 8 * slot as u64, 1))
        .collect();
    let limits = SuffixLimits {
        queue_blocks: 144,
        uncertified: 256,
        ..LIMITS
    };
    let mut log = opened((limits, REGION), (0, 256), 0);
    log.runs(COMMAND_BLOCKS as usize, 0);
    for entry in &base {
        log.append(5, &remove(entry, Cause::Evict)).unwrap();
        log.seal();
    }
    let (lsn, long) = take_run(&mut log, COMMAND_BLOCKS as usize).expect("the long command");
    assert_eq!((lsn, long.len()), (0, BLOCKS));
    let old = BLOCKS - 1;
    assert_eq!(
        command(old as u64, &long[old][..]),
        0,
        "the long command's last block names the command's first LSN"
    );
    log.failed(0);
    assert_eq!(
        take_run(&mut log, 2),
        None,
        "this build's writer sends no shorter attempt: an earlier build's did, and its journals are read"
    );
    let mut earlier = opened((limits, REGION), (0, 256), 0);
    earlier.runs(COMMAND_BLOCKS as usize, 0);
    for entry in &base {
        earlier.append(5, &remove(entry, Cause::Evict)).unwrap();
        earlier.seal();
    }
    let (lsn, short) = take_run(&mut earlier, 2).expect("a shorter attempt");
    assert_eq!(lsn, 0, "the shorter attempt starts at the same front");
    assert_eq!(
        short[..],
        long[..2],
        "and carries the bytes of the long command's first two blocks"
    );
    earlier.written(0);
    assert_eq!(earlier.durable(), 2, "blocks 0 and 1 are durable");
    let (lsn, later) = take_run(&mut earlier, 1).expect("the next command");
    assert_eq!((lsn, command(2, &later[0][..])), (2, 2));
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 256,
    };
    let read_back = |read: &dyn Fn(usize) -> Box<[u8; UNIT_LEN]>| {
        replay(
            (Crc32c::detect(), shard(), SESSION),
            (&layout(REGION), &super::delta_replay_tests::limits()),
            base.clone(),
            0,
            &[own],
            |lsn, unit| {
                *unit = *read(lsn as usize);
                true
            },
        )
        .unwrap()
    };
    let lost = |at: usize| match at {
        0 => short[0].clone(),
        at if at == old => long[old].clone(),
        _ => zeros(),
    };
    let torn = |at: usize| match at {
        0 | 4 => long[at].clone(),
        _ => zeros(),
    };
    assert!(
        (0..=BLOCKS).all(|at| lost(at) == torn(at)),
        "the failed command's last block, the shorter attempt's block 0 and its lost block 1 leave the medium of \
         a failed long command that landed its blocks 0 and 4"
    );
    let load = read_back(&lost);
    assert_eq!(lsns(&load.report.tails), [1]);
    assert!(
        load.report.damage.is_empty() && load.installable(),
        "the old block names LSN 0, which is no start above the hole at 1: the hole reads as the tail"
    );
    assert_eq!(load.report.excluded, ids(&base[..1]));
    assert_eq!(
        load.entries,
        base[1..],
        "the removal of the lost block is gone, and the old block behind the hole removes nothing"
    );
    assert_eq!(load.report.behind, [(1, 1)]);
    let load = read_back(&|at| match at {
        2 => later[0].clone(),
        at => lost(at),
    });
    assert_eq!(
        lsns(&load.report.damage),
        [1],
        "the next command's block names LSN 2, a start above the hole, so block 1 was durable"
    );
    assert!(load.report.tails.is_empty() && !load.installable());
}

#[test]
fn a_build_that_reads_run_forms_0_to_1_reads_this_writer_s_command_as_damage_from_its_second_block_and_a_command_of_one_as_before()
 {
    let crc = Crc32c::detect();
    let limits = SuffixLimits {
        queue_blocks: 144,
        uncertified: 256,
        ..LIMITS
    };
    for (kinds, run, damaged) in [("hdd", COMMAND_BLOCKS as usize, 12), ("ebs and nvme", 1, 0)] {
        let mut log = opened((limits, 1 << 10), (0, 256), 0);
        log.runs(run, 0);
        sealed_blocks(&mut log, 13);
        let (mut commands, mut holes) = (Vec::new(), Vec::new());
        while let Some((first, units)) = take_run(&mut log, COMMAND_BLOCKS as usize) {
            commands.push((first, units.len()));
            for (lsn, unit) in (first..).zip(&units) {
                let parts = decode(crc, block(lsn), SESSION, &unit[..], Vec::new());
                assert_eq!(
                    parts.map(|parts| parts.len()),
                    Ok(1),
                    "{kinds}: this build reads block {lsn}"
                );
                assert!(
                    verifies(crc, BlockWrite::Atomic, block(lsn), SESSION, &unit[..]),
                    "{kinds}: block {lsn} passes the identity and crc checks of either build"
                );
                match earlier_parts(&unit[UNIT_LEN - room()..]) {
                    Ok(1) => {}
                    Err(BlockHole::Content) => holes.push(lsn),
                    other => panic!("{kinds}: block {lsn} reads {other:?} at the earlier build"),
                }
            }
            log.written(first);
        }
        let sent: Vec<(u64, usize)> = match run {
            1 => (0..13).map(|lsn| (lsn, 1)).collect(),
            _ => vec![(0, 13)],
        };
        assert_eq!(commands, sent, "{kinds}");
        assert_eq!(
            holes,
            Vec::from_iter(1..=damaged),
            "{kinds}: the earlier build reads a content hole in each block behind its command's first, a hole in a \
             block that passed its identity and crc checks, which that build classes as damage on every kind"
        );
    }
}

/// What a publication reads of the log ahead of its record, by the cause that would refuse a record of the widest
/// body. A full queue, the uncertified bound, the reserved end and the capacity each read a wait, and the write,
/// the certification, the extension or the raised floor that returns the room moves the room stamp. A reserved end
/// at the tenure's bound and a closed log read no wait, so the record's own refusal answers at once; the close
/// moves the stamp. A reading that waits at the bound holds a fill to its deadline for room that no step of this
/// tenure returns, and a stamp that stands across a returned room leaves the waiting fill unvisited.
#[test]
fn a_publication_waits_for_room_that_a_write_a_certification_an_extension_or_a_raised_floor_returns_and_for_no_other()
 {
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
        rest_ns: 50_000_000,
    };
    let sealed = |log: &mut SuffixLog| {
        let head = log.head();
        assert!(log.append(0, &insert(head as usize, 8 * head)).is_ok());
        log.seal();
    };
    assert_eq!(widest_span(), 5);
    // The queue: three pending blocks, the open one and five more are nine, over a queue of 8.
    let mut log = opened((limits, 1_027), (0, 1_024), 0);
    assert!(!log.awaits_room(), "an idle log holds the room");
    for _ in 0..3 {
        sealed(&mut log);
    }
    let stamp = log.room_stamp();
    assert!(log.awaits_room(), "three blocks pending under a queue of 8");
    write_next(&mut log);
    assert!(!log.awaits_room(), "two blocks pending");
    assert_ne!(log.room_stamp(), stamp, "a completed write moves the stamp");
    // The uncertified bound: six blocks past the certified end hold one widest record at head 0 and none at 1.
    let narrow = SuffixLimits {
        uncertified: 6,
        ..limits
    };
    let mut log = opened((narrow, 1_027), (0, 1_024), 0);
    sealed(&mut log);
    write_next(&mut log);
    let stamp = log.room_stamp();
    assert!(log.awaits_room(), "head 1 under 6 uncertified blocks");
    log.certified(1);
    assert!(!log.awaits_room(), "the certified end at 1");
    assert_ne!(log.room_stamp(), stamp, "a certification moves the stamp");
    // The reserved end: five blocks hold no widest record, six hold one.
    let mut log = opened((limits, 1_027), (0, 5), 0);
    let stamp = log.room_stamp();
    assert!(log.awaits_room(), "five reserved blocks");
    log.extend(6);
    assert!(!log.awaits_room(), "six reserved blocks");
    assert_ne!(log.room_stamp(), stamp, "an extension moves the stamp");
    // The capacity: a region of 20 blocks over a floor of 4 ends at 24, six blocks under the tenure's bound of 30.
    let mut log = opened((limits, 20), (10, 24), 4);
    for _ in 10..19 {
        sealed(&mut log);
        write_next(&mut log);
        log.certified(log.durable());
    }
    assert_eq!((log.head(), log.recorded().end, log.bound()), (19, 24, 30));
    let stamp = log.room_stamp();
    assert!(
        log.awaits_room(),
        "head 19 under the capacity 24: a raised floor returns the room"
    );
    log.covered(10);
    log.extend(30);
    assert!(!log.awaits_room(), "the reserved end at 30");
    assert_ne!(log.room_stamp(), stamp);
    // The tenure's bound: the reserved end stands at it, so no step of this tenure returns room.
    for _ in 19..26 {
        sealed(&mut log);
        write_next(&mut log);
        log.certified(log.durable());
    }
    assert_eq!((log.head(), log.recorded().end), (26, 30));
    assert!(!log.admits_puts(1), "three blocks under the bound");
    assert!(
        !log.awaits_room(),
        "the wrong form waits under the tenure's bound"
    );
    refused(&mut log, 1, &widest(), SuffixRefusal::Exhausted);
    // A closed log: the record's refusal is `Closed`, and the close moves the stamp.
    let mut log = opened((limits, 1_027), (0, 5), 0);
    let stamp = log.room_stamp();
    assert!(log.awaits_room());
    log.close();
    assert!(!log.awaits_room(), "the wrong form waits at a closed log");
    assert_ne!(log.room_stamp(), stamp, "the close moves the stamp");
    assert_eq!(log.append(1, &widest()), Err(SuffixRefusal::Closed));
}

#[test]
fn a_publication_waits_for_a_required_log_to_open_and_for_neither_an_unrequired_nor_a_closed_one() {
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
        rest_ns: 50_000_000,
    };
    let reads = |log: &mut SuffixLog| (log.awaits_room(), log.room_stamp() & 0b111);
    const SHORT: u16 = 0b001;
    const CLOSED: u16 = 0b010;
    const SPENT: u16 = 0b100;
    let mut log = SuffixLog::default();
    assert_eq!(
        reads(&mut log),
        (false, CLOSED),
        "an unrequired log records nothing, so a publication passes it at once"
    );
    log.hold(true);
    let held = log.room_stamp();
    assert_eq!(
        reads(&mut log),
        (true, SHORT | CLOSED),
        "the wrong form reads a log that has not opened as one that closed for good"
    );
    log.hold(false);
    assert_eq!(reads(&mut log), (false, CLOSED), "the pass ended its hold");
    assert_ne!(log.room_stamp(), held, "the hold's end moves the stamp");
    let mut log = opened((limits, 1_027), (0, 1_024), 0);
    assert_eq!(reads(&mut log), (false, 0), "the log opened with room");
    assert_ne!(log.room_stamp(), held, "the open moves the stamp");
    log.close();
    assert!(log.required(), "premise: a closed log stays required");
    assert_eq!(
        reads(&mut log),
        (false, SPENT | CLOSED),
        "the wrong form waits at a log that closed behind its open"
    );
}

#[test]
fn a_command_carries_at_most_256_blocks_at_distances_up_to_255_and_ends_at_the_region_s_last_unit()
{
    let limits = SuffixLimits {
        queue_blocks: 1_100,
        uncertified: 2_048,
        ..LIMITS
    };
    let mut log = opened((limits, 1 << 10), (0, 512), 0);
    log.runs(1_000, 0);
    sealed_blocks(&mut log, 257);
    let (lsn, units) = take_run(&mut log, 300).expect("the command");
    assert_eq!(
        (lsn, units.len()),
        (0, 256),
        "of 257 sealed blocks one command carries 256"
    );
    for distance in [0_u64, 63, 64, 255] {
        let unit = &units[distance as usize][..];
        assert_eq!(command(distance, unit), 0, "distance {distance}");
        let parts = decode(Crc32c::detect(), block(distance), SESSION, unit, Vec::new());
        assert_eq!(parts.map(|parts| parts.len()), Ok(1), "distance {distance}");
    }
    log.written(0);
    assert_eq!(log.durable(), 256);
    let (lsn, units) = take_run(&mut log, 300).expect("the 257th block");
    assert_eq!((lsn, units.len()), (256, 1));
    assert_eq!(command(256, &units[0][..]), 256, "it names its own command");
    log.written(256);

    let mut log = opened((limits, 2_048), (1_900, 1_900 + 2_048), 1_900);
    log.turns();
    log.runs(256, 0);
    sealed_blocks(&mut log, 300);
    let first = crate::failover::records::FIRST_SLOT_UNIT;
    assert_eq!(
        [2_047, 2_048].map(|lsn| log.unit(lsn)),
        [first + 2_047, first].map(Some),
        "premise: LSN 2,048 lies on the region's first unit"
    );
    let (lsn, units) = take_run(&mut log, 256).expect("the blocks up to the region's last unit");
    assert_eq!((lsn, units.len()), (1_900, 148));
    log.written(1_900);
    let (lsn, units) = take_run(&mut log, 256).expect("the blocks from the region's first unit");
    assert_eq!((lsn, units.len()), (2_048, 152));
    assert_eq!(command(2_048 + 151, &units[151][..]), 2_048);
    log.written(2_048);
    assert_eq!((log.durable(), log.idle()), (2_200, true));
}

#[test]
fn every_subset_of_the_four_parts_of_a_command_of_256_blocks_whole_or_torn_reads_as_the_tail_at_the_lowest_block_that_did_not_land()
 {
    const REGION: u64 = 1 << 10;
    const N: usize = 256;
    const PART: usize = 64;
    let zeros = || Box::new([0_u8; UNIT_LEN]);
    let ids =
        |entries: &[CaptureEntry]| -> Vec<Identity> { entries.iter().map(identity_of).collect() };
    let base: Vec<CaptureEntry> = (0..N).map(|slot| wide(slot, 8 * slot as u64, 1)).collect();
    let (blocks, _) = sent_commands(0, &base, &wide(300, 3001, 1));
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 512,
    };
    let mut rows = 0;
    for landed in 0_usize..16 {
        for torn in [None, Some(17), Some(63)] {
            for tears in 0..4 {
                let lands = |at: usize| {
                    let part = at / PART;
                    let whole = landed >> part & 1 == 1;
                    let cut = torn.filter(|_| part == tears);
                    whole && cut.is_none_or(|cut| at % PART < cut)
                };
                let absent = torn.is_some() && landed >> tears & 1 == 0;
                if absent || torn.is_none() && tears > 0 {
                    continue;
                }
                rows += 1;
                let row = format!("parts {landed:04b}, part {tears} torn at {torn:?}");
                let load = replay(
                    (Crc32c::detect(), shard(), SESSION),
                    (&layout(REGION), &wide_limits()),
                    base.clone(),
                    0,
                    &[own],
                    |lsn, unit| {
                        let at = lsn as usize;
                        *unit = match at < N && lands(at) {
                            true => *blocks[at],
                            false => *zeros(),
                        };
                        true
                    },
                )
                .unwrap();
                let hole = (0..N).find(|at| !lands(*at)).unwrap_or(N);
                let behind = (hole..N).filter(|at| lands(*at)).count() as u64;
                let tails: Vec<u64> = load.report.tails.iter().map(|hole| hole.lsn).collect();
                assert_eq!(tails, [hole as u64], "{row}");
                assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                assert_eq!(load.report.excluded, ids(&base[..hole]), "{row}");
                assert_eq!(load.entries, base[hole..], "{row}");
                let counted: Vec<(u64, u64)> = (behind > 0)
                    .then_some((hole as u64, behind))
                    .into_iter()
                    .collect();
                assert_eq!(load.report.behind, counted, "{row}");
            }
        }
    }
    assert_eq!(
        rows,
        16 + 2 * 32,
        "each subset whole, and each landed part torn at two blocks"
    );
}

#[test]
fn a_build_that_reads_run_forms_0_to_2_reads_a_command_of_256_blocks_as_a_content_hole_from_its_65th_block()
 {
    let crc = Crc32c::detect();
    let limits = SuffixLimits {
        queue_blocks: 1_100,
        uncertified: 2_048,
        ..LIMITS
    };
    let mut log = opened((limits, 1 << 10), (0, 512), 0);
    log.runs(256, 0);
    sealed_blocks(&mut log, 256);
    let (_, units) = take_run(&mut log, 256).expect("the command");
    let mut refused = Vec::new();
    for (lsn, unit) in (0_u64..).zip(&units) {
        assert!(verifies(
            crc,
            BlockWrite::Atomic,
            block(lsn),
            SESSION,
            &unit[..]
        ));
        let payload = &unit[UNIT_LEN - room()..];
        if u64::from(payload[9]) >= 64 {
            refused.push(lsn);
        }
    }
    assert_eq!(
        refused,
        Vec::from_iter(64..256),
        "the distances a form 2 reader refuses"
    );
}

/// The greatest time in microseconds from a fill's acknowledgment to the completion of its block's write, for a log
/// under the volume's row whose first block has LSN `from`. Each of `bursts` gives a time and the evicting fills that
/// come at it. A write takes `write_us`, and the writer polls each 10 microseconds.
fn oldest_us(from: u64, write_us: u64, bursts: &[(u64, u64)]) -> u64 {
    let mut log = unwaited_log(crate::bind::DeviceKind::Ebs, from, 1 << 10);
    log.turns();
    let mut acked = std::collections::VecDeque::<(u64, u64)>::new();
    let (mut now, mut oldest, mut out) = (0, 0, None::<(u64, u64)>);
    while now <= bursts.last().map_or(0, |burst| burst.0) || !acked.is_empty() {
        if let Some((lsn, _)) = out.take_if(|(_, ends)| *ends <= now) {
            log.written(lsn);
            while let Some((_, at)) = acked.pop_front_if(|(block, _)| *block < log.durable()) {
                oldest = oldest.max(now - at);
            }
        }
        let fills = bursts.iter().filter(|(at, _)| *at == now);
        for _ in 0..fills.map(|(_, fills)| fills).sum() {
            log.append(now * 1_000, &remove(&wide(0, 8, 1), Cause::Evict))
                .unwrap();
            log.append(now * 1_000, &Record::Insert(wide(1, 9, 1)))
                .unwrap();
            acked.push_back((log.last_block(), now));
        }
        log.flush_due(now * 1_000);
        if log.ready(now * 1_000)
            && let Some((lsn, _)) = take_run(&mut log, 16)
        {
            out = Some((lsn, now + write_us));
        }
        now += 10;
    }
    oldest
}

/// The first burst fills one block, which the writer sends alone.
#[test]
fn a_burst_two_blocks_ahead_of_the_region_s_turn_is_durable_within_2_ms_and_two_writes() {
    let ages =
        [400, 670, 1_000].map(|write_us| oldest_us((1 << 10) - 2, write_us, &[(0, 24), (10, 430)]));
    assert_eq!(
        ages,
        [2_000 + 400, 4 * 670 - 10, 4 * 1_000 - 10],
        "the interval and two writes allow 2,800, 3,340 and 4,000. Four commands carry 1, 1, 16 and the rest. At \
         400 us the open block is younger than 2 ms as the fourth leaves, and it goes alone at 2 ms. A fourth \
         command with no aged open block in it gives 3,340 and 4,990 at the longer writes"
    );
}

#[test]
fn no_two_bursts_that_the_queue_of_32_takes_age_past_2_ms_and_two_writes_at_1_ms_a_write_or_less() {
    let bursts = [
        (1, 740),
        (24, 1),
        (24, 400),
        (24, 720),
        (400, 340),
        (700, 40),
    ];
    for from in (1..=18).map(|ahead| (1 << 10) - ahead) {
        for write_us in [400, 670, 1_000] {
            for ((first, second), at) in
                (bursts.into_iter()).flat_map(|pair| [(pair, 10), (pair, write_us / 20 * 10)])
            {
                let age = oldest_us(from, write_us, &[(0, first), (at, second)]);
                assert!(
                    age <= 2_000 + 2 * write_us,
                    "{first} fills from block {from} on and {second} at {at} us, under writes of {write_us} us: \
                     {age} us"
                );
            }
        }
    }
}

#[test]
fn an_open_block_goes_with_a_command_once_its_interval_passed_and_crosses_no_turn() {
    use crate::bind::DeviceKind::{Ebs, Nvme};
    const AGED: u64 = 5 + 2_000_000;
    let record = |log: &mut SuffixLog, now: u64| log.append(now, &insert(63, 504)).map(drop);
    let mut taken = Vec::new();
    let mut take = |log: &mut SuffixLog| {
        let (lsn, units) = take_run(log, 16).expect("a command");
        taken.push((lsn, units.len()));
        units
    };
    let mut log = unwaited_log(Ebs, 0, 1 << 10);
    sealed_blocks(&mut log, 3);
    record(&mut log, 5).unwrap();
    log.flush_due(AGED - 1);
    let first = take(&mut log);
    log.failed(0);
    log.flush_due(AGED);
    assert!(
        take(&mut log) == first,
        "the resend is the failed command's three blocks"
    );
    log.written(0);
    assert_eq!(log.head(), 3, "block 3 is open");
    log.flush_due(AGED);
    record(&mut log, AGED).unwrap();
    log.flush_due(AGED + 1);
    take(&mut log);
    assert_eq!(log.head(), 4, "block 4 is younger than the interval");

    let region = 1 << 10;
    for (kind, from) in [(Ebs, 5), (Ebs, region - 17), (Nvme, 5)] {
        let mut log = unwaited_log(kind, from, region);
        sealed_blocks(&mut log, 17);
        record(&mut log, 5).unwrap();
        for lsn in [from, from + 16] {
            log.flush_due(AGED);
            take(&mut log);
            log.written(lsn);
        }
    }
    assert_eq!(
        taken,
        [
            (0, 3),
            (0, 3),
            (3, 1),
            (5, 16),
            (21, 2),
            (region - 17, 16),
            (region - 1, 1),
            (5, 16),
            (21, 1)
        ],
        "on `ebs` the aged block goes with the 17th sealed block. It stays open at the region's last unit and on \
         `nvme`"
    );
}

#[test]
fn an_open_block_older_than_its_interval_goes_with_no_command_ahead_of_its_pace() {
    let appended = FIRST_NS + 1_000_000;
    for (pass_ns, rest_ns) in [(PASS_NS / 5, VOLUME_NS), (PASS_NS, CHARGE_NS)] {
        for (at, blocks) in [(appended + rest_ns - 1, 1), (appended + rest_ns, 2)] {
            let mut log = paced_on_a_volume(pass_ns);
            log.runs(16, 0);
            log.joins(true);
            log.append(appended, &insert(300, 2_400)).unwrap();
            log.seal();
            log.append(appended, &insert(301, 2_408)).unwrap();
            log.flush_due(at);
            let taken = take_run(&mut log, 16).map(|(lsn, units)| (lsn, units.len()));
            assert_eq!(taken, Some((300, blocks)), "a pass of {pass_ns} ns, {at}");
        }
    }
}

/// The region ends 48 blocks ahead. One block leaves alone, a burst seals 18 behind it, and as the third command leaves with
/// what the second left behind, a burst of 29 blocks comes: 16 of them, those up to the region's last unit, and the rest.
/// The last records wait for the command that is out and for three more.
#[test]
fn a_queue_that_leaves_in_four_commands_at_the_region_s_turn_holds_the_claim_at_1_ms_a_write_and_not_at_2_ms()
 {
    let ages = [400, 1_000, 2_000].map(|write_us| {
        let bursts = [(0, 24), (10, 420), (2 * write_us + 10, 680)];
        oldest_us((1 << 10) - 48, write_us, &bursts)
    });
    assert_eq!(
        ages,
        [2_000 + 400, 4 * 1_000 - 10, 4 * 2_000 - 10],
        "the interval and two writes are 2,800, 4,000 and 6,000: four writes stand inside them at 1 ms a write and \
         pass them at 2 ms. At 400 us the open block goes alone at its 2 ms"
    );
}

#[test]
fn a_hastened_block_goes_with_the_command_that_carries_the_last_block_sealed_ahead_of_it() {
    use crate::bind::DeviceKind::Ebs;
    for (hastened, blocks) in [(false, 1), (true, 2)] {
        let mut log = unwaited_log(Ebs, 0, 1 << 10);
        sealed_blocks(&mut log, 1);
        log.append(5, &remove(&wide(1, 8, 1), Cause::Evict))
            .unwrap();
        if hastened {
            log.hasten(1);
        }
        log.flush_due(6);
        let taken = take_run(&mut log, 16).map(|(lsn, units)| (lsn, units.len()));
        assert_eq!(taken, Some((0, blocks)), "hastened: {hastened}");
    }
}

/// Draws records, writes, ends and floors over logs of 128 blocks that turn and keep INVALIDATE-ROOM. `alone` counts, for each field of the published state, the records that move that field alone and a published word with it, so a state that omits a field fails the case.
#[test]
fn a_record_that_leaves_the_published_state_moves_no_published_word() {
    let limits = SuffixLimits {
        queue_blocks: 16,
        uncertified: 64,
        ..LIMITS
    };
    let words = |log: &SuffixLog| (log.due(), log.ends_stamp(), log.room_stamp());
    let mut rng = SplitMix64::new(0x05EE_D0FA_C0DE);
    let mut unit = Box::new([0; UNIT_LEN]);
    let (mut stood, mut alone, mut now) = (0, [0; 3], 0);
    for round in 0..200 {
        let mut log = opened((limits, 128), (0, 128), 0);
        log.turns();
        log.runs(4, [0, 1_000_000][round % 2]);
        log.paces(1_000_000, 8);
        for _ in 0..400 {
            now += rng.below(3) * 10_000_000;
            let old = wide(rng.below(64) as usize, 0, 1);
            let record = match rng.below(12) {
                0 => widest(),
                1..=3 => remove(&old, Cause::Invalidate),
                4..=6 => remove(&old, Cause::Evict),
                _ => insert(1, 8),
            };
            let (state, before) = (log.published_state(), words(&log));
            let appended = log.append(now, &record).is_ok();
            let (left, after) = (log.published_state(), words(&log));
            if left == state {
                assert_eq!(after, before, "{record:?} in round {round}");
                stood += u32::from(appended);
            } else if after != before {
                let fields = [left.0 != state.0, left.1 != state.1, left.2 != state.2];
                if fields.iter().filter(|moved| **moved).count() == 1 {
                    let field = fields.iter().position(|moved| *moved).unwrap();
                    alone[field] += 1;
                }
            }
            match rng.below(256) {
                0..=127 => {
                    if let Some(lsn) = log.take(&mut unit) {
                        log.written(lsn);
                    }
                }
                128..=159 => log.certified(u64::MAX),
                160 => {
                    log.covered(log.durable().saturating_sub(rng.below(32)));
                    log.extend(u64::MAX);
                }
                161..=168 => log.hasten(log.head()),
                169..=216 => log.flush_due(now),
                _ => {
                    log.seal_cut();
                }
            }
        }
    }
    assert!(stood > 1_000, "{stood} records left the state");
    assert!(alone.iter().all(|moved| *moved > 0), "{alone:?}");
}
