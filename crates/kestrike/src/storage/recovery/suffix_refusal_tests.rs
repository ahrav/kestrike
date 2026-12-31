//! The order of the suffix appender's refusals: `SuffixLog::record` refuses `Closed`, `Body`, `Exhausted`, `Capacity`, `Reserved`, `Uncertified`, `Queue`, then `Stalled`, and each refusal leaves the log unchanged.
//! `Body` is the refusal of a record that never fits, so a caller that retries the other refusals must not see one of them for such a record.
//!
//! Each test builds one log state in which two adjacent refusals of that order both have their cause, asserts both causes from the log's own getters, and asserts that `record` answers with the earlier one.
//! Where the earlier cause can be cleared, the test clears it and the later refusal follows; where it cannot, a twin log that differs only in the limit behind the earlier cause shows the later one.
//! After every refusal the log's head, recorded suffix, durable end, the next block its writer would take and its whole `Debug` state are as before.
//! The last cure of each test is followed by an append that is admitted.
//!
//! The last test is the edge of `Body`: on an empty log whose queue bound and region are larger than the record, a record spanning exactly the uncertified bound, and one spanning more, refuse `Body`, not the retryable `Uncertified`; a one-block record is then admitted, and with one more uncertified block the wide record is admitted.

use super::delta::{Record, UNIT_LEN};
use super::delta_tests::wide;
use super::durable::position;
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::suffix_tests::{opened, take, widest, write_next};
use crate::failover::records::Suffix;

const FLUSH_NS: u64 = 100_000_000;
const OLDEST_NS: u64 = 1_000_000_000;

/// An uncertified bound no test's head reaches.
const UNBOUNDED: u64 = 1 << 40;

fn limits(queue_blocks: usize, uncertified: u64) -> SuffixLimits {
    SuffixLimits {
        flush_ns: FLUSH_NS as u32,
        queue_blocks,
        oldest_ns: OLDEST_NS,
        uncertified,
        rest_ns: 50_000_000,
    }
}

/// A record of one block.
fn narrow(at: u64) -> Record {
    Record::Insert(wide(0, 8 * at, 1))
}

/// `SuffixLog::record` for `record`, with the frame the record's change computes for itself, so the
/// answer on a closed log is `record`'s own and not `frame`'s.
fn append(log: &mut SuffixLog, now: u64, record: &Record) -> Result<u64, SuffixRefusal> {
    let frame = record
        .change()
        .frame(log.short_in(), &mut Vec::new())
        .expect("premise: the record has a body");
    log.record(now, record.change(), frame)
}

/// The blocks `widest` spans past the block it starts in when that block is empty, measured on a log
/// whose bounds are all far away.
fn widest_span() -> u64 {
    let mut probe = opened((limits(64, UNBOUNDED), 100), (0, 100), 0);
    let last =
        append(&mut probe, 0, &widest()).expect("premise: a roomy log admits the wide record");
    let span = (0..64)
        .find(|&blocks| position(blocks, 0) == last)
        .expect("premise: the wide record ends within the probe's queue");
    assert!(
        span >= 2,
        "premise: the wide record spans blocks, found {span}"
    );
    span
}

/// What a refusal must leave as it was.
struct Observed {
    head: u64,
    recorded: Suffix,
    durable: u64,
    /// The block the writer would take next, with its encoded unit, given back as a failed write.
    next: Option<(u64, Box<[u8; UNIT_LEN]>)>,
    whole: String,
}

fn observed(log: &mut SuffixLog) -> Observed {
    let next = take(log);
    if let Some((lsn, _)) = &next {
        log.failed(*lsn);
    }
    Observed {
        head: log.head(),
        recorded: log.recorded(),
        durable: log.durable(),
        next,
        whole: format!("{log:?}"),
    }
}

/// Appends `record` at `now` and asserts that `record` answers `refusal` and leaves the log unchanged.
fn refused(log: &mut SuffixLog, now: u64, record: &Record, refusal: SuffixRefusal) {
    let before = observed(log);
    let answer = append(log, now, record);
    let after = observed(log);
    assert_eq!(answer, Err(refusal));
    assert_eq!(
        (after.head, after.recorded, after.durable),
        (before.head, before.recorded, before.durable),
        "{refusal:?} leaves the head, the recorded suffix and the durable end"
    );
    assert!(
        after.next == before.next,
        "{refusal:?} leaves the next taken block"
    );
    assert!(
        after.whole == before.whole,
        "{refusal:?} changes nothing: {} became {}",
        before.whole,
        after.whole
    );
}

/// Appends one one-block record to each of `blocks` blocks from the head, at times `0..blocks`, and
/// seals each.
fn fill(log: &mut SuffixLog, blocks: u64) {
    for now in 0..blocks {
        let lsn = log.head();
        assert_eq!(append(log, now, &narrow(lsn)), Ok(position(lsn, 0)));
        assert_eq!(log.seal_cut(), lsn + 1);
    }
}

#[test]
fn a_closed_log_refuses_closed_before_body() {
    let span = widest_span();
    // The record never fits this log: it spans more blocks than the uncertified bound holds.
    let mut log = opened((limits(span as usize + 4, 2), span + 8), (0, span + 8), 0);
    refused(&mut log, 0, &widest(), SuffixRefusal::Body);
    log.close();
    refused(&mut log, 0, &widest(), SuffixRefusal::Closed);
    refused(&mut log, 0, &narrow(0), SuffixRefusal::Closed);
    // A log that never opened refuses the same way.
    let mut unopened = SuffixLog::default();
    refused(&mut unopened, 0, &widest(), SuffixRefusal::Closed);
}

#[test]
fn a_record_that_never_fits_refuses_body_before_exhausted() {
    let span = widest_span();
    let (start, region) = (0, span + 1);
    let state = |uncertified| {
        let mut log = opened(
            (limits(span as usize + 4, uncertified), region),
            (start, start + region),
            start,
        );
        fill(&mut log, 1);
        log
    };
    // Both causes hold: the record spans at least the uncertified bound, and from the head its last
    // block would lie at the tenure's bound of `start + J`.
    let mut log = state(2);
    assert!(span >= 2 && span < region);
    assert!(log.head() + span >= start + region);
    refused(&mut log, 0, &widest(), SuffixRefusal::Body);
    // The twin whose uncertified bound holds the record refuses for the tenure's bound.
    let mut twin = state(UNBOUNDED);
    assert_eq!(twin.head(), log.head());
    refused(&mut twin, 0, &widest(), SuffixRefusal::Exhausted);
    // A one-block record is admitted by both.
    let head = log.head();
    assert_eq!(append(&mut log, 1, &narrow(head)), Ok(position(head, 0)));
    assert_eq!(append(&mut twin, 1, &narrow(head)), Ok(position(head, 0)));
}

#[test]
fn the_tenure_bound_refuses_exhausted_before_capacity() {
    let (start, region) = (2, 3);
    let mut log = opened(
        (limits(4, UNBOUNDED), region),
        (start, start + region),
        start,
    );
    fill(&mut log, region - 1);
    // One block below the bound a record is admitted.
    let head = log.head();
    assert_eq!(append(&mut log, 2, &narrow(head)), Ok(position(head, 0)));
    assert_eq!(log.seal_cut(), start + region);
    // Both causes hold: the head is the tenure's bound and the capacity.
    assert_eq!(log.head(), start + region);
    assert_eq!(log.capacity(), start + region);
    refused(&mut log, 2, &narrow(5), SuffixRefusal::Exhausted);
    // No floor and no extension clears it.
    log.covered(u64::MAX);
    log.extend(u64::MAX);
    assert_eq!(log.capacity(), start + region);
    refused(&mut log, 2, &narrow(5), SuffixRefusal::Exhausted);
}

#[test]
fn the_capacity_refuses_before_the_reserved_end() {
    // The predecessor's history from floor 0 fills the region, so the successor at 8 has no capacity.
    let (start, region) = (8, 8);
    let mut log = opened((limits(4, UNBOUNDED), region), (start, 12), 0);
    // Both causes hold: the head is the capacity and the reserved end, below the tenure's bound.
    assert_eq!(log.head(), start);
    assert_eq!(log.capacity(), start);
    assert_eq!(log.recorded().end, start);
    assert!(log.head() < start + region);
    refused(&mut log, 0, &narrow(0), SuffixRefusal::Capacity);
    // A settled floor at the start clears the capacity alone.
    log.covered(start);
    assert_eq!(log.capacity(), start + region);
    assert_eq!(log.recorded().end, start);
    refused(&mut log, 0, &narrow(0), SuffixRefusal::Reserved);
    log.extend(12);
    assert_eq!(append(&mut log, 0, &narrow(0)), Ok(position(start, 0)));
}

#[test]
fn the_reserved_end_refuses_before_the_uncertified_bound() {
    let uncertified = 2;
    let (start, region) = (4, 20);
    let mut log = opened((limits(8, uncertified), region), (start, start + 2), start);
    fill(&mut log, 2);
    // Both causes hold: the head is the reserved end and lies the bound past the certified end.
    assert_eq!(log.head(), log.recorded().end);
    assert_eq!(log.head(), log.recorded().certified + uncertified);
    assert!(log.head() < log.capacity());
    refused(&mut log, 2, &narrow(6), SuffixRefusal::Reserved);
    // An extension clears the reserved end alone.
    log.extend(start + region);
    assert_eq!(log.recorded().end, start + region);
    refused(&mut log, 2, &narrow(6), SuffixRefusal::Uncertified);
    // A write and a certify of the durable prefix clear the uncertified bound.
    assert_eq!(write_next(&mut log), start);
    log.certified(start + 1);
    assert_eq!(append(&mut log, 2, &narrow(6)), Ok(position(start + 2, 0)));
}

#[test]
fn the_uncertified_bound_refuses_before_the_queue() {
    let queue = 2;
    let (start, region) = (4, 20);
    let state = |uncertified| {
        let mut log = opened(
            (limits(queue, uncertified), region),
            (start, start + region),
            start,
        );
        fill(&mut log, 2);
        log
    };
    // Both causes hold: the head lies the bound past the certified end, and the queue holds its bound
    // of blocks.
    let mut log = state(2);
    assert_eq!(log.head(), log.recorded().certified + 2);
    assert_eq!(log.queued(), (queue, 0));
    assert!(log.head() < log.recorded().end);
    refused(&mut log, 2, &narrow(6), SuffixRefusal::Uncertified);
    // The twin with no uncertified backlog refuses for the queue.
    let mut twin = state(UNBOUNDED);
    assert_eq!(twin.queued(), (queue, 0));
    refused(&mut twin, 2, &narrow(6), SuffixRefusal::Queue);
    // A write clears the queue, and with the certify the uncertified bound.
    assert_eq!(write_next(&mut twin), start);
    assert_eq!(append(&mut twin, 2, &narrow(6)), Ok(position(start + 2, 0)));
    assert_eq!(write_next(&mut log), start);
    refused(&mut log, 2, &narrow(6), SuffixRefusal::Uncertified);
    log.certified(start + 1);
    assert_eq!(append(&mut log, 2, &narrow(6)), Ok(position(start + 2, 0)));
}

#[test]
fn a_full_queue_refuses_before_a_stalled_flush() {
    let queue = 4;
    let mut log = opened((limits(queue, UNBOUNDED), 100), (0, 100), 0);
    // Blocks 0..4 hold records appended at times 0..4.
    fill(&mut log, queue as u64);
    // Both causes hold at `late`: the queue holds its bound of blocks, and the oldest of them, block 0
    // from time 0, and the next oldest, block 1 from time 1, have waited past the stall bound.
    let late = OLDEST_NS + 2;
    assert_eq!(log.queued(), (queue, 0));
    refused(&mut log, late, &narrow(4), SuffixRefusal::Queue);
    // The write of block 0 clears the queue alone.
    assert_eq!(write_next(&mut log), 0);
    assert_eq!(log.queued(), (queue - 1, 0));
    refused(&mut log, late, &narrow(4), SuffixRefusal::Stalled);
    // With the waiting blocks written an append at the same time is admitted.
    for lsn in 1..queue as u64 {
        assert_eq!(write_next(&mut log), lsn);
    }
    assert_eq!(append(&mut log, late, &narrow(4)), Ok(position(4, 0)));
}

#[test]
fn a_record_as_wide_as_the_uncertified_bound_refuses_body_and_a_one_block_record_fits() {
    let span = widest_span();
    let queue = span as usize + 4;
    let region = span + 8;
    for uncertified in [span, span - 1, 2] {
        // An empty log whose queue bound and region are larger than the record's span.
        let mut log = opened((limits(queue, uncertified), region), (0, region), 0);
        assert!(span >= uncertified && (span as usize) < queue && span < region);
        refused(&mut log, 0, &widest(), SuffixRefusal::Body);
        assert_eq!(
            append(&mut log, 0, &narrow(0)),
            Ok(position(0, 0)),
            "a one-block record fits under an uncertified bound of {uncertified}"
        );
    }
    // With one more uncertified block the same record on the same log is admitted.
    let mut roomy = opened((limits(queue, span + 1), region), (0, region), 0);
    assert_eq!(append(&mut roomy, 0, &widest()), Ok(position(span, 0)));
}
